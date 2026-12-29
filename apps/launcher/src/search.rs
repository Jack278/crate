//! What can be found, and in what order. Files arrive later from a worker;
//! everything else is searched here in well under a millisecond.

use crate_common::calc;
use crate_common::index::Found;
use crate_common::rank::score_title;
use crate_common::settings_pages::PAGES;
use crate_win::apps::App;
use crate_win::draw::glyph;

pub const MOST: usize = 8;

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

/// Everything except files. `updates` says whether Windows has updates that
/// are waiting for a restart.
pub fn instant(query: &str, apps: &[App], updates: bool) -> Vec<Item> {
    let mut items = Vec::new();
    if let Some(answer) = calc::evaluate(query) {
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
    for (title, page) in PAGES {
        if let Some(score) = score_title(title, query) {
            items.push(Item {
                title: title.to_string(),
                detail: "Settings".into(),
                glyph: glyph::SETTINGS,
                icon: None,
                action: Action::OpenPage(page),
                // Above a folder of the same name, below an app.
                score: score + 320,
            });
        }
    }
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
    items.truncate(MOST);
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
            instant("note", &apps(), false),
            vec![file(r"C:\u\note.txt", 850)],
        );
        assert_eq!(items[0].title, "Notepad");
        assert_eq!(items[1].title, "note.txt");
        assert_eq!(items[1].detail, r"C:\u");
        assert_eq!(instant("2+2", &apps(), false)[0].title, "= 4");
    }

    #[test]
    fn a_settings_page_beats_a_folder_of_the_same_name() {
        let exact = score_title("Bluetooth", "bluetooth").unwrap();
        let folder = file(r"C:\Kits\Bluetooth", exact);
        let items = with_files(instant("bluetooth", &apps(), false), vec![folder]);
        assert_eq!(items[0].title, "Bluetooth settings");
    }

    #[test]
    fn a_short_search_does_not_put_restart_first() {
        assert_eq!(instant("res", &apps(), false)[0].title, "Resource Monitor");
        assert!(matches!(
            instant("restart", &apps(), false)[0].action,
            Action::Run(Command::Restart)
        ));
    }

    #[test]
    fn updating_is_offered_only_when_updates_wait() {
        let first = |updates| {
            instant("update and shut down", &[], updates)
                .into_iter()
                .next()
        };
        assert!(first(false).is_none_or(|i| i.title != "Update and shut down"));
        assert_eq!(first(true).unwrap().title, "Update and shut down");
    }

    #[test]
    fn the_list_is_capped() {
        let files = (0..50).map(|i| file(&format!(r"C:\e{i}"), 500)).collect();
        assert_eq!(with_files(instant("e", &apps(), false), files).len(), MOST);
    }
}
