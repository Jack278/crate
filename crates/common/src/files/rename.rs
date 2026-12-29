//! Renaming many files at once, with a preview of every new name.

use std::collections::{HashMap, HashSet};

use super::entry::{extension, name_problem, stem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Letters {
    #[default]
    Keep,
    Lower,
    Upper,
    /// Every Word Starts With A Capital.
    Title,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    pub find: String,
    pub replace: String,
    pub match_case: bool,
    /// How to build the name: `{name}`, `{n}`, `{n:3}`, `{date}` and `{ext}`.
    pub pattern: String,
    pub letters: Letters,
    pub start: u64,
    /// Let find, replace and letters change the ending too.
    pub endings: bool,
}

impl Default for Recipe {
    fn default() -> Self {
        Self {
            find: String::new(),
            replace: String::new(),
            match_case: false,
            pattern: "{name}".into(),
            letters: Letters::Keep,
            start: 1,
            endings: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub folder: bool,
    /// `2026-01-31`.
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    pub name: String,
    pub problem: Option<&'static str>,
}

fn replaced(text: &str, r: &Recipe) -> String {
    if r.find.is_empty() {
        return text.to_string();
    }
    if r.match_case {
        return text.replace(&r.find, &r.replace);
    }
    let find: Vec<char> = r.find.chars().collect();
    let chars: Vec<char> = text.chars().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    while at < chars.len() {
        let rest = &chars[at..];
        if rest.len() >= find.len() && rest.iter().zip(&find).all(|(a, b)| same(*a, *b)) {
            out.push_str(&r.replace);
            at += find.len();
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

fn letters(text: &str, how: Letters) -> String {
    match how {
        Letters::Keep => text.to_string(),
        Letters::Lower => text.to_lowercase(),
        Letters::Upper => text.to_uppercase(),
        Letters::Title => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start {
                    out.extend(c.to_uppercase());
                } else {
                    out.extend(c.to_lowercase());
                }
                start = !(c.is_alphanumeric() || c == '\'');
            }
            out
        }
    }
}

fn filled(pattern: &str, name: &str, ending: &str, date: &str, number: u64) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        out.push_str(&rest[..open]);
        let word = &rest[open + 1..open + close];
        match word.split_once(':').unwrap_or((word, "")) {
            ("name", _) => out.push_str(name),
            ("ext", _) => out.push_str(ending),
            ("date", _) => out.push_str(date),
            ("n", width) => {
                let width = width.parse::<usize>().unwrap_or(1).min(12);
                out.push_str(&format!("{number:0width$}"));
            }
            _ => out.push_str(&rest[open..=open + close]),
        }
        rest = &rest[open + close + 1..];
    }
    out + rest
}

/// Work out every new name. `others` are the names in the folder that are not
/// being renamed.
pub fn plan(sources: &[Source], others: &[String], recipe: &Recipe) -> Vec<Renamed> {
    let mut names: Vec<String> = Vec::with_capacity(sources.len());
    for (i, s) in sources.iter().enumerate() {
        let ending = if s.folder { "" } else { extension(&s.name) };
        let base = if ending.is_empty() {
            &s.name
        } else {
            stem(&s.name)
        };
        let number = recipe.start.saturating_add(i as u64);
        let change = |text: &str| letters(&replaced(text, recipe), recipe.letters);
        let whole = recipe.endings && !ending.is_empty();
        let name = if whole {
            let changed = change(&s.name);
            let (base, ending) = (stem(&changed), extension(&changed));
            let built = filled(&recipe.pattern, base, ending, &s.date, number);
            match ending {
                "" => built,
                _ => format!("{built}.{ending}"),
            }
        } else {
            let built = filled(&recipe.pattern, &change(base), ending, &s.date, number);
            match ending {
                "" => built,
                _ => format!("{built}.{ending}"),
            }
        };
        names.push(name);
    }
    let mut count: HashMap<String, usize> = HashMap::new();
    for name in &names {
        *count.entry(name.to_lowercase()).or_default() += 1;
    }
    let others: HashSet<String> = others.iter().map(|n| n.to_lowercase()).collect();
    names
        .into_iter()
        .map(|name| {
            let key = name.to_lowercase();
            let problem = name_problem(&name).or_else(|| {
                if count[&key] > 1 {
                    Some("Two files would get this name")
                } else if others.contains(&key) {
                    Some("Another file already has this name")
                } else {
                    None
                }
            });
            Renamed { name, problem }
        })
        .collect()
}

/// The renames to do, in an order in which no new name is still taken. A
/// circle, such as swapping two names, goes through a temporary name.
pub fn steps(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut left: Vec<(String, String)> = pairs.iter().filter(|(a, b)| a != b).cloned().collect();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let taken: HashSet<String> = left.iter().map(|(from, _)| from.to_lowercase()).collect();
        let (ready, waiting): (Vec<_>, Vec<_>) = left.into_iter().partition(|(from, to)| {
            let to = to.to_lowercase();
            // Changing only the case of a name needs no free name.
            !taken.contains(&to) || to == from.to_lowercase()
        });
        left = waiting;
        if ready.is_empty() {
            // Only circles are left. Break one open.
            let (from, _) = &mut left[0];
            let temporary = format!("{from}.crate-{}", out.len());
            out.push((from.clone(), temporary.clone()));
            *from = temporary;
        }
        out.extend(ready);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(names: &[&str]) -> Vec<Source> {
        names
            .iter()
            .map(|n| Source {
                name: n.to_string(),
                folder: false,
                date: "2026-01-31".into(),
            })
            .collect()
    }

    fn names(from: &[&str], r: &Recipe) -> Vec<String> {
        let plan = plan(&sources(from), &[], r);
        plan.into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn patterns_fill_in_their_parts() {
        let r = Recipe {
            pattern: "{date} trip {n:3} {name} {what} {".into(),
            start: 9,
            ..Recipe::default()
        };
        assert_eq!(
            names(&["a.jpg", "b"], &r),
            [
                "2026-01-31 trip 009 a {what} {.jpg",
                "2026-01-31 trip 010 b {what} {"
            ]
        );
    }

    #[test]
    fn find_and_replace_leaves_the_ending_alone_unless_asked() {
        let mut r = Recipe {
            find: "JPG".into(),
            replace: "png".into(),
            ..Recipe::default()
        };
        assert_eq!(names(&["my jpg.jpg"], &r), ["my png.jpg"]);
        r.endings = true;
        assert_eq!(names(&["my jpg.jpg"], &r), ["my png.png"]);
        r.match_case = true;
        assert_eq!(names(&["my jpg.jpg"], &r), ["my jpg.jpg"]);
    }

    #[test]
    fn letters_change() {
        let with = |letters| Recipe {
            letters,
            ..Recipe::default()
        };
        assert_eq!(
            names(&["my OLD file.TXT"], &with(Letters::Title)),
            ["My Old File.TXT"]
        );
        assert_eq!(names(&["É a.b"], &with(Letters::Lower)), ["é a.b"]);
    }

    #[test]
    fn clashes_are_found_before_anything_happens() {
        let r = Recipe {
            pattern: "same".into(),
            ..Recipe::default()
        };
        let two = plan(&sources(&["a.txt", "b.TXT"]), &[], &r);
        assert!(two.iter().all(|p| p.problem.is_some()));
        let one = plan(&sources(&["a.txt"]), &["SAME.txt".into()], &r);
        assert!(one[0].problem.is_some());
        let fine = plan(&sources(&["a.txt", "b.md"]), &[], &r);
        assert!(fine.iter().all(|p| p.problem.is_none()));
    }

    /// Carry out the steps on a pretend folder.
    fn play(pairs: &[(&str, &str)]) {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let mut files: HashMap<String, String> = pairs
            .iter()
            .map(|(a, _)| (a.to_lowercase(), a.clone()))
            .collect();
        for (from, to) in steps(&pairs) {
            let what = files.remove(&from.to_lowercase()).expect("exists");
            assert!(
                files.insert(to.to_lowercase(), what).is_none(),
                "{to} was taken"
            );
        }
        for (from, to) in &pairs {
            assert_eq!(files.get(&to.to_lowercase()), Some(from));
        }
    }

    #[test]
    fn chains_and_circles_never_overwrite() {
        play(&[("1", "2"), ("2", "3"), ("3", "4")]);
        play(&[("a", "b"), ("b", "a")]);
        play(&[("a", "b"), ("b", "c"), ("c", "a"), ("x", "X"), ("y", "z")]);
        assert!(steps(&[("a".into(), "a".into())]).is_empty());
    }
}
