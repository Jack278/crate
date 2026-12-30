//! Rules that tidy a folder: files matching a filter go into a subfolder.

use super::date::SECOND;
use super::entry::{name_problem, Entry};
use super::filter::{Context, Filter};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// A filter, as typed.
    pub matching: String,
    /// A folder name inside the tidied folder, or a full path.
    pub into: String,
}

/// The rules for one folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tidy {
    pub folder: String,
    /// Apply them whenever the folder is opened.
    pub automatic: bool,
    pub rules: Vec<Rule>,
}

/// Files that something is still writing to are left alone.
const UNFINISHED: [&str; 6] = [
    "crdownload",
    "part",
    "partial",
    "tmp",
    "download",
    "opdownload",
];
const SETTLE: u64 = 60 * SECOND;

impl Tidy {
    /// Good defaults for a folder like Downloads.
    pub fn suggested(folder: &str) -> Tidy {
        let rule = |matching: &str, into: &str| Rule {
            matching: matching.into(),
            into: into.into(),
        };
        Tidy {
            folder: folder.into(),
            automatic: false,
            rules: vec![
                rule("kind:image", "Pictures"),
                rule("kind:video", "Videos"),
                rule("kind:audio", "Music"),
                rule("kind:document", "Documents"),
                rule("kind:archive", "Archives"),
                rule("kind:program", "Programs"),
            ],
        }
    }

    /// Which entries would move, and by which rule. The first match wins.
    /// Folders never move, or the results would be tidied again.
    pub fn plan(&self, entries: &[Entry], now: u64) -> Vec<(usize, usize)> {
        let filters: Vec<Option<Filter>> = self
            .rules
            .iter()
            .map(|r| {
                let filter = Filter::parse(&r.matching);
                let usable = !filter.is_empty() && filter.unknown.is_empty();
                (usable && r.problem().is_none()).then_some(filter)
            })
            .collect();
        let context = Context { now, tag: None };
        let waiting = |e: &Entry| {
            UNFINISHED.contains(&e.extension().as_str()) || now.saturating_sub(e.modified) < SETTLE
        };
        let mut moves = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            if e.is_folder() || e.is_hidden() || e.is_system() || waiting(e) {
                continue;
            }
            let rule = filters
                .iter()
                .position(|f| f.as_ref().is_some_and(|f| f.matches(e, &context)));
            if let Some(rule) = rule {
                moves.push((i, rule));
            }
        }
        moves
    }
}

impl Rule {
    pub fn problem(&self) -> Option<&'static str> {
        let filter = Filter::parse(&self.matching);
        if filter.is_empty() || !filter.unknown.is_empty() {
            return Some("This filter is not complete");
        }
        let full = self.into.as_bytes().get(1) == Some(&b':') || self.into.starts_with(r"\\");
        if full {
            return None;
        }
        name_problem(&self.into)
    }
}

/// Tabs separate the fields, because neither paths nor filters contain them.
pub fn from_lines(lines: &[String]) -> Vec<Tidy> {
    let mut all: Vec<Tidy> = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["folder", folder, automatic] => all.push(Tidy {
                folder: folder.into(),
                automatic: automatic == "automatic",
                rules: Vec::new(),
            }),
            ["rule", matching, into] => {
                if let Some(tidy) = all.last_mut() {
                    tidy.rules.push(Rule {
                        matching: matching.into(),
                        into: into.into(),
                    });
                }
            }
            _ => {}
        }
    }
    all
}

pub fn to_lines(all: &[Tidy]) -> Vec<String> {
    let mut lines = Vec::new();
    for t in all {
        let how = if t.automatic { "automatic" } else { "asked" };
        lines.push(format!("folder\t{}\t{how}", t.folder));
        for r in &t.rules {
            lines.push(format!("rule\t{}\t{}", r.matching, r.into));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::date::DAY;
    use super::super::entry::tests::{file, folder};
    use super::*;

    #[test]
    fn only_finished_files_move_and_the_first_rule_wins() {
        let now = 200_000 * DAY;
        let old = |name| Entry {
            modified: now - DAY,
            ..file(name)
        };
        let fresh = Entry {
            modified: now - SECOND,
            ..file("new.png")
        };
        let entries = [
            old("a.png"),
            fresh,
            old("b.zip"),
            folder("c.png"),
            old("d.png.crdownload"),
            old("e.xyz"),
        ];
        let mut tidy = Tidy::suggested(r"C:\D");
        assert_eq!(tidy.plan(&entries, now), [(0, 0), (2, 4)]);
        tidy.rules.insert(
            0,
            Rule {
                matching: "".into(),
                into: "x".into(),
            },
        );
        assert_eq!(tidy.plan(&entries, now), [(0, 1), (2, 5)]);
    }

    #[test]
    fn rules_survive_saving() {
        let mut one = Tidy::suggested(r"C:\D");
        one.automatic = true;
        let all = vec![one, Tidy::suggested(r"C:\E")];
        assert_eq!(from_lines(&to_lines(&all)), all);
        assert!(from_lines(&["rule\ta\tb".into(), "x".into()]).is_empty());
    }

    #[test]
    fn destinations_are_checked() {
        let rule = |into: &str| Rule {
            matching: "a".into(),
            into: into.into(),
        };
        assert_eq!(rule("Pictures").problem(), None);
        assert_eq!(rule(r"D:\Media\In").problem(), None);
        assert!(rule(r"..\up").problem().is_some());
        assert!(rule("..").problem().is_some());
    }
}
