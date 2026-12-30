//! What there is to know about some files, and their few switches.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate_common::files::entry::{size_text, thousands, Entry, Extra, HIDDEN, READ_ONLY};
use crate_common::files::place::parent;
use crate_ui::form::{self, Host, Page, Sheet};
use crate_ui::Widget;
use crate_win::com::Com;
use crate_win::draw::{Font, Image};
use crate_win::folders::{self, Contents};
use crate_win::window::Window;
use crate_win::{clipboard, files, icons};

use crate::app::App;
use crate::frame::{entry_tags, tag_colour};

/// Filled in by a thread, because it can take a while.
#[derive(Default)]
struct Found {
    entries: Option<Vec<Entry>>,
    contents: Contents,
    done: bool,
    icon: Option<Image>,
    target: Option<String>,
}

struct Properties {
    app: Rc<App>,
    paths: Vec<String>,
    found: Arc<Mutex<Found>>,
    stop: Arc<AtomicBool>,
    icon: RefCell<Option<Rc<Image>>>,
    /// The switches as the user set them, once they did.
    attributes: Cell<Option<u32>>,
}

#[derive(Clone)]
enum Do {
    Mark(u32),
    Tag(Option<usize>),
    CopyPath,
    Windows,
    Close,
}

const LEFT: i32 = 24;
const VALUE: i32 = 132;

impl Properties {
    fn attributes(&self, entries: &[Entry]) -> u32 {
        self.attributes
            .get()
            .unwrap_or_else(|| entries.first().map_or(0, |e| e.attributes))
    }
}

impl Sheet for Properties {
    type Action = Do;

    fn title(&self) -> String {
        match &self.paths[..] {
            [one] => format!("{} – Properties", crate_common::files::place::leaf(one)),
            many => format!("{} items – Properties", many.len()),
        }
    }

    fn size(&self) -> (i32, i32) {
        (440, 520)
    }

    fn build(&self, _: &[String], page: &mut Page<Do>) {
        let Ok(mut found) = self.found.lock() else {
            return;
        };
        if let Some(icon) = found.icon.take() {
            self.icon.replace(Some(Rc::new(icon)));
        }
        let picture = Widget::Fit(self.icon.borrow().clone());
        page.place((LEFT, 20, 56, 56), picture, None);
        let name = match &self.paths[..] {
            [one] => crate_common::files::place::leaf(one).to_string(),
            many => format!("{} items", many.len()),
        };
        page.text((LEFT + 72, 20, 320, 30), name, Font::Large, false);
        let entries = found.entries.clone().unwrap_or_default();
        let single = entries.first().filter(|_| self.paths.len() == 1);
        let drive = single.and_then(|e| e.extra.as_deref());
        let kind = match (single, drive) {
            (_, Some(Extra::Drive { kind, .. } | Extra::Network(kind))) => (*kind).to_string(),
            (Some(e), _) => self.app.kind(e).to_string(),
            _ => {
                let folders = entries.iter().filter(|e| e.is_folder()).count();
                format!("{} files, {folders} folders", entries.len() - folders)
            }
        };
        page.text((LEFT + 72, 50, 320, 22), kind, Font::Normal, true);

        let mut rows: Vec<(&str, String)> = Vec::new();
        if let Some(folder) = self.paths.first().and_then(|p| parent(p)) {
            rows.push(("Folder", folder));
        }
        if let Some(target) = &found.target {
            rows.push(("Leads to", target.clone()));
        }
        if let Some(Extra::Drive { free, total, .. }) = drive {
            rows.push(("Size", size_text(*total)));
            rows.push(("Used", size_text(total.saturating_sub(*free))));
            rows.push(("Free", size_text(*free)));
        } else {
            let bytes = found.contents.bytes;
            let exact = match size_text(bytes) {
                rounded if bytes < 1024 => rounded,
                rounded => format!("{rounded} ({} bytes)", thousands(bytes)),
            };
            let size = if found.done {
                exact
            } else {
                "Adding up…".into()
            };
            rows.push(("Size", size));
            if entries.iter().any(|e| e.is_folder()) && found.done {
                let c = found.contents;
                let text = format!(
                    "{} files, {} folders",
                    thousands(c.files),
                    thousands(c.folders)
                );
                rows.push(("Contains", text));
            }
        }
        if let Some(e) = single.filter(|_| drive.is_none()) {
            for (name, time) in [("Changed", e.modified), ("Created", e.created)] {
                let (date, time) = folders::date_text(time);
                rows.push((name, format!("{date}  {time}")));
            }
        }
        let mut top = 96;
        for (name, value) in rows {
            page.text((LEFT, top, 100, 24), name, Font::Normal, true);
            page.text((VALUE, top, 288, 24), value, Font::Normal, false);
            top += 28;
        }
        if drive.is_none() && !entries.is_empty() {
            top += 10;
            let now = self.attributes(&entries);
            for (text, bit) in [("Read only", READ_ONLY), ("Hidden", HIDDEN)] {
                page.text((LEFT, top, 100, 24), text, Font::Normal, true);
                let switch = Widget::Switch(now & bit != 0);
                page.place((VALUE, top, 44, 24), switch, Some(Do::Mark(bit)));
                top += 34;
            }
            page.text((LEFT, top + 4, 100, 24), "Tag", Font::Normal, true);
            let tag = self.app.tags.borrow().of(&self.paths[0]);
            for i in 0..entry_tags() {
                let on = tag == Some(i);
                let swatch = Widget::Swatch {
                    colour: tag_colour(i),
                    on,
                };
                let action = Do::Tag((!on).then_some(i));
                page.place((VALUE + 38 * i as i32, top, 32, 32), swatch, Some(action));
            }
        }
        page.button((LEFT, 466, 104, 34), "Copy path", false, Some(Do::CopyPath));
        let more = "More details";
        page.button((LEFT + 112, 466, 122, 34), more, false, Some(Do::Windows));
        page.button((316, 466, 100, 34), "Close", true, Some(Do::Close));
    }

