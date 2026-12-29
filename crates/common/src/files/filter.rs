//! One small query language for searching, selecting and sorting rules:
//!
//! ```text
//! report -draft ext:pdf,docx size:>10mb date:<30d kind:image tag:red is:hidden
//! ```
//!
//! Every part has to match. A minus in front turns a part around.

use super::date::{parse_iso, DAY};
use super::entry::{Entry, Kind};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    /// Part of the name, in lower case.
    Word(String),
    /// A name with `*` and `?`.
    Pattern(String),
    Extension(Vec<String>),
    Kind(Kind),
    Larger(u64),
    Smaller(u64),
    /// Changed within this many days, today included.
    Newer(u64),
    /// Not changed for this many days.
    Older(u64),
    After(u64),
    Before(u64),
    Tag(String),
    Folder,
    File,
    Hidden,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter {
    tests: Vec<(bool, Test)>,
    /// Parts that make no sense, for the user to fix.
    pub unknown: Vec<String>,
}

/// What a filter needs to know that is not in the entry.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    /// Local time in ticks.
    pub now: u64,
    /// The name of the entry's tag.
    pub tag: Option<&'a str>,
}

/// Split at spaces, but keep quoted parts together.
fn parts(text: &str) -> Vec<String> {
    let (mut out, mut part, mut quoted) = (Vec::new(), String::new(), false);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => out.push(std::mem::take(&mut part)),
            c => part.push(c),
        }
    }
    out.push(part);
    out.retain(|p| !p.is_empty());
    out
}

