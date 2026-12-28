//! Reads every file name on an NTFS volume straight from its file table, then
//! follows the change journal. Both need administrator rights, so only the
//! indexer service uses this. It never opens a file or reads its contents.

use std::mem::size_of;

use windows::Win32::Foundation::{ERROR_HANDLE_EOF, GENERIC_READ};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0,
    READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0, USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE,
    USN_REASON_RENAME_NEW_NAME, USN_RECORD_V2,
};
use windows::Win32::System::IO::DeviceIoControl;

use crate::sync::Handle;
use crate::text::{from_wide, Wide};
use crate::Result;

/// NTFS keeps the top folder of every volume in this record.
pub const ROOT: u64 = 5;
/// Identity is the record number. The top 16 bits only count reuse.
const RECORD: u64 = 0x0000_FFFF_FFFF_FFFF;
const BUFFER: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: u64,
    pub parent: u64,
    pub name: String,
    pub directory: bool,
    pub deleted: bool,
}

/// Fixed drives formatted with NTFS, such as `C:`.
pub fn volumes() -> Vec<String> {
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: takes no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:", char::from(b'A' + i)))
        .filter(|drive| {
            let root = Wide::new(&format!("{drive}\\"));
            let mut system = [0u16; 16];
            // SAFETY: `root` is live and the buffer's length travels with it.
            unsafe {
                GetDriveTypeW(root.ptr()) == DRIVE_FIXED
                    && GetVolumeInformationW(root.ptr(), None, None, None, None, Some(&mut system))
                        .is_ok()
                    && from_wide(&system) == "NTFS"
            }
        })
        .collect()
}

pub struct Volume(Handle);

/// Where to start following changes.
#[derive(Debug, Clone, Copy)]
pub struct Position {
    journal: u64,
    next: i64,
}

