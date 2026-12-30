//! Sorting and grouping lists of files.

use std::cmp::Ordering;

use super::date::Age;
use super::entry::{size_text, Entry, Extra};

macro_rules! words {
    ($name:ident { $($item:ident = $word:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($item),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$item),+];
            pub fn word(self) -> &'static str {
                match self { $($name::$item => $word),+ }
            }
            pub fn from_word(word: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|c| c.word() == word)
            }
        }
    };
}
pub(crate) use words;

words!(SortBy {
    Name = "name",
    Modified = "modified",
    Type = "type",
    Size = "size",
    Created = "created",
    Tag = "tag",
    Place = "place",
});

words!(GroupBy {
    None = "none",
    Name = "name",
    Modified = "modified",
    Type = "type",
    Size = "size",
    Tag = "tag",
});

/// Compare names the way people do: `file9` before `file10`, ignoring case.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        let (c, d) = (x[i], y[j]);
        if c.is_ascii_digit() && d.is_ascii_digit() {
            let number = |text: &[u8], from: usize| {
                let end = text[from..]
                    .iter()
                    .position(|c| !c.is_ascii_digit())
                    .map_or(text.len(), |n| from + n);
                let start = text[from..end]
                    .iter()
                    .position(|c| *c != b'0')
                    .map_or(end, |n| from + n);
                (start, end)
            };
            let ((s, e), (t, f)) = (number(x, i), number(y, j));
            let order = (e - s).cmp(&(f - t)).then_with(|| x[s..e].cmp(&y[t..f]));
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (e, f);
        } else if c.is_ascii() && d.is_ascii() {
            let order = c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + 1, j + 1);
        } else {
            // Both are at the start of a character: everything before was equal.
            let next = |text: &str, at: usize| text[at..].chars().next().unwrap_or('\0');
            let (c, d) = (next(a, i), next(b, j));
            let order = c.to_lowercase().cmp(d.to_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + c.len_utf8(), j + d.len_utf8());
        }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    pub by: SortBy,
    pub descending: bool,
    pub group: GroupBy,
    pub folders_first: bool,
}

/// What sorting needs to know that is not in the entries.
pub struct Facts<'a> {
    /// The tag of each entry, as its place in the list of tags.
    pub tag: &'a dyn Fn(&Entry) -> Option<usize>,
    pub tag_name: &'a dyn Fn(usize) -> String,
    pub now: u64,
}

/// A run of entries under one title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub count: usize,
}

/// Sort `shown`, which holds places in `entries`, and split it into groups.
/// Without grouping there is one group with an empty title.
pub fn arrange(
    entries: &[Entry],
    shown: &mut [usize],
    order: Order,
    facts: &Facts<'_>,
) -> Vec<Group> {
    // Work out each key once, not once for every comparison.
    let mut keyed: Vec<(usize, u64, Key)> = shown
        .iter()
        .map(|&i| {
            let e = &entries[i];
            let group = group_rank(e, order.group, facts);
            (i, group, Key::of(e, order.by, facts))
        })
        .collect();
    keyed.sort_by(|(i, g, a), (j, h, b)| {
        let (x, y) = (&entries[*i], &entries[*j]);
        let folders = if order.folders_first {
            y.is_folder().cmp(&x.is_folder())
        } else {
            Ordering::Equal
        };
        let by_key = match order.descending {
            true => b.compare(a),
            false => a.compare(b),
        };
        let name = natural(&x.name, &y.name);
        let name = if order.by == SortBy::Name && order.descending {
            name.reverse()
        } else {
            name
        };
        g.cmp(h).then(folders).then(by_key).then(name)
    });
    let mut groups: Vec<Group> = Vec::new();
    let mut last = None;
    for (slot, (i, rank, _)) in shown.iter_mut().zip(&keyed) {
        *slot = *i;
        if last != Some(*rank) {
            last = Some(*rank);
            groups.push(Group {
                title: group_title(&entries[*i], order.group, facts),
                count: 0,
            });
        }
        if let Some(group) = groups.last_mut() {
            group.count += 1;
        }
    }
    groups
}

enum Key {
    None,
    Number(u64),
    Text(String),
}

impl Key {
    fn of(e: &Entry, by: SortBy, facts: &Facts<'_>) -> Key {
        match by {
            SortBy::Name => Key::None,
            SortBy::Modified => Key::Number(e.modified),
            SortBy::Created => Key::Number(e.created),
            SortBy::Size => Key::Number(e.size),
            SortBy::Type => Key::Text(e.extension()),
            // Tagged files first, in the order of the tags.
            SortBy::Tag => Key::Number((facts.tag)(e).map_or(u64::MAX, |t| t as u64)),
            SortBy::Place => Key::Text(match e.extra.as_deref() {
                Some(Extra::Deleted { from }) => from.to_lowercase(),
                _ => e.path.as_deref().unwrap_or_default().to_lowercase(),
            }),
        }
    }

    fn compare(&self, other: &Key) -> Ordering {
        match (self, other) {
            (Key::Number(a), Key::Number(b)) => a.cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            _ => Ordering::Equal,
        }
    }
}

const SIZES: [(u64, &str); 6] = [
    (0, "Empty"),
    (100 << 10, "Small"),
    (1 << 20, "Medium"),
    (100 << 20, "Large"),
    (1 << 30, "Very large"),
    (u64::MAX, "Huge"),
];

fn size_group(size: u64) -> usize {
    SIZES
        .iter()
        .position(|(most, _)| size <= *most)
        .unwrap_or(0)
}

