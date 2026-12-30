//! Coloured labels for files, kept by path in Crate's own settings.

use std::collections::BTreeMap;

pub const COLOURS: [u32; 7] = [
    0xEF4444, 0xF97316, 0xEAB308, 0x22C55E, 0x3B82F6, 0xA855F7, 0x78716C,
];
const NAMES: [&str; 7] = ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Grey"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tags {
    names: [String; 7],
    /// By path in lower case, so that a folder's contents are next to it.
    files: BTreeMap<String, (String, usize)>,
}

impl Default for Tags {
    fn default() -> Self {
        Self {
            names: NAMES.map(String::from),
            files: BTreeMap::new(),
        }
    }
}

impl Tags {
    pub fn from_lines(lines: &[String]) -> Tags {
        let mut tags = Tags::default();
        for line in lines {
            let mut fields = line.splitn(3, '\t');
            let (Some(what), Some(tag), Some(text)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let Some(tag) = tag.parse().ok().filter(|t| *t < COLOURS.len()) else {
                continue;
            };
            match what {
                "name" => tags.rename(tag, text),
                "file" => tags.set(text, Some(tag)),
                _ => {}
            }
        }
        tags
    }

    pub fn to_lines(&self) -> Vec<String> {
        let names = self.names.iter().enumerate();
        let names = names
            .filter(|(i, name)| *name != NAMES[*i])
            .map(|(i, name)| format!("name\t{i}\t{name}"));
        let files = self.files.values().map(|(p, t)| format!("file\t{t}\t{p}"));
        names.chain(files).collect()
    }

    pub fn name(&self, tag: usize) -> &str {
        self.names.get(tag).map_or("", String::as_str)
    }

    /// Give a tag another name. An empty one brings back the colour's name.
    pub fn rename(&mut self, tag: usize, name: &str) {
        let name = name.trim();
        if let Some(slot) = self.names.get_mut(tag) {
            *slot = if name.is_empty() { NAMES[tag] } else { name }.to_string();
        }
    }

    pub fn of(&self, path: &str) -> Option<usize> {
        if self.files.is_empty() {
            return None;
        }
        self.files.get(&path.to_lowercase()).map(|(_, tag)| *tag)
    }

    pub fn set(&mut self, path: &str, tag: Option<usize>) {
        let key = path.to_lowercase();
        match tag {
            Some(tag) => self.files.insert(key, (path.to_string(), tag)),
            None => self.files.remove(&key),
        };
    }

    pub fn is_used(&self, tag: usize) -> bool {
        self.files.values().any(|(_, t)| *t == tag)
    }

    pub fn files(&self, tag: usize) -> Vec<String> {
        let all = self.files.values().filter(|(_, t)| *t == tag);
        all.map(|(path, _)| path.clone()).collect()
    }

    /// Follow a file or folder that moved. True if any tag was affected.
    pub fn moved(&mut self, from: &str, to: &str) -> bool {
        let from = from.to_lowercase();
        let inside = format!("{from}\\");
        let keys: Vec<String> = self
            .files
            .range(from.clone()..)
            .map(|(key, _)| key)
            // Names between `a` and `a\` in the order, such as `a.txt`, are
            // skipped rather than taken for the end.
            .take_while(|key| key.starts_with(&from))
            .filter(|key| **key == from || key.starts_with(&inside))
            .cloned()
            .collect();
        for key in &keys {
            if let Some((path, tag)) = self.files.remove(key) {
                // Lower case can change the length, so count from the end.
                let depth = key[from.len()..].matches('\\').count();
                let rest: Vec<&str> = path.rsplitn(depth + 1, '\\').take(depth).collect();
                let rest: String = rest.iter().rev().map(|part| format!("\\{part}")).collect();
                self.set(&format!("{to}{rest}"), Some(tag));
            }
        }
        !keys.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_follow_moved_folders() {
        let mut t = Tags::default();
        t.set(r"C:\Work", Some(1));
        t.set(r"C:\Work\A\b.txt", Some(2));
        t.set(r"C:\Work.txt", Some(3));
        t.set(r"C:\Workshop\c", Some(4));
        assert!(t.moved(r"c:\work", r"D:\Old"));
        assert_eq!(t.of(r"d:\old"), Some(1));
        assert_eq!(t.files(2), [r"D:\Old\A\b.txt"]);
        assert_eq!(t.of(r"C:\Work.txt"), Some(3));
        assert_eq!(t.of(r"C:\Workshop\c"), Some(4));
        assert_eq!(t.of(r"C:\Work"), None);
        assert!(!t.moved(r"C:\nothing", r"C:\x"));
    }

    #[test]
    fn tags_survive_saving() {
        let mut t = Tags::default();
        t.rename(0, " Urgent ");
        t.set(r"C:\É.txt", Some(0));
        assert_eq!(Tags::from_lines(&t.to_lines()), t);
        t.set(r"c:\é.TXT", None);
        t.rename(0, "");
        assert_eq!(t, Tags::default());
        let bad = ["file\t9\tC:\\x", "file", "name\tx\ty"].map(String::from);
        assert_eq!(Tags::from_lines(&bad), Tags::default());
    }
}