fn bytes(text: &str) -> Option<u64> {
    let end = text.find(|c: char| c != '.' && !c.is_ascii_digit());
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let scale = match unit.trim_end_matches('b') {
        "" => 0,
        "k" => 10,
        "m" => 20,
        "g" => 30,
        "t" => 40,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    Some((number * (1u64 << scale) as f64) as u64)
}

fn span(text: &str) -> Option<u64> {
    let unit = text.chars().last()?;
    let days = match unit {
        'd' => 1,
        'w' => 7,
        'm' => 30,
        'y' => 365,
        _ => return None,
    };
    let number: u64 = text[..text.len() - 1].parse().ok()?;
    number.checked_mul(days)
}

impl Test {
    fn parse(part: &str) -> Option<Test> {
        let Some((name, value)) = part.split_once(':') else {
            return Some(if part.contains(['*', '?']) {
                Test::Pattern(part.into())
            } else {
                Test::Word(part.into())
            });
        };
        let (sign, rest) = match value.chars().next()? {
            c @ ('<' | '>') => (Some(c), value[1..].trim_start_matches('=')),
            _ => (None, value),
        };
        Some(match name {
            "ext" | "type" => {
                let all = value.split(',').map(|e| e.trim_start_matches('.'));
                Test::Extension(all.filter(|e| !e.is_empty()).map(Into::into).collect())
            }
            "kind" => Test::Kind(Kind::from_word(value)?),
            "size" => match sign? {
                '>' => Test::Larger(bytes(rest)?),
                _ => Test::Smaller(bytes(rest)?),
            },
            "date" | "modified" => match (sign, rest) {
                (None, "today") => Test::Newer(0),
                (None, "yesterday") => Test::Newer(1),
                (None, "week") => Test::Newer(6),
                (None, "month") => Test::Newer(30),
                (None, "year") => Test::Newer(365),
                (None, _) => return None,
                (Some('<'), _) => match span(rest) {
                    Some(days) => Test::Newer(days),
                    None => Test::Before(parse_iso(rest)?),
                },
                (Some(_), _) => match span(rest) {
                    Some(days) => Test::Older(days),
                    None => Test::After(parse_iso(rest)?),
                },
            },
            "tag" => Test::Tag(value.into()),
            "is" => match value {
                "folder" => Test::Folder,
                "file" => Test::File,
                "hidden" => Test::Hidden,
                "empty" => Test::Empty,
                _ => return None,
            },
            _ => return None,
        })
    }

    fn matches(&self, e: &Entry, name: &str, c: &Context<'_>) -> bool {
        let days = || (c.now / DAY).saturating_sub(e.modified / DAY);
        match self {
            Test::Word(word) => name.contains(word),
            Test::Pattern(pattern) => glob(pattern, name),
            Test::Extension(all) => !e.is_folder() && all.contains(&e.extension()),
            Test::Kind(kind) => e.kind() == *kind,
            Test::Larger(size) => e.size > *size,
            Test::Smaller(size) => e.size < *size,
            Test::Newer(most) => e.modified > 0 && days() <= *most,
            Test::Older(least) => e.modified > 0 && days() > *least,
            Test::After(time) => e.modified >= *time,
            Test::Before(time) => e.modified > 0 && e.modified < *time,
            Test::Tag(tag) => c.tag.is_some_and(|t| t.to_lowercase() == *tag),
            Test::Folder => e.is_folder(),
            Test::File => !e.is_folder(),
            Test::Hidden => e.is_hidden(),
            Test::Empty => !e.is_folder() && e.size == 0,
        }
    }
}

/// `*` is any number of characters and `?` is one. Never backtracks further
/// than the last star, so no pattern is slow.
fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        match p.get(i) {
            Some('*') => {
                star = Some((i, j));
                i += 1;
            }
            Some(&c) if c == '?' || c == n[j] => {
                i += 1;
                j += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    i = at + 1;
                    j = from + 1;
                }
                None => return false,
            },
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

impl Filter {
    pub fn parse(text: &str) -> Filter {
        let mut filter = Filter::default();
        for part in parts(&text.to_lowercase()) {
            let (not, rest) = match part.strip_prefix('-') {
                Some(rest) if !rest.is_empty() => (true, rest),
                _ => (false, part.as_str()),
            };
            match Test::parse(rest) {
                Some(test) => filter.tests.push((not, test)),
                None => filter.unknown.push(part),
            }
        }
        filter
    }

    /// An empty filter matches everything.
    pub fn is_empty(&self) -> bool {
        self.tests.is_empty()
    }

    pub fn matches(&self, e: &Entry, context: &Context<'_>) -> bool {
        let name = e.name.to_lowercase();
        self.tests
            .iter()
            .all(|(not, test)| test.matches(e, &name, context) != *not)
    }
}

#[cfg(test)]
mod tests {
    use super::super::entry::tests::{file, folder};
    use super::super::entry::HIDDEN;
    use super::*;

    const NOW: u64 = 200_000 * DAY + DAY / 2;

    fn hits(query: &str, e: &Entry) -> bool {
        let filter = Filter::parse(query);
        assert!(filter.unknown.is_empty(), "{query}: {:?}", filter.unknown);
        let context = Context {
            now: NOW,
            tag: Some("Red"),
        };
        filter.matches(e, &context)
    }

    #[test]
    fn every_part_has_to_match() {
        let e = Entry {
            size: 20 << 20,
            modified: NOW - 3 * DAY,
            attributes: HIDDEN,
            ..file("Report 2026.PDF")
        };
        for yes in [
            "",
            "report",
            "2026 rep",
            "\"report 2026\"",
            "ext:docx,pdf",
            "-draft",
            "size:>10mb",
            "size:<0.5g",
            "date:week",
            "date:<3d",
            "date:>2d",
            "-date:today",
            "kind:documents",
            "tag:red",
            "is:hidden is:file",
            "*.pdf",
            "r*20?6*",
        ] {
            assert!(hits(yes, &e), "{yes}");
        }
        for no in [
            "draft",
            "-report",
            "ext:doc",
            "size:<10mb",
            "date:today",
            "date:>3d",
            "kind:image",
            "tag:blue",
            "is:folder",
            "*.pd",
            "?eport",
        ] {
            assert!(!hits(no, &e), "{no}");
        }
    }

    #[test]
    fn nonsense_is_reported() {
        let f = Filter::parse("size:big a date:x is:nice foo:bar kind: size:>1x");
        assert_eq!(f.unknown.len(), 6);
        assert_eq!(f.tests.len(), 1);
        assert!(!Filter::parse("-").is_empty());
    }

    #[test]
    fn patterns_with_many_stars_stay_fast() {
        let name = "a".repeat(5_000);
        assert!(!glob(&("*a".repeat(50) + "b"), &name));
        assert!(glob("*", "") && glob("a*", "a") && !glob("a?", "a"));
    }

    #[test]
    fn folders_have_no_ending() {
        assert!(!hits("ext:d", &folder("a.d")));
        assert!(hits("is:folder", &folder("a.d")));
    }
}
