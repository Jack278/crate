//! What can be found, and in what order. Files arrive later from a worker;
//! everything else is searched here in well under a millisecond.

use crate_common::calc;
use crate_common::convert::convert;
use crate_common::index::Found;
use crate_common::rank::score_title;
use crate_common::settings_pages::PAGES;
use crate_win::apps::App;
use crate_win::draw::glyph;
use crate_win::shell::AppWindow;

/// How many results are in view. The others can be scrolled to.
pub const MOST: usize = 8;
pub const LIST: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    UpdateAndRestart,
    UpdateAndShutDown,
    TaskManager,
    CrateSettings,
    LeaveCrate,
}

impl Command {
    /// Commands that end the session ask for a second Enter.
    pub fn needs_confirming(self) -> bool {
        matches!(
            self,
            Command::SignOut
                | Command::Restart
                | Command::ShutDown
                | Command::UpdateAndRestart
                | Command::UpdateAndShutDown
                | Command::LeaveCrate
        )
    }
}

const COMMANDS: &[(&str, Command)] = &[
    ("Lock", Command::Lock),
    ("Sleep", Command::Sleep),
    ("Sign out", Command::SignOut),
    ("Restart", Command::Restart),
    ("Shut down", Command::ShutDown),
    ("Update and restart", Command::UpdateAndRestart),
    ("Update and shut down", Command::UpdateAndShutDown),
    ("Task Manager", Command::TaskManager),
    ("Crate settings", Command::CrateSettings),
    ("Switch back to Explorer", Command::LeaveCrate),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Launch(App),
    OpenFile(String),
    OpenPage(&'static str),
    Copy(String),
    Run(Command),
    /// Bring this window forward.
    Switch(AppWindow),
    /// Run a command line in a terminal.
    Terminal(String),
    /// Open an address or a path that was typed in full.
    OpenTyped(String),
}

/// What a search is limited to by the character that it starts with. They are
/// the ones that PowerToys Run uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Everything,
    Files,
    Windows,
    Settings,
    Command,
}

/// The scope of a search, and the text without the character for it.
pub fn scope(query: &str) -> (Scope, &str) {
    let query = query.trim_start();
    let mut rest = query.chars();
    let scope = match rest.next() {
        Some('?') => Scope::Files,
        Some('<') => Scope::Windows,
        Some('$') => Scope::Settings,
        Some('>') => Scope::Command,
        _ => return (Scope::Everything, query),
    };
    (scope, rest.as_str().trim_start())
}

/// An open window, as it was when Start opened.
#[derive(Debug, Clone)]
pub struct OpenWindow {
    pub window: AppWindow,
    pub title: String,
    pub program: Option<String>,
}

/// Everything that can be searched at once, without asking a disk.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub apps: &'a [App],
    pub windows: &'a [OpenWindow],
    /// Windows has updates that are waiting for a restart.
    pub updates: bool,
    /// Work out sums and units.
    pub sums: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub title: String,
    pub detail: String,
    /// Shown until the real icon arrives, or always if there is none.
    pub glyph: &'static str,
    /// Where to get the icon: a path or a `shell:` address.
    pub icon: Option<String>,
    pub action: Action,
    score: i32,
}

/// An address or a path that needs no searching.
fn typed(query: &str) -> Option<Item> {
    let text = query.trim().trim_matches('"');
    let lower = text.to_ascii_lowercase();
    let starts = |all: &[&str]| {
        all.iter()
            .any(|s| lower.len() > s.len() && lower.starts_with(s))
    };
    let web = starts(&["https://", "http://", "www."]) && !text.contains(' ');
    let address = web || (starts(&["mailto:", "ms-settings:"]) && !text.contains(' '));
    let bytes = text.as_bytes();
    let drive = bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\";
    let variable = text.strip_prefix('%').is_some_and(|t| t.contains('%'));
    let path = drive || variable || starts(&[r"\\"]);
    if !address && !path {
        return None;
    }
    let target = match web && lower.starts_with("www.") {
        true => format!("https://{text}"),
        false => text.to_string(),
    };
    Some(Item {
        title: text.to_string(),
        detail: if web { "Open in your browser" } else { "Open" }.into(),
        glyph: if path { glyph::FOLDER } else { glyph::LINK },
        icon: None,
        action: Action::OpenTyped(target),
        score: i32::MAX,
    })
}

