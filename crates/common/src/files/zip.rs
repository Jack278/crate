//! Reading the list of files at the end of a .zip file, to look inside without
//! unpacking anything. The contents are left to Windows' own `tar.exe`.

use std::collections::BTreeMap;

use super::date::{days, DAY, SECOND};
use super::entry::{Entry, DIRECTORY};

/// How much of the end of the file can hold the pointer to the list.
pub const TAIL: u64 = 22 + 65_535;
/// Lists longer than this are not read. This one has over a million files.
pub const MOST_LIST: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// With `/` between folders, and at the end of a folder.
    pub name: String,
    pub size: u64,
    pub modified: u64,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(
        b.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn u32_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u32::from_le_bytes(
        b.get(at..at + 4)?.try_into().ok()?,
    )))
}

/// Where the list is: its start and its length. `tail` is the end of a file of
/// `length` bytes. Archives over 4 GB, which need a newer format, give `None`.
pub fn find_list(tail: &[u8], length: u64) -> Option<(u64, u64)> {
    let end = memchr::memmem::rfind(tail, b"PK\x05\x06")?;
    let (size, start) = (u32_at(tail, end + 12)?, u32_at(tail, end + 16)?);
    let fits = start.checked_add(size)? <= length && size <= MOST_LIST;
    (fits && start != 0xFFFF_FFFF).then_some((start, size))
}

fn dos_time(date: usize, time: usize) -> u64 {
    let (year, month, day) = (1980 + (date >> 9), (date >> 5) & 15, date & 31);
    if !(1..=12).contains(&month) || day == 0 {
        return 0;
    }
    let seconds = (time >> 11) * 3600 + ((time >> 5) & 63) * 60 + (time & 31) * 2;
    days(year as i64, month as u32, day as u32) as u64 * DAY + seconds as u64 * SECOND
}

pub fn read_list(mut b: &[u8]) -> Vec<Item> {
    let mut items = Vec::new();
    while let Some(item) = next(&mut b) {
        // Never trust a name that points outside the archive.
        let inside = !item.name.starts_with('/') && !item.name.contains(':');
        if inside && !item.name.split('/').any(|p| p == "..") {
            items.push(item);
        }
    }
    items
}

fn next(b: &mut &[u8]) -> Option<Item> {
    if b.get(..4)? != b"PK\x01\x02" {
        return None;
    }
    let (name, extra, comment) = (u16_at(b, 28)?, u16_at(b, 30)?, u16_at(b, 32)?);
    let item = Item {
        name: String::from_utf8_lossy(b.get(46..46 + name)?).replace('\\', "/"),
        size: u32_at(b, 24)?,
        modified: dos_time(u16_at(b, 14)?, u16_at(b, 12)?),
    };
    *b = b.get(46 + name + extra + comment..)?;
    Some(item)
}

/// What is directly inside one folder of the archive. Folders are found from
/// the names of their files, because not every archive lists them.
pub fn folder(items: &[Item], inside: &str) -> Vec<Entry> {
    let mut found: BTreeMap<&str, Entry> = BTreeMap::new();
    for item in items {
        let Some(rest) = item.name.strip_prefix(inside).filter(|r| !r.is_empty()) else {
            continue;
        };
        let (name, deeper) = match rest.split_once('/') {
            Some((name, _)) => (name, true),
            None => (rest, false),
        };
        if name.is_empty() {
            continue;
        }
        let entry = found.entry(name).or_insert_with(|| Entry {
            name: name.to_string(),
            attributes: if deeper { DIRECTORY } else { 0 },
            ..Entry::default()
        });
        entry.size += item.size;
        entry.modified = entry.modified.max(item.modified);
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(files: &[(&str, u32)]) -> Vec<u8> {
        let mut list = Vec::new();
        for (name, size) in files {
            let mut head = [0u8; 46];
            head[..4].copy_from_slice(b"PK\x01\x02");
            // 31 January 2026, 12:00.
            let date = ((2026 - 1980) << 9 | 1 << 5 | 31) as u16;
            head[12..14].copy_from_slice(&(12u16 << 11).to_le_bytes());
            head[14..16].copy_from_slice(&date.to_le_bytes());
            head[24..28].copy_from_slice(&size.to_le_bytes());
            head[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            list.extend(head);
            list.extend(name.as_bytes());
        }
        let mut file = b"contents".to_vec();
        let (start, size) = (file.len() as u32, list.len() as u32);
        file.extend(list);
        file.extend(b"PK\x05\x06\0\0\0\0\0\0\0\0");
        file.extend(size.to_le_bytes());
        file.extend(start.to_le_bytes());
        file.extend([0, 0]);
        file
    }

    fn items(file: &[u8]) -> Vec<Item> {
        let (start, size) = find_list(file, file.len() as u64).unwrap();
        read_list(&file[start as usize..(start + size) as usize])
    }

    #[test]
    fn folders_are_found_without_being_listed() {
        let file = archive(&[("a/b/c.txt", 5), ("a/d.txt", 7), ("e.txt", 1), ("f/", 0)]);
        let items = items(&file);
        assert_eq!(super::super::date::iso(items[0].modified), "2026-01-31");
        let names = |inside: &str| -> Vec<(String, bool, u64)> {
            let all = folder(&items, inside).into_iter();
            all.map(|e| (e.name.clone(), e.is_folder(), e.size))
                .collect()
        };
        let row = |n: &str, d, s| (n.to_string(), d, s);
        assert_eq!(
            names(""),
            [
                row("a", true, 12),
                row("e.txt", false, 1),
                row("f", true, 0)
            ]
        );
        assert_eq!(names("a/"), [row("b", true, 5), row("d.txt", false, 7)]);
        assert!(names("f/").is_empty());
    }

    #[test]
    fn hostile_names_are_dropped() {
        let file = archive(&[
            ("../x", 1),
            ("/y", 1),
            ("C:/z", 1),
            ("a/../b", 1),
            ("..\\w", 1),
            ("ok", 1),
        ]);
        let names: Vec<_> = items(&file).into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["ok"]);
    }

    #[test]
    fn damaged_archives_do_not_crash() {
        let file = archive(&[("a/b", 5), ("c", 7)]);
        for len in 0..file.len() {
            if let Some((start, size)) = find_list(&file[..len], len as u64) {
                read_list(&file[start as usize..(start + size) as usize]);
            }
        }
        let list = &file[8..];
        for len in 0..list.len() {
            read_list(&list[..len]);
        }
        assert_eq!(find_list(b"PK\x05\x06", 4), None);
    }
}