fn first_letter(name: &str) -> char {
    let c = name.chars().next().unwrap_or('#');
    let c = c.to_uppercase().next().unwrap_or(c);
    if c.is_alphabetic() {
        c
    } else {
        '#'
    }
}

fn group_rank(e: &Entry, by: GroupBy, facts: &Facts<'_>) -> u64 {
    if let Some(Extra::Group(name)) = e.extra.as_deref() {
        // The home page brings its own groups, in a fixed order.
        return match *name {
            "Quick access" => 0,
            _ => 2,
        };
    }
    if e.is_drive() {
        return 1;
    }
    match by {
        GroupBy::None => 0,
        GroupBy::Name => match first_letter(&e.name) {
            '#' => 0,
            c => u64::from(c),
        },
        GroupBy::Modified => Age::of(e.modified, facts.now) as u64,
        GroupBy::Size if e.is_folder() && e.size == 0 => 99,
        GroupBy::Size => size_group(e.size) as u64,
        GroupBy::Tag => (facts.tag)(e).map_or(u64::MAX, |t| t as u64),
        GroupBy::Type if e.is_folder() => 0,
        GroupBy::Type => {
            // The first seven letters in order, which is enough for endings.
            let ending = e.extension();
            let bytes = ending.bytes().chain(std::iter::repeat(0)).take(7);
            1 + bytes.fold(0, |n, b| (n << 8) | u64::from(b))
        }
    }
}

fn group_title(e: &Entry, by: GroupBy, facts: &Facts<'_>) -> String {
    match e.extra.as_deref() {
        Some(Extra::Group(name)) => return (*name).to_string(),
        Some(Extra::Drive { .. }) => return "Drives".into(),
        _ => {}
    }
    match by {
        GroupBy::None => String::new(),
        GroupBy::Name => first_letter(&e.name).to_string(),
        GroupBy::Modified => Age::of(e.modified, facts.now).title().into(),
        GroupBy::Size if e.is_folder() && e.size == 0 => "Not measured".into(),
        GroupBy::Size => {
            let at = size_group(e.size);
            match at {
                0 => "Empty".into(),
                5 => format!("Huge (over {})", size_text(SIZES[4].0)),
                _ => format!("{} (up to {})", SIZES[at].1, size_text(SIZES[at].0)),
            }
        }
        GroupBy::Tag => (facts.tag)(e).map_or("No tag".into(), facts.tag_name),
        GroupBy::Type if e.is_folder() => "Folders".into(),
        GroupBy::Type => match e.extension() {
            end if end.is_empty() => "No ending".into(),
            end => end.to_uppercase(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::entry::tests::{file, folder};
    use super::*;

    const PLAIN: Facts<'static> = Facts {
        tag: &|_| None,
        tag_name: &|_| String::new(),
        now: 0,
    };

    fn names(entries: &[Entry], order: Order) -> (Vec<&str>, Vec<Group>) {
        let mut shown: Vec<usize> = (0..entries.len()).collect();
        let groups = arrange(entries, &mut shown, order, &PLAIN);
        (
            shown.iter().map(|&i| entries[i].name.as_str()).collect(),
            groups,
        )
    }

    const BY_NAME: Order = Order {
        by: SortBy::Name,
        descending: false,
        group: GroupBy::None,
        folders_first: true,
    };

    #[test]
    fn numbers_sort_by_value() {
        let mut names = ["a10", "A9", "a09b", "b", "a1", "É", "e", "a"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a", "a1", "A9", "a09b", "a10", "b", "e", "É"]);
        assert_eq!(natural("a", "a"), Ordering::Equal);
        assert_ne!(natural("a01", "a1"), Ordering::Equal);
        let long = "9".repeat(60);
        assert_eq!(natural(&long, &format!("1{long}")), Ordering::Less);
    }

    #[test]
    fn natural_order_is_consistent() {
        let all = [
            "a", "A", "a0", "a00", "é1", "É2", "日本", "日1", "", "1", "01", "z9é",
        ];
        for a in all {
            for b in all {
                assert_eq!(natural(a, b), natural(b, a).reverse(), "{a} {b}");
                for c in all {
                    if natural(a, b).is_lt() && natural(b, c).is_lt() {
                        assert!(natural(a, c).is_lt(), "{a} {b} {c}");
                    }
                }
            }
        }
    }

    #[test]
    fn folders_come_first_in_both_directions() {
        let list = [file("b"), folder("z"), file("a"), folder("y")];
        assert_eq!(names(&list, BY_NAME).0, ["y", "z", "a", "b"]);
        let down = Order {
            descending: true,
            ..BY_NAME
        };
        assert_eq!(names(&list, down).0, ["z", "y", "b", "a"]);
    }

    #[test]
    fn groups_cover_everything_once() {
        let list = [file("b.txt"), folder("z"), file("a.rs"), file("c.rs")];
        let order = Order {
            group: GroupBy::Type,
            ..BY_NAME
        };
        let (shown, groups) = names(&list, order);
        assert_eq!(shown, ["z", "a.rs", "c.rs", "b.txt"]);
        let titles: Vec<_> = groups.iter().map(|g| (g.title.as_str(), g.count)).collect();
        assert_eq!(titles, [("Folders", 1), ("RS", 2), ("TXT", 1)]);
    }

    #[test]
    fn sizes_break_ties_by_name() {
        let sized = |name, size| Entry { size, ..file(name) };
        let list = [sized("b", 5), sized("a", 5), sized("c", 9)];
        let order = Order {
            by: SortBy::Size,
            descending: true,
            ..BY_NAME
        };
        assert_eq!(names(&list, order).0, ["c", "a", "b"]);
    }
}
