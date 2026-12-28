//! An in-memory index of file names on one volume.
//!
//! All names sit in one block of memory, so a search is a single forward scan
//! that the CPU can predict. Entries refer to their parent, so renaming a
//! folder is one change however much is inside it.

use crate::rank::{fold, fold_into, path_penalty, score, tokens};
use memchr::memmem;
use std::collections::HashMap;

const NONE: u32 = u32::MAX;
const DIRECTORY: u32 = 1 << 31;
/// Guards against nonsense ids. NTFS record numbers are far below this.
const MAX_ID: u64 = 1 << 28;
const MAX_DEPTH: usize = 128;
/// How many name matches get their full path worked out before final ranking.
const RANKED: usize = 256;

#[derive(Clone, Copy)]
struct Entry {
    /// Index of the parent, with the top bit set for folders.
    parent: u32,
    /// Which name slot is current, or `NONE` for deleted and unseen entries.
    slot: u32,
}

#[derive(Clone, Copy)]
struct Slot {
    offset: u32,
    entry: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    pub directory: bool,
    pub score: i32,
}

pub struct Index {
    root: String,
    /// Names in lower case, each followed by a zero byte.
    folded: Vec<u8>,
    /// One bit per byte of `folded`: this letter was a capital. Much smaller
    /// than keeping every name twice.
    capitals: Vec<u64>,
    /// The few names, by slot, that lower case and capitals cannot rebuild.
    odd: HashMap<u32, Box<str>>,
    slots: Vec<Slot>,
    entries: Vec<Entry>,
    /// File id to entry. NTFS record numbers are dense, so a plain table is
    /// smaller and faster than a hash map.
    by_id: Vec<u32>,
    root_id: u64,
    live: usize,
}

/// Grow large lists by a sixteenth. The usual doubling would double the memory
/// in use as soon as one file is created after the first scan.
fn make_room<T>(list: &mut Vec<T>, more: usize) {
    if list.capacity() - list.len() < more && list.len() > 4096 {
        list.reserve_exact(more.max(list.len() / 16));
    }
}

