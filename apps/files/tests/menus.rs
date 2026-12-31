//! Clicks through the context menus of the real file manager.
//!
//! This opens a window, takes the focus and uses the clipboard, so it does not
//! run by default. Leave the computer alone for the minute it takes:
//!
//! ```text
//! cargo test -p crate-files --test menus -- --ignored --test-threads=1
//! ```

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use crate_common::names::FILES_CONTROL_CLASS;
use crate_ui::menu::{click_item, MENU_CLASS, WHERE_MESSAGE};
use crate_win::clipboard;
use crate_win::driver::{ask, click, key, letters, title, wait_for, windows};
use crate_win::window::{registered_message, send_to, Window};

const FILES_CLASS: &str = "Crate.Files";
const FORM_CLASS: &str = "Crate.Form";
const SOON: Duration = Duration::from_secs(5);
const ENTER: u16 = 0x0D;
const CONTEXT_MENU: u16 = 0x5D;

/// A file manager of our own, with its own settings and an empty folder.
struct Files {
    process: Child,
    window: Window,
    root: PathBuf,
    /// The text that was on the clipboard, to put back afterwards.
    copied: Option<String>,
}

impl Drop for Files {
    fn drop(&mut self) {
        if let Some(text) = &self.copied {
            let _ = clipboard::write(&Window::none(), text);
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Files {
    /// Open the test folder with this entry selected.
    fn open(test: &str, folders: &[&str], files: &[&str], selected: &str) -> Files {
        assert!(
            !send_to(FILES_CONTROL_CLASS, usize::MAX, &[]) && crate_files_is_closed(),
            "close Crate's file manager first"
        );
        let root = std::env::temp_dir().join(format!("crate-menus-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("work")).unwrap();
        for f in folders {
            std::fs::create_dir_all(root.join("work").join(f)).unwrap();
        }
        for f in files {
            std::fs::write(root.join("work").join(f), f).unwrap();
        }
        let process = Command::new(env!("CARGO_BIN_EXE_crate-files"))
            .arg("--select")
            .arg(root.join("work").join(selected))
            .env("LOCALAPPDATA", root.join("data"))
            .spawn()
            .unwrap();
        let pid = process.id();
        let window = wait_for(SOON, || windows(pid, FILES_CLASS).first().copied());
        let files = Files {
            process,
            window: window.expect("the window did not open"),
            root,
            copied: clipboard::read(&Window::none()),
        };
        std::thread::sleep(Duration::from_millis(700));
        files
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join("work").join(name)
    }

    fn menu(&self) -> Option<Window> {
        windows(self.process.id(), MENU_CLASS).first().copied()
    }

    /// Open the menu of what is selected.
    fn open_menu(&self) -> Window {
        key(&self.window, CONTEXT_MENU);
        let menu = wait_for(SOON, || self.menu().filter(|m| !title(m).is_empty()));
        // Let a few ticks go by, as they do before somebody has read the menu.
        std::thread::sleep(Duration::from_millis(250));
        menu.expect("no menu opened")
    }

    /// Open the menu and click one of its items.
    fn choose(&self, item: &str) {
        self.click_in(&self.open_menu(), item);
        let closed = wait_for(SOON, || self.menu().is_none().then_some(()));
        closed.expect("the menu stayed open");
    }

    fn click_in(&self, menu: &Window, item: &str) {
        assert!(click_item(menu, item), "no {item:?} in {:?}", title(menu));
    }

    /// Show another folder.
    fn go(&self, folder: &Path) {
        let asked = Command::new(env!("CARGO_BIN_EXE_crate-files"))
            .arg(folder)
            .env("LOCALAPPDATA", self.root.join("data"))
            .status();
        assert!(asked.unwrap().success());
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        let there = wait_for(SOON, || title(&self.window).contains(&name).then_some(()));
        there.expect("the folder did not open");
        std::thread::sleep(Duration::from_millis(400));
    }

    fn pins(&self) -> String {
        let list = self.root.join("data").join("Crate").join("files-pins.txt");
        std::fs::read_to_string(list).unwrap_or_default()
    }
}

fn crate_files_is_closed() -> bool {
    let running = crate_win::process::list();
    !running.iter().any(|(_, name)| name == "crate-files.exe")
}

fn soon(what: &str, check: impl Fn() -> bool) {
    let done = wait_for(SOON, || check().then_some(()));
    assert!(done.is_some(), "{what}");
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn delete_moves_the_file_to_the_recycle_bin() {
    let f = Files::open("delete", &[], &["a.txt", "b.txt"], "a.txt");
    f.choose("Delete");
    soon("the file is still there", || !f.path("a.txt").exists());
    assert!(f.path("b.txt").exists());
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn copy_and_paste_into_another_folder() {
    let f = Files::open("copy", &["Other"], &["a.txt"], "a.txt");
    f.choose("Copy");
    f.go(&f.path("Other"));
    f.choose("Paste");
    soon("nothing was pasted", || f.path(r"Other\a.txt").exists());
    assert!(f.path("a.txt").exists());
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn cut_and_paste_into_another_folder() {
    let f = Files::open("cut", &["Other"], &["a.txt"], "a.txt");
    f.choose("Cut");
    f.go(&f.path("Other"));
    f.choose("Paste");
    soon("nothing was moved", || {
        f.path(r"Other\a.txt").exists() && !f.path("a.txt").exists()
    });
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn rename_takes_a_new_name() {
    let f = Files::open("rename", &[], &["a.txt"], "a.txt");
    f.choose("Rename");
    std::thread::sleep(Duration::from_millis(200));
    letters(&f.window, "new");
    key(&f.window, ENTER);
    soon("the name did not change", || f.path("new.txt").exists());
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn a_folder_can_be_pinned_and_unpinned() {
    let f = Files::open("pin", &["Inner"], &[], "Inner");
    let pinned = || f.pins().lines().any(|l| l.ends_with(r"work\Inner"));
    f.choose("Pin to the side");
    soon("the folder was not pinned", pinned);
    // The list at the side decides what the menu offers next.
    f.choose("Unpin");
    soon("the folder is still pinned", || !pinned());
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn the_other_commands_work_too() {
    let f = Files::open("more", &["Inner"], &["a.txt"], "a.txt");
    f.choose("Compress to ZIP");
    soon("no archive was made", || f.path("a.zip").exists());
    // The new archive is waiting for a name.
    key(&f.window, ENTER);
    std::thread::sleep(Duration::from_millis(400));
    f.choose("Extract");
    soon("nothing was extracted", || f.path(r"a\a.txt").exists());
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn opening_copying_a_path_and_properties() {
    let f = Files::open("open", &["Inner"], &["a.txt"], "a.txt");
    f.choose("Copy path");
    let path = f.path("a.txt").to_string_lossy().into_owned();
    soon("the path was not copied", || {
        clipboard::read(&Window::none()).as_deref() == Some(&path)
    });
    f.choose("Properties");
    soon("no properties appeared", || {
        !windows(f.process.id(), FORM_CLASS).is_empty()
    });

    let f = {
        drop(f);
        Files::open("open", &["Inner"], &[], "Inner")
    };
    f.choose("Open");
    soon("the folder did not open", || {
        title(&f.window).contains("Inner")
    });
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn a_command_in_a_submenu() {
    let f = Files::open("submenu", &["Inner"], &["a.txt"], "a.txt");
    f.go(&f.path("Inner"));
    let menu = f.open_menu();
    f.click_in(&menu, "New");
    // The submenu is in front, so it comes first.
    let sub = wait_for(SOON, || f.menu().filter(|m| *m != menu));
    f.click_in(&sub.expect("no submenu opened"), "Folder");
    soon("no folder was made", || {
        f.path(r"Inner\New folder").is_dir()
    });
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn more_options_come_from_a_process_of_their_own() {
    let f = Files::open("shell", &[], &["a.txt"], "a.txt");
    let menu = f.open_menu();
    f.click_in(&menu, "More options");
    let sub = wait_for(Duration::from_secs(15), || {
        let menus = windows(f.process.id(), MENU_CLASS);
        let mut other = menus.into_iter().filter(|m| *m != menu);
        other.find(|m| !matches!(title(m).as_str(), "" | "Loading…"))
    });
    let sub = sub.expect("the menu of other programs did not open");
    let names = title(&sub);
    assert!(!names.contains("did not answer"), "{names}");
    // "Create shortcut", which Windows puts last in every language. The title
    // is too short to have all the names, so ask where the items are.
    let spot = |at| ask(&sub, registered_message(WHERE_MESSAGE), at, 0).filter(|s| *s != 0);
    let last = (0..).map_while(spot).last().unwrap();
    click(&sub, (last & 0xffff) as i32, (last >> 16) as i32, false);
    soon("no shortcut was made", || {
        let files = std::fs::read_dir(f.path("")).unwrap().flatten();
        files.count() == 2
    });
    drop(f);
    // It stays for a while after a command, but not for ever.
    let ended = wait_for(Duration::from_secs(40), || {
        crate_files_is_closed().then_some(())
    });
    ended.expect("the process with the menu did not end");
}