fn windows(text: &str, all: &[OpenWindow], only: bool) -> Vec<Item> {
    let items = all.iter().filter_map(|w| {
        let score = match only && text.is_empty() {
            true => 0,
            false => score_title(&w.title, text)?,
        };
        Some(Item {
            title: w.title.clone(),
            detail: "Open window".into(),
            glyph: glyph::NEW_WINDOW,
            icon: w.program.clone(),
            action: Action::Switch(w.window),
            // Below apps and settings, which have shorter names.
            score: score + 200,
        })
    });
    items.collect()
}

fn settings(text: &str, only: bool) -> Vec<Item> {
    let items = PAGES.iter().filter_map(|(title, page)| {
        let score = match only && text.is_empty() {
            true => 0,
            false => score_title(title, text)?,
        };
        Some(Item {
            title: title.to_string(),
            detail: "Settings".into(),
            glyph: glyph::SETTINGS,
            icon: None,
            action: Action::OpenPage(page),
            // Above a folder of the same name, below an app.
            score: score + 320,
        })
    });
    items.collect()
}

/// Everything except files.
pub fn instant(query: &str, known: &Known<'_>) -> Vec<Item> {
    let Known {
        apps,
        updates,
        sums,
        ..
    } = *known;
    match scope(query) {
        (Scope::Everything, _) => {}
        (Scope::Files, _) => return Vec::new(),
        (Scope::Windows, text) => return finish(windows(text, known.windows, true)),
        (Scope::Settings, text) => return finish(settings(text, true)),
        (Scope::Command, "") => return Vec::new(),
        (Scope::Command, text) => {
            return vec![Item {
                title: text.to_string(),
                detail: "Run in a terminal".into(),
                glyph: glyph::TERMINAL,
                icon: None,
                action: Action::Terminal(text.to_string()),
                score: 0,
            }]
        }
    }
    let mut items: Vec<Item> = typed(query).into_iter().collect();
    if let Some((question, answer)) = convert(query).filter(|_| sums) {
        items.push(Item {
            title: format!("= {answer}"),
            detail: format!("{question}. Press Enter to copy"),
            glyph: glyph::CALCULATOR,
            icon: None,
            action: Action::Copy(answer),
            score: i32::MAX,
        });
    }
    if let Some(answer) = calc::evaluate(query).filter(|_| sums) {
        items.push(Item {
            title: format!("= {answer}"),
            detail: "Press Enter to copy".into(),
            glyph: glyph::CALCULATOR,
            icon: None,
            action: Action::Copy(answer),
            score: i32::MAX,
        });
    }
    for app in apps {
        if let Some(score) = score_title(&app.name, query) {
            items.push(Item {
                title: app.name.clone(),
                detail: "App".into(),
                glyph: glyph::APP,
                icon: Some(crate_win::apps::address(&app.id)),
                action: Action::Launch(app.clone()),
                // Apps are what people want most often.
                score: score + 350,
            });
        }
    }
    items.extend(settings(query, false));
    items.extend(windows(query, known.windows, false));
    for (title, command) in COMMANDS {
        let update = matches!(
            command,
            Command::UpdateAndRestart | Command::UpdateAndShutDown
        );
        if update && !updates {
            continue;
        }
        if let Some(score) = score_title(title, query) {
            items.push(Item {
                title: title.to_string(),
                detail: "Command".into(),
                glyph: glyph::POWER,
                icon: None,
                action: Action::Run(*command),
                score: score - 50,
            });
        }
    }
    finish(items)
}

/// Add files to the instant results.
pub fn with_files(mut items: Vec<Item>, files: Vec<Found>) -> Vec<Item> {
    items.extend(files.into_iter().map(|f| {
        let (folder, name) = f.path.rsplit_once('\\').unwrap_or(("", &f.path));
        Item {
            title: name.to_string(),
            detail: folder.to_string(),
            glyph: if f.directory {
                glyph::FOLDER
            } else {
                glyph::FILE
            },
            icon: Some(f.path.clone()),
            score: f.score,
            action: Action::OpenFile(f.path.clone()),
        }
    }));
    finish(items)
}

