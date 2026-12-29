//! Reading folders, drives and the recycle bin. All of it can block on slow
//! disks and networks, so keep it off user interface threads.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use crate_common::files::date::DAY;
use crate_common::files::entry::{Entry, Extra, DIRECTORY, REPARSE};
use crate_common::files::place::is_server;
use crate_common::files::{recycle, zip};
use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{FILETIME, HANDLE, SYSTEMTIME};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetLongPathNameW, GetVolumeInformationW,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Videos, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
};

use crate::sync::Handle;
use crate::text::{from_wide, Wide};

/// Some programs still pass paths such as `C:\PROGRA~1`. Write them out, so
/// that one folder only ever has one path.
pub fn long_path(path: &str) -> String {
    // Asking about a server that is away would take seconds.
    if !path.contains('~') || path.starts_with(r"\\") {
        return path.into();
    }
    let short = Wide::new(path);
    let mut long = vec![0u16; 32_768];
    // SAFETY: `short` is live, and the buffer's length travels with it.
    let length = unsafe { GetLongPathNameW(short.ptr(), Some(&mut long)) } as usize;
    if length == 0 || length >= long.len() {
        return path.into();
    }
    from_wide(&long)
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn filetime(ticks: u64) -> FILETIME {
    FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

/// Turns UTC into local time, with the summer time of the date itself.
#[derive(Default)]
pub struct LocalClock(HashMap<u64, i64>);

impl LocalClock {
    pub fn local(&mut self, utc: u64) -> u64 {
        if utc == 0 {
            return 0;
        }
        const HOUR: u64 = DAY / 24;
        let offset = *self.0.entry(utc / HOUR).or_insert_with(|| {
            let hour = utc / HOUR * HOUR;
            let (mut from, mut to) = (SYSTEMTIME::default(), SYSTEMTIME::default());
            let mut local = FILETIME::default();
            // SAFETY: every pointer is to a live local.
            let done = unsafe {
                FileTimeToSystemTime(&filetime(hour), &mut from)
                    .and_then(|()| SystemTimeToTzSpecificLocalTime(None, &from, &mut to))
                    .and_then(|()| SystemTimeToFileTime(&to, &mut local))
            };
            done.map_or(0, |()| ticks(local) as i64 - hour as i64)
        });
        utc.saturating_add_signed(offset)
    }
}

/// The current local time in ticks.
pub fn now() -> u64 {
    let mut t = FILETIME::default();
    // SAFETY: both structures are live locals.
    let _ = unsafe { SystemTimeToFileTime(&GetLocalTime(), &mut t) };
    ticks(t)
}

/// A local time in the user's own format: the date, then the time.
pub fn date_text(local: u64) -> (String, String) {
    let mut t = SYSTEMTIME::default();
    let (mut date, mut time) = ([0u16; 64], [0u16; 64]);
    // SAFETY: a null locale means the user default. All pointers are to live
    // locals, and each buffer's length travels with it.
    unsafe {
        if local == 0 || FileTimeToSystemTime(&filetime(local), &mut t).is_err() {
            return Default::default();
        }
        let locale = PCWSTR::null();
        GetDateFormatEx(
            locale,
            DATE_SHORTDATE,
            Some(&t),
            None,
            Some(&mut date),
            None,
        );
        GetTimeFormatEx(locale, TIME_NOSECONDS, Some(&t), None, Some(&mut time));
    }
    (from_wide(&date), from_wide(&time))
}

fn entry(name: String, meta: &std::fs::Metadata, clock: &mut LocalClock) -> Entry {
    let folder = meta.file_attributes() & DIRECTORY != 0;
    Entry {
        name,
        size: if folder { 0 } else { meta.file_size() },
        modified: clock.local(meta.last_write_time()),
        created: clock.local(meta.creation_time()),
        attributes: meta.file_attributes(),
        ..Entry::default()
    }
}

/// Read a folder. `partly` gets what was found so far when it takes long, and
/// returns false to stop.
pub fn read(folder: &str, mut partly: impl FnMut(&[Entry]) -> bool) -> std::io::Result<Vec<Entry>> {
    if is_server(folder) {
        return crate::network::shares(folder);
    }
    let mut clock = LocalClock::default();
    let mut entries = Vec::new();
    let mut told = std::time::Instant::now();
    for e in std::fs::read_dir(folder)?.flatten() {
        // Windows returned the details along with the name, so this is free.
        let Ok(meta) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        entries.push(entry(name, &meta, &mut clock));
        if entries.len() % 256 == 0 && told.elapsed().as_millis() > 250 {
            if !partly(&entries) {
                break;
            }
            told = std::time::Instant::now();
        }
    }
    Ok(entries)
}

/// Details for files in different places. Those that are gone are left out.
pub fn describe(paths: &[String]) -> Vec<Entry> {
    let mut clock = LocalClock::default();
    let one = |path: &String| {
        if is_server(path) {
            return Some(crate::network::computer(path));
        }
        let meta = std::fs::symlink_metadata(path).ok()?;
        let name = crate_common::files::place::leaf(path).to_string();
        Some(Entry {
            path: Some(path.as_str().into()),
            ..entry(name, &meta, &mut clock)
        })
    };
    paths.iter().filter_map(one).collect()
}

/// Every drive, with its name and free space.
pub fn drives() -> Vec<Entry> {
    // SAFETY: takes no arguments.
    let present = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| present & (1 << i) != 0)
        .map(|i| {
            let root = format!("{}:\\", char::from(b'A' + i));
            let path = Wide::new(&root);
            let (mut label, mut free, mut total) = ([0u16; 261], 0u64, 0u64);
            // SAFETY: `path` and all out values are live, and the buffer's
            // length travels with it.
            let kind = unsafe {
                let _ = GetVolumeInformationW(path.ptr(), Some(&mut label), None, None, None, None);
                let _ = GetDiskFreeSpaceExW(path.ptr(), Some(&mut free), Some(&mut total), None);
                GetDriveTypeW(path.ptr())
            };
            let kind = match kind {
                2 => "Removable drive",
                4 => "Network drive",
                5 => "Disc drive",
                _ => "Local disk",
            };
            let label = match from_wide(&label) {
                empty if empty.is_empty() => kind.to_string(),
                label => label,
            };
            Entry {
                name: format!("{label} ({}:)", char::from(b'A' + i)),
                path: Some(root.into()),
                attributes: DIRECTORY,
                extra: Some(Box::new(Extra::Drive { free, total, kind })),
                ..Entry::default()
            }
        })
        .collect()
}

/// The user's own main folders, wherever they were moved to.
pub fn main_folders() -> Vec<String> {
    [
        FOLDERID_Desktop,
        FOLDERID_Downloads,
        FOLDERID_Documents,
        FOLDERID_Pictures,
        FOLDERID_Music,
        FOLDERID_Videos,
    ]
    .iter()
    .filter_map(|id| {
        // SAFETY: the id is a constant, and `take_string` frees the result.
        let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
        Some(crate::com::take_string(path))
    })
    .collect()
}

/// Files that programs opened recently, newest first.
pub fn recent(most: usize) -> Vec<String> {
    let Some(base) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let folder = Path::new(&base).join(r"Microsoft\Windows\Recent");
    let mut links: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.last_write_time(), e.path())))
        .filter(|(_, p)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .collect();
    links.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    let mut found: Vec<String> = Vec::new();
    // Many point at folders or at files that are gone.
    for (_, link) in links.iter().take(most * 4) {
        let Some(target) = link_target(&link.to_string_lossy()) else {
            continue;
        };
        // A sleeping network drive would hold everything up.
        let local = !target.starts_with(r"\\");
        if local && !found.contains(&target) && Path::new(&target).is_file() {
            found.push(target);
            if found.len() == most {
                break;
            }
        }
    }
    found
}