    fn act(&self, action: Do, host: &dyn Host) {
        match action {
            Do::Mark(bit) => {
                let entries = {
                    let found = self.found.lock();
                    found
                        .ok()
                        .and_then(|f| f.entries.clone())
                        .unwrap_or_default()
                };
                let on = self.attributes(&entries) & bit == 0;
                // Bits that only describe the file cannot be set again.
                const OURS: u32 = 0x1 | 0x2 | 0x4 | 0x20;
                for (e, path) in entries.iter().zip(&self.paths) {
                    let before = self.attributes.get().unwrap_or(e.attributes);
                    let new = if on { before | bit } else { before & !bit } & OURS;
                    // Zero would mean "leave as it is".
                    let new = if new == 0 { 0x80 } else { new };
                    if let Err(e) = files::set_attributes(path, new) {
                        self.app.log.write(&format!("attributes: {e}"));
                        return;
                    }
                }
                let now = self.attributes(&entries);
                self.attributes
                    .set(Some(if on { now | bit } else { now & !bit }));
            }
            Do::Tag(tag) => {
                {
                    let mut tags = self.app.tags.borrow_mut();
                    self.paths.iter().for_each(|p| tags.set(p, tag));
                }
                self.app.save_tags();
                self.app.each(|f| f.tags_changed());
            }
            Do::CopyPath => {
                let _ = clipboard::write(&host.window(), &self.paths.join("\r\n"));
            }
            Do::Windows => files::windows_properties(&host.window(), &self.paths[0]),
            Do::Close => return host.close(),
        }
        host.refresh();
    }

    fn enter(&self) -> Option<Do> {
        Some(Do::Close)
    }

    fn closed(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.app.quit_if_idle();
    }
}

pub fn open(app: &Rc<App>, owner: &Window, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    let found = Arc::new(Mutex::new(Found::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let sheet = Properties {
        app: app.clone(),
        paths: paths.clone(),
        found: found.clone(),
        stop: stop.clone(),
        icon: RefCell::new(None),
        attributes: Cell::new(None),
    };
    let window = match form::open(&app.factory, app.theme.get(), owner, sheet) {
        Ok(window) => window,
        Err(e) => return app.log.write(&format!("no properties: {e}")),
    };
    let poster = window.poster();
    std::thread::spawn(move || {
        let _com = Com::for_shell();
        let tell = |change: &dyn Fn(&mut Found)| {
            if let Ok(mut found) = found.lock() {
                change(&mut found);
            }
            poster.post(0);
        };
        let mut entries = folders::describe(&paths);
        if let Some(root) = paths.iter().find(|p| p.len() == 3) {
            let drives = folders::drives().into_iter();
            entries = drives.filter(|d| d.path.as_deref() == Some(root)).collect();
        }
        let target = match &paths[..] {
            [one] if one.to_lowercase().ends_with(".lnk") => folders::link_target(one),
            _ => None,
        };
        let icon = icons::from_path(&paths[0], 96, true);
        if let Ok(mut found) = found.lock() {
            found.icon = icon;
            found.target = target;
        }
        tell(&|f| f.entries = Some(entries.clone()));
        for (e, path) in entries.iter().zip(&paths) {
            if e.is_drive() || e.network_kind().is_some() {
                break;
            }
            let more = if e.is_folder() {
                match folders::measure(path, &stop) {
                    Some(contents) => contents,
                    None => return,
                }
            } else {
                Contents {
                    bytes: e.size,
                    files: 1,
                    folders: 0,
                }
            };
            tell(&|f| {
                f.contents.bytes += more.bytes;
                f.contents.files += more.files;
                f.contents.folders += more.folders;
            });
        }
        tell(&|f| f.done = true);
    });
}