impl Index {
    /// `root` is what paths start with, such as `C:`.
    pub fn new(root: &str, root_id: u64) -> Self {
        let mut index = Self {
            root: root.to_string(),
            // A leading zero lets one-letter searches look for "\0x".
            folded: vec![0],
            capitals: Vec::new(),
            odd: HashMap::new(),
            slots: Vec::new(),
            entries: Vec::new(),
            by_id: Vec::new(),
            root_id,
            live: 0,
        };
        index.entry_for(root_id);
        index
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Bytes of memory in use, for the budget report.
    pub fn memory(&self) -> usize {
        self.folded.capacity()
            + self.capitals.capacity() * size_of::<u64>()
            + self.slots.capacity() * size_of::<Slot>()
            + self.entries.capacity() * size_of::<Entry>()
            + self.by_id.capacity() * size_of::<u32>()
    }

    fn entry_for(&mut self, id: u64) -> u32 {
        let at = id as usize;
        if at >= self.by_id.len() {
            let more = at + 1 - self.by_id.len();
            make_room(&mut self.by_id, more);
            self.by_id.resize(at + 1, NONE);
        }
        if self.by_id[at] == NONE {
            self.by_id[at] = self.entries.len() as u32;
            make_room(&mut self.entries, 1);
            self.entries.push(Entry {
                parent: NONE & !DIRECTORY,
                slot: NONE,
            });
        }
        self.by_id[at]
    }

    /// Add a file, or move and rename it if the id is already known. Parents
    /// may arrive after their children.
    pub fn insert(&mut self, id: u64, parent: u64, name: &str, directory: bool) {
        if id == self.root_id
            || id >= MAX_ID
            || parent >= MAX_ID
            || name.is_empty()
            || name.as_bytes().contains(&0)
            || self.folded.len() + name.len() > (u32::MAX - 2) as usize
        {
            return;
        }
        let parent = self.entry_for(parent);
        let entry = self.entry_for(id);
        let current = self.entries[entry as usize].slot;
        let slot = if current != NONE && self.name(current) == name {
            current
        } else {
            self.live += usize::from(current == NONE);
            self.push_name(entry, name)
        };
        self.entries[entry as usize] = Entry {
            parent: parent | if directory { DIRECTORY } else { 0 },
            slot,
        };
    }

    fn push_name(&mut self, entry: u32, name: &str) -> u32 {
        make_room(&mut self.slots, 1);
        make_room(&mut self.folded, name.len() + 1);
        make_room(&mut self.capitals, name.len() / 64 + 2);
        let slot = self.slots.len() as u32;
        let start = self.folded.len();
        self.slots.push(Slot {
            offset: start as u32,
            entry,
        });
        fold_into(&mut self.folded, name);
        self.folded.push(0);
        self.capitals.resize(self.folded.len().div_ceil(64), 0);
        for (i, _) in name.char_indices().filter(|(_, c)| c.is_uppercase()) {
            self.capitals[(start + i) / 64] |= 1 << ((start + i) % 64);
        }
        if !name.is_ascii() && self.name(slot) != name {
            self.odd.insert(slot, name.into());
        }
        slot
    }

    pub fn remove(&mut self, id: u64) {
        let Some(&entry) = self.by_id.get(id as usize) else {
            return;
        };
        if entry == NONE || id == self.root_id {
            return;
        }
        let e = &mut self.entries[entry as usize];
        if e.slot != NONE {
            e.slot = NONE;
            self.live -= 1;
        }
        // The id can be reused, and a new file must not inherit old children.
        self.by_id[id as usize] = NONE;
    }

    /// Give back memory that growing by doubling left unused.
    pub fn shrink(&mut self) {
        self.folded.shrink_to_fit();
        self.capitals.shrink_to_fit();
        self.slots.shrink_to_fit();
        self.entries.shrink_to_fit();
        self.by_id.shrink_to_fit();
    }

    /// Too many deleted and renamed files are still taking up space.
    pub fn is_wasteful(&self) -> bool {
        self.slots.len() > self.live * 2 + 100_000
    }

    /// A name as it was first given.
    fn name(&self, slot: u32) -> String {
        if let Some(name) = self.odd.get(&slot) {
            return name.to_string();
        }
        let start = self.slots[slot as usize].offset as usize;
        let end = self
            .slots
            .get(slot as usize + 1)
            .map_or(self.folded.len(), |s| s.offset as usize);
        let folded = String::from_utf8_lossy(&self.folded[start..end - 1]);
        let capital = |at: usize| self.capitals[at / 64] & (1 << (at % 64)) != 0;
        folded
            .char_indices()
            .map(|(i, c)| {
                if capital(start + i) {
                    c.to_uppercase().next().unwrap_or(c)
                } else {
                    c
                }
            })
            .collect()
    }

    /// The full path, or `None` if some parent was never seen.
    fn path(&self, entry: u32) -> Option<String> {
        let mut parts = Vec::new();
        let root = self.by_id[self.root_id as usize];
        let mut at = entry;
        while at != root {
            let e = self.entries.get(at as usize)?;
            if e.slot == NONE || parts.len() == MAX_DEPTH {
                return None;
            }
            parts.push(self.name(e.slot));
            at = e.parent & !DIRECTORY;
        }
        let mut path = self.root.clone();
        for part in parts.iter().rev() {
            path.push('\\');
            path.push_str(part);
        }
        Some(path)
    }

    /// The best matches, best first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Found> {
        let query = fold(query);
        let tokens = tokens(&query);
        let Some(longest) = tokens.iter().max_by_key(|t| t.len()) else {
            return Vec::new();
        };
        // One letter matches nearly everything, so only look at name starts.
        let prefix: Vec<u8>;
        let (needle, skip) = if longest.len() == 1 {
            prefix = vec![0, longest[0]];
            (&prefix[..], 1)
        } else {
            (&longest[..], 0)
        };

        // The lowest score kept so far sits at the front of `best`.
        let mut best: Vec<(i32, u32)> = Vec::with_capacity(RANKED * 2);
        let mut floor = i32::MIN;
        let finder = memmem::Finder::new(needle);
        let mut at = 0;
        let mut slot = 0usize;
        while let Some(found) = finder.find(&self.folded[at..]) {
            let hit = at + found + skip;
            slot = self.slot_at(slot, hit);
            let start = self.slots[slot].offset as usize;
            let end = self
                .slots
                .get(slot + 1)
                .map_or(self.folded.len(), |s| s.offset as usize)
                - 1;
            // Step past this name, but keep its zero for one-letter searches.
            at = end;
            let entry = self.slots[slot].entry;
            if self.entries[entry as usize].slot != slot as u32 {
                continue;
            }
            let Some(score) = score(&self.folded[start..end], &tokens) else {
                continue;
            };
            if score > floor {
                best.push((score, entry));
                if best.len() == RANKED * 2 {
                    best.select_nth_unstable_by(RANKED, |a, b| b.cmp(a));
                    best.truncate(RANKED);
                    floor = best.iter().map(|b| b.0).min().unwrap_or(floor);
                }
            }
        }

        let mut found: Vec<Found> = best
            .into_iter()
            .filter_map(|(score, entry)| {
                let path = self.path(entry)?;
                Some(Found {
                    score: score - path_penalty(&path),
                    directory: self.entries[entry as usize].parent & DIRECTORY != 0,
                    path,
                })
            })
            .filter(|f| f.score > -10_000)
            .collect();
        found.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        found.truncate(limit);
        found
    }