/// Where a shortcut leads. Needs `Com::for_shell`.
pub fn link_target(path: &str) -> Option<String> {
    let path = Wide::new(path);
    let mut target = [0u16; 1024];
    // SAFETY: COM is ready on this thread, and all pointers are live.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(path.ptr(), STGM_READ)
            .ok()?;
        link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
    }
    let target = from_wide(&target);
    (!target.is_empty()).then_some(target)
}

/// Make a shortcut. Needs `Com::for_shell`.
pub fn make_link(to: &str, at: &str) -> crate::Result<()> {
    let (to, at) = (Wide::new(to), Wide::new(at));
    // SAFETY: as in `link_target`.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(to.ptr())?;
        link.cast::<IPersistFile>()?.Save(at.ptr(), true)
    }
}

/// The name of this user's folder inside every recycle bin.
fn user_id() -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a live out pointer. The buffer is aligned for the
    // structure and its size travels with it. The text is ours to free.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let token = Handle::own(token);
        let mut buffer = [0u64; 32];
        let mut used = 0;
        GetTokenInformation(
            token.raw(),
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut used,
        )
        .ok()?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let id = text.to_string().ok();
        // Local memory and COM memory come from different places.
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            text.0.cast(),
        )));
        id
    }
}

/// What this user deleted, from every drive.
pub fn recycle_bin() -> Vec<Entry> {
    let Some(user) = user_id() else {
        return Vec::new();
    };
    let mut clock = LocalClock::default();
    let mut found = Vec::new();
    for drive in drives() {
        let Some(root) = &drive.path else { continue };
        let folder = format!(r"{root}$Recycle.Bin\{user}");
        for note in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let note = note.path().to_string_lossy().into_owned();
            let is_note = crate_common::files::place::leaf(&note).starts_with("$I");
            let Some(kept) = recycle::partner(&note).filter(|_| is_note) else {
                continue;
            };
            let deleted = std::fs::read(&note).ok().and_then(|b| recycle::parse(&b));
            let (Some(deleted), Ok(meta)) = (deleted, std::fs::symlink_metadata(&kept)) else {
                continue;
            };
            let name = crate_common::files::place::leaf(&deleted.from).to_string();
            found.push(Entry {
                path: Some(kept.into()),
                size: deleted.size,
                modified: clock.local(deleted.when),
                extra: Some(Box::new(Extra::Deleted { from: deleted.from })),
                ..entry(name, &meta, &mut clock)
            });
        }
    }
    found
}