impl Volume {
    /// `drive` is a letter and a colon.
    pub fn open(drive: &str) -> Result<Self> {
        let path = Wide::new(&format!(r"\\.\{drive}"));
        // SAFETY: `path` is live and we own the handle that comes back.
        let raw = unsafe {
            CreateFileW(
                path.ptr(),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }?;
        Ok(Self(Handle::own(raw)))
    }

    fn control<T>(&self, code: u32, input: Option<&T>, out: &mut [u64]) -> Result<usize> {
        let mut returned = 0;
        // SAFETY: both buffers are live and passed with their exact sizes. The
        // output is a `u64` slice so that the records in it are aligned.
        unsafe {
            DeviceIoControl(
                self.0.raw(),
                code,
                input.map(|i| std::ptr::from_ref(i).cast()),
                input.map_or(0, |_| size_of::<T>() as u32),
                Some(out.as_mut_ptr().cast()),
                size_of_val(out) as u32,
                Some(&mut returned),
                None,
            )
        }?;
        Ok(returned as usize)
    }

    /// Where the change journal is now. Fails if the volume has none.
    pub fn position(&self) -> Result<Position> {
        let mut out = [0u64; size_of::<USN_JOURNAL_DATA_V0>() / 8];
        self.control::<()>(FSCTL_QUERY_USN_JOURNAL, None, &mut out)?;
        // Journal id, first change, next change: the documented order.
        Ok(Position {
            journal: out[0],
            next: out[2] as i64,
        })
    }

    /// Report every file and folder on the volume, in no useful order.
    pub fn scan(&self, mut each: impl FnMut(Record)) -> Result<()> {
        let mut request = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: 0,
            LowUsn: 0,
            HighUsn: i64::MAX,
        };
        let mut buffer = vec![0u64; BUFFER / 8];
        loop {
            match self.control(FSCTL_ENUM_USN_DATA, Some(&request), &mut buffer) {
                Ok(len) => {
                    records(&buffer, len, &mut each);
                    request.StartFileReferenceNumber = buffer[0];
                }
                Err(e) if e.code() == ERROR_HANDLE_EOF.to_hresult() => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }

    /// Report changes until `each` returns false. Sleeps inside Windows until
    /// there is one. Returns an error if the journal is deleted or has moved on without us.
    pub fn follow(
        &self,
        mut from: Position,
        mut each: impl FnMut(Vec<Record>) -> bool,
    ) -> Result<()> {
        let mut buffer = vec![0u64; 64 * 1024 / 8];
        loop {
            let request = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: from.next,
                ReasonMask: USN_REASON_FILE_CREATE
                    | USN_REASON_FILE_DELETE
                    | USN_REASON_RENAME_NEW_NAME,
                ReturnOnlyOnClose: 0,
                Timeout: 0,
                // Any value above zero means "wait until there is something".
                BytesToWaitFor: 1,
                UsnJournalID: from.journal,
            };
            let len = self.control(FSCTL_READ_USN_JOURNAL, Some(&request), &mut buffer)?;
            let mut batch = Vec::new();
            records(&buffer, len, &mut |r| batch.push(r));
            from.next = buffer[0] as i64;
            if !batch.is_empty() && !each(batch) {
                return Ok(());
            }
        }
    }
}

/// Walk the records that follow the 8-byte header of a reply.
fn records(buffer: &[u64], len: usize, each: &mut dyn FnMut(Record)) {
    const FIXED: usize = std::mem::offset_of!(USN_RECORD_V2, FileName);
    // SAFETY: viewing whole u64 values as bytes, within the same slice.
    let bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), size_of_val(buffer)) };
    let mut rest = &bytes[..len.min(bytes.len())];
    rest = rest.get(8..).unwrap_or_default();
    while rest.len() >= FIXED {
        // SAFETY: there are enough bytes for the fixed part, and an unaligned
        // read has no alignment needs. Every field accepts any bit pattern.
        let r: USN_RECORD_V2 = unsafe {
            let mut r = std::mem::MaybeUninit::<USN_RECORD_V2>::zeroed();
            std::ptr::copy_nonoverlapping(rest.as_ptr(), r.as_mut_ptr().cast(), FIXED);
            r.assume_init()
        };
        let size = r.RecordLength as usize;
        if size < FIXED || size > rest.len() {
            return;
        }
        let from = usize::from(r.FileNameOffset);
        let name = rest[..size].get(from..from + usize::from(r.FileNameLength));
        // Version 2 is what NTFS uses. ReFS has other versions.
        if let (2, Some(name)) = (r.MajorVersion, name) {
            let units: Vec<u16> = name
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            each(Record {
                id: r.FileReferenceNumber & RECORD,
                parent: r.ParentFileReferenceNumber & RECORD,
                name: String::from_utf16_lossy(&units),
                directory: r.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
                deleted: r.Reason & USN_REASON_FILE_DELETE != 0,
            });
        }
        rest = &rest[size..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u64, parent: u64, name: &str, reason: u32) -> Vec<u8> {
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let size = (60 + name.len()).next_multiple_of(8);
        let mut r = vec![0u8; size];
        r[0..4].copy_from_slice(&(size as u32).to_le_bytes());
        r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8..16].copy_from_slice(&id.to_le_bytes());
        r[16..24].copy_from_slice(&parent.to_le_bytes());
        r[40..44].copy_from_slice(&reason.to_le_bytes());
        r[56..58].copy_from_slice(&(name.len() as u16).to_le_bytes());
        r[58..60].copy_from_slice(&60u16.to_le_bytes());
        r[60..60 + name.len()].copy_from_slice(&name);
        r
    }

    fn parse(bytes: &[u8]) -> Vec<Record> {
        let mut padded = vec![0u8; 8];
        padded.extend(bytes);
        let words: Vec<u64> = padded
            .chunks(8)
            .map(|c| {
                let mut w = [0u8; 8];
                w[..c.len()].copy_from_slice(c);
                u64::from_le_bytes(w)
            })
            .collect();
        let mut out = Vec::new();
        records(&words, padded.len(), &mut |r| out.push(r));
        out
    }

    #[test]
    fn reads_records_and_strips_reuse_counts() {
        let mut bytes = record(7 | (3 << 48), 5 | (5 << 48), "a.txt", 0);
        bytes.extend(record(8, 7, "é", USN_REASON_FILE_DELETE));
        let r = parse(&bytes);
        assert_eq!(
            (r[0].id, r[0].parent, r[0].name.as_str()),
            (7, ROOT, "a.txt")
        );
        assert_eq!((r[1].name.as_str(), r[1].deleted), ("é", true));
    }

    #[test]
    fn damaged_records_stop_the_walk() {
        let good = record(7, 5, "a.txt", 0);
        for cut in 0..good.len() {
            assert!(parse(&good[..cut]).is_empty(), "{cut}");
        }
        let mut lying = good.clone();
        lying[56..58].copy_from_slice(&9_999u16.to_le_bytes());
        assert!(parse(&lying).is_empty());
        let mut zero = good;
        zero[0..4].copy_from_slice(&[0; 4]);
        assert!(parse(&zero).is_empty());
    }
}