fn finish(mut items: Vec<Item>) -> Vec<Item> {
    // Stable, so equal scores keep their order and nothing jumps about.
    items.sort_by_key(|i| std::cmp::Reverse(i.score));
    items.truncate(LIST);
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> Vec<App> {
        ["Notepad", "Resource Monitor", "Visual Studio Code"]
            .iter()
            .map(|n| App {
                name: n.to_string(),
                id: n.to_string(),
                program: None,
            })
            .collect()
    }

    /// The search of someone with these apps, and with updates or without.
    fn search(query: &str, updates: bool, sums: bool) -> Vec<Item> {
        let windows = [OpenWindow {
            window: AppWindow::none(),
            title: "Budget 2026 - Excel".into(),
            program: None,
        }];
        let known = Known {
            apps: &apps(),
            windows: &windows,
            updates,
            sums,
        };
        instant(query, &known)
    }

    fn file(path: &str, score: i32) -> Found {
        Found {
            path: path.into(),
            directory: false,
            score,
        }
    }

    #[test]
    fn apps_beat_files_and_sums_beat_everything() {
        let items = with_files(
            search("note", false, true),
            vec![file(r"C:\u\note.txt", 850)],
        );
        assert_eq!(items[0].title, "Notepad");
        assert_eq!(items[1].title, "note.txt");
        assert_eq!(items[1].detail, r"C:\u");
        assert_eq!(search("2+2", false, true)[0].title, "= 4");
        assert!(search("2+2", false, false).is_empty());
    }

    #[test]
    fn a_settings_page_beats_a_folder_of_the_same_name() {
        let exact = score_title("Bluetooth", "bluetooth").unwrap();
        let folder = file(r"C:\Kits\Bluetooth", exact);
        let items = with_files(search("bluetooth", false, true), vec![folder]);
        assert_eq!(items[0].title, "Bluetooth settings");
    }

    #[test]
    fn a_short_search_does_not_put_restart_first() {
        assert_eq!(search("res", false, true)[0].title, "Resource Monitor");
        assert!(matches!(
            search("restart", false, true)[0].action,
            Action::Run(Command::Restart)
        ));
    }

    #[test]
    fn updating_is_offered_only_when_updates_wait() {
        let first = |updates| {
            search("update and shut down", updates, true)
                .into_iter()
                .next()
        };
        assert!(first(false).is_none_or(|i| i.title != "Update and shut down"));
        assert_eq!(first(true).unwrap().title, "Update and shut down");
    }

    #[test]
    fn the_list_is_capped() {
        let files = (0..99).map(|i| file(&format!(r"C:\e{i}"), 500)).collect();
        assert_eq!(with_files(search("e", false, true), files).len(), LIST);
    }

    #[test]
    fn a_first_character_limits_the_search() {
        assert_eq!(scope(" ? report"), (Scope::Files, "report"));
        assert_eq!(scope("report?"), (Scope::Everything, "report?"));
        assert!(search("?notepad", false, true).is_empty());
        let all = search("<", false, true);
        assert_eq!((all.len(), &*all[0].title), (1, "Budget 2026 - Excel"));
        assert!(search("<notepad", false, true).is_empty());
        let pages = search("$", false, true);
        assert!(pages
            .iter()
            .all(|i| matches!(i.action, Action::OpenPage(_))));
        assert_eq!(search("$blue", false, true)[0].title, "Bluetooth settings");
        let run = search("> ping localhost", false, true);
        assert_eq!(run[0].action, Action::Terminal("ping localhost".into()));
        assert!(search(">", false, true).is_empty());
    }

    #[test]
    fn open_windows_are_found_below_apps() {
        let found = search("budget", false, true);
        assert_eq!(found[0].action, Action::Switch(AppWindow::none()));
    }

    #[test]
    fn addresses_and_paths_open_as_they_are() {
        let target = |text| match search(text, false, true).first() {
            Some(Item {
                action: Action::OpenTyped(target),
                ..
            }) => Some(target.clone()),
            _ => None,
        };
        for text in ["https://a.org/b", r"C:\Users", r"\\server\a b", "%temp%"] {
            assert_eq!(target(text).as_deref(), Some(text));
        }
        assert_eq!(target("www.a.org").unwrap(), "https://www.a.org");
        assert_eq!(target(r#""D:\a b""#).unwrap(), r"D:\a b");
        for text in ["www.", "a.org", "c:", "50% of", "http://", "https://a b"] {
            assert_eq!(target(text), None, "{text}");
        }
    }

    #[test]
    fn units_are_part_of_sums() {
        assert_eq!(search("10 ft to m", false, true)[0].title, "= 3.048 m");
        assert!(search("10 ft to m", false, false).is_empty());
    }
}