/// The files in a .zip archive, or why it cannot be shown.
pub fn read_zip(path: &str) -> std::io::Result<Vec<zip::Item>> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not a readable archive");
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let tail = length.min(zip::TAIL);
    file.seek(SeekFrom::Start(length - tail))?;
    let mut bytes = Vec::with_capacity(tail as usize);
    file.by_ref().take(tail).read_to_end(&mut bytes)?;
    let (start, size) = zip::find_list(&bytes, length).ok_or_else(bad)?;
    file.seek(SeekFrom::Start(start))?;
    bytes.clear();
    file.take(size).read_to_end(&mut bytes)?;
    Ok(zip::read_list(&bytes))
}

/// How much is in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Contents {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
}

/// Threads for one measurement. More only makes disks slower for others.
const MEASURERS: usize = 4;

/// Go through a folder and everything in it with several threads. `each` gets
/// one folder and returns the ones to go on with. False if `stop` was set.
fn walk(
    folder: &str,
    stop: &AtomicBool,
    threads: usize,
    each: impl Fn(std::path::PathBuf) -> Vec<std::path::PathBuf> + Sync,
) -> bool {
    let queue = Mutex::new(VecDeque::from([std::path::PathBuf::from(folder)]));
    let (more, busy) = (Condvar::new(), AtomicUsize::new(0));
    let work = || loop {
        let next = {
            let Ok(mut waiting) = queue.lock() else {
                return;
            };
            loop {
                if stop.load(Ordering::Relaxed) {
                    more.notify_all();
                    return;
                }
                if let Some(next) = waiting.pop_back() {
                    // Counted while locked, so nobody sees an empty queue and
                    // no work and leaves too early.
                    busy.fetch_add(1, Ordering::SeqCst);
                    break next;
                }
                if busy.load(Ordering::SeqCst) == 0 {
                    return;
                }
                waiting = match more.wait(waiting) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
            }
        };
        let inside = each(next);
        if let Ok(mut waiting) = queue.lock() {
            waiting.extend(inside);
            busy.fetch_sub(1, Ordering::SeqCst);
        }
        more.notify_all();
    };
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(|| crate::process::in_background(work));
        }
        crate::process::in_background(work);
    });
    !stop.load(Ordering::Relaxed)
}

/// Add up everything inside a folder. Links to other places do not count.
/// Returns `None` if `stop` was set.
pub fn measure(folder: &str, stop: &AtomicBool) -> Option<Contents> {
    let [bytes, files, folders] = [const { AtomicU64::new(0) }; 3];
    let done = walk(folder, stop, MEASURERS, |next| {
        let mut inside = Vec::new();
        let (mut size, mut count) = (0, 0);
        for e in std::fs::read_dir(next).into_iter().flatten().flatten() {
            let Ok(meta) = e.metadata() else { continue };
            let attributes = meta.file_attributes();
            if attributes & DIRECTORY == 0 {
                size += meta.file_size();
                count += 1;
            } else if attributes & REPARSE == 0 {
                inside.push(e.path());
            }
        }
        bytes.fetch_add(size, Ordering::Relaxed);
        files.fetch_add(count, Ordering::Relaxed);
        folders.fetch_add(inside.len() as u64, Ordering::Relaxed);
        inside
    });
    done.then(|| Contents {
        bytes: bytes.into_inner(),
        files: files.into_inner(),
        folders: folders.into_inner(),
    })
}