    /// The slot holding `offset`, given that it is at or after slot `from`.
    fn slot_at(&self, from: usize, offset: usize) -> usize {
        // Hits are usually close together, so gallop before bisecting.
        let mut step = 1;
        let mut low = from;
        let mut high = from + 1;
        while high < self.slots.len() && self.slots[high].offset as usize <= offset {
            low = high;
            step *= 2;
            high = low + step;
        }
        let high = high.min(self.slots.len());
        low + self.slots[low..high].partition_point(|s| s.offset as usize <= offset) - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Index {
        let mut i = Index::new("C:", 5);
        // Children before parents, as NTFS can report them.
        i.insert(20, 10, "Budget.xlsx", false);
        i.insert(10, 5, "Users", true);
        i.insert(21, 10, "budget notes.txt", false);
        i.insert(22, 5, "Windows", true);
        i.insert(23, 22, "budget.dll", false);
        i
    }

    fn paths(i: &Index, q: &str) -> Vec<String> {
        i.search(q, 10).into_iter().map(|f| f.path).collect()
    }

    #[test]
    fn finds_ranks_and_builds_paths() {
        assert_eq!(
            paths(&sample(), "budget"),
            [
                r"C:\Users\Budget.xlsx",
                r"C:\Users\budget notes.txt",
                r"C:\Windows\budget.dll"
            ]
        );
    }

    #[test]
    fn names_come_back_exactly_as_given() {
        let names = [
            "MixedCase.TXT",
            "lower.txt",
            "ÉCOLE Été.doc",
            "ПРИВЕТ мир",
            "İstanbul",
            "ǅ titlecase",
            "STRASSE ß ẞ",
            "日本語 Notes",
            "K kelvin",
        ];
        let mut i = Index::new("C:", 5);
        for (n, name) in names.iter().enumerate() {
            i.insert(100 + n as u64, 5, name, false);
        }
        for (slot, name) in names.iter().enumerate() {
            assert_eq!(i.name(slot as u32), *name);
        }
        assert_eq!(paths(&i, "école"), [r"C:\ÉCOLE Été.doc"]);
    }

    #[test]
    fn one_letter_searches_match_name_starts() {
        assert_eq!(paths(&sample(), "u"), [r"C:\Users"]);
        assert_eq!(paths(&sample(), "x"), Vec::<String>::new());
    }

    #[test]
    fn renaming_a_folder_moves_everything_in_it() {
        let mut i = sample();
        i.insert(10, 5, "People", true);
        assert_eq!(paths(&i, "xlsx"), [r"C:\People\Budget.xlsx"]);
        assert!(paths(&i, "users").is_empty());
        assert_eq!(i.len(), 5);
    }

    #[test]
    fn deleting_and_reusing_an_id() {
        let mut i = sample();
        i.remove(20);
        i.remove(20);
        i.remove(9_999);
        assert_eq!(i.len(), 4);
        assert!(paths(&i, "xlsx").is_empty());
        i.insert(20, 22, "fresh.xlsx", false);
        assert_eq!(paths(&i, "xlsx"), [r"C:\Windows\fresh.xlsx"]);
    }

    #[test]
    fn orphans_and_loops_are_left_out() {
        let mut i = Index::new("C:", 5);
        i.insert(1, 99, "orphan", false);
        i.insert(2, 3, "loop-a", true);
        i.insert(3, 2, "loop-b", true);
        i.insert(1 << 40, 5, "absurd id", false);
        assert!(i.search("o", 10).is_empty());
        assert!(i.search("loop", 10).is_empty());
        assert!(i.search("absurd", 10).is_empty());
    }

    #[test]
    fn a_search_agrees_with_checking_every_name() {
        let mut i = Index::new("C:", 5);
        let words = ["red", "Blue", "green", "Report", "port", "airport"];
        for n in 0..1_000u64 {
            let name = format!("{}{}", words[n as usize % 6], n % 37);
            i.insert(100 + n, 5, &name, false);
        }
        for q in ["airport", "blue1", "green2", "9"] {
            let expected = (0..1_000u64)
                .filter(|n| {
                    let name = format!("{}{}", words[*n as usize % 6], n % 37).to_lowercase();
                    if q.len() == 1 {
                        name.starts_with(q)
                    } else {
                        name.contains(q)
                    }
                })
                .count();
            assert!(expected < RANKED * 2);
            assert_eq!(i.search(q, 5_000).len(), expected, "{q}");
        }
    }
}