/// Look through a folder and everything in it. `found` gets the matches of one
/// folder at a time, from several threads. False if `stop` was set.
pub fn search(
    folder: &str,
    stop: &AtomicBool,
    matches: impl Fn(&Entry) -> bool + Sync,
    found: impl Fn(Vec<Entry>) + Sync,
) -> bool {
    walk(folder, stop, MEASURERS, |next| {
        let mut clock = LocalClock::default();
        let (mut inside, mut here) = (Vec::new(), Vec::new());
        for e in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let Ok(meta) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let mut one = entry(name, &meta, &mut clock);
            if one.is_folder() && one.attributes & REPARSE == 0 {
                inside.push(e.path());
            }
            if matches(&one) {
                one.path = Some(e.path().to_string_lossy().into());
                here.push(one);
            }
        }
        if !here.is_empty() {
            found(here);
        }
        inside
    })
}

/// Read the start of a file as text. `None` if it is not text.
pub fn read_text(path: &str, most: u64) -> Option<String> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    let units = |big: bool| -> String {
        let pairs = bytes[2..].chunks_exact(2);
        let units: Vec<u16> = pairs
            .map(|c| match big {
                true => u16::from_be_bytes([c[0], c[1]]),
                false => u16::from_le_bytes([c[0], c[1]]),
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes[..] {
        [0xFF, 0xFE, ..] => return Some(units(false)),
        [0xFE, 0xFF, ..] => return Some(units(true)),
        _ => {}
    }
    if bytes.contains(&0) {
        return None;
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Some(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_paths_are_written_out() {
        assert_eq!(long_path(r"C:\Windows"), r"C:\Windows");
        assert_eq!(long_path(r"C:\nothing~1\here"), r"C:\nothing~1\here");
        // A drive can have short names turned off.
        if std::path::Path::new(r"C:\PROGRA~1").exists() {
            assert_eq!(long_path(r"C:\PROGRA~1"), r"C:\Program Files");
        }
    }

    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("crate-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn text(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn folders_are_read_and_measured() {
        let f = Folder::new("read");
        for i in 0..20 {
            let sub = f.0.join(format!("d{i}")).join("deep");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join("x"), vec![0u8; 100]).unwrap();
        }
        std::fs::write(f.0.join("é.txt"), "hello").unwrap();
        let entries = read(&f.text(), |_| true).unwrap();
        assert_eq!(entries.len(), 21);
        let file = entries.iter().find(|e| !e.is_folder()).unwrap();
        assert_eq!((file.name.as_str(), file.size), ("é.txt", 5));
        assert!(now().abs_diff(file.modified) < 60 * 10_000_000);
        let expected = Contents {
            bytes: 2005,
            files: 21,
            folders: 40,
        };
        for _ in 0..50 {
            assert_eq!(measure(&f.text(), &AtomicBool::new(false)), Some(expected));
        }
        assert_eq!(measure(&f.text(), &AtomicBool::new(true)), None);
        assert!(read(r"C:\no such folder", |_| true).is_err());
    }

    #[test]
    fn text_is_recognised() {
        let f = Folder::new("text");
        let path = f.0.join("a");
        let read = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            read_text(&path.to_string_lossy(), 1000)
        };
        assert_eq!(read(b"\xEF\xBB\xBFhi").as_deref(), Some("hi"));
        assert_eq!(read(b"\xFF\xFEh\0i\0").as_deref(), Some("hi"));
        assert_eq!(read(b"").as_deref(), Some(""));
        assert_eq!(read(b"MZ\0\x01"), None);
    }

    #[test]
    fn there_is_a_system_drive_with_space() {
        let drives = drives();
        let system = std::env::var("SystemDrive").unwrap() + "\\";
        let found = drives.iter().find(|d| d.path.as_deref() == Some(&system));
        let Some(Extra::Drive { total, .. }) = found.unwrap().extra.as_deref() else {
            panic!("not a drive");
        };
        assert!(*total > 0);
        assert!(user_id().unwrap().starts_with("S-1-"));
    }
}
