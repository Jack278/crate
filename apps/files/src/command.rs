//! Everything the user can do, no matter if by button, menu or keys.

use std::rc::Rc;

use crate_common::files::entry::{can_extract, extension, free_name, stem, Entry};
use crate_common::files::place::{leaf, parent, Place};
use crate_common::files::sort::{GroupBy, SortBy};
use crate_common::files::views::View;
use crate_common::settings::Settings;
use crate_win::files::{self, Operation};
use crate_win::shell_menu::HostedMenu;
use crate_win::{clipboard, folders, process, shell};

use crate::app::After;
use crate::frame::Frame;
use crate::properties;
use crate::sheets;
use crate::workers::Work;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    New,
    Sort,
    View,
    Select,
    More,
}

/// Settings that are also in the View menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Extensions,
    Hidden,
    Checkboxes,
    Compact,
    FolderSizes,
}

impl Switch {
    pub fn field(self, s: &mut Settings) -> &mut bool {
        match self {
            Switch::Extensions => &mut s.files.extensions,
            Switch::Hidden => &mut s.files.hidden,
            Switch::Checkboxes => &mut s.files.checkboxes,
            Switch::Compact => &mut s.files.compact,
            Switch::FolderSizes => &mut s.files.folder_sizes,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Menu(Menu),
    Back,
    Forward,
    Up,
    Refresh,
    Go(Place),
    NewTab,
    /// In a new tab, without leaving this one.
    Tab(Place),
    Window(Place),
    CloseTab(usize),
    CloseOthers(usize),
    DuplicateTab(usize),
    ReopenTab,
    NextTab(bool),
    CloseWindow,
    EditAddress,
    Find,
    NewFolder,
    /// A new empty file with this name.
    NewFile(&'static str),
    Cut,
    Copy,
    Paste,
    PasteLinks,
    Rename,
    Delete,
    Erase,
    Restore,
    EmptyBin,
    Undo,
    Redo,
    Open,
    OpenInTab,
    OpenInWindow,
    OpenInOtherPane,
    ChooseProgram,
    Administrator,
    ShowInFolder,
    CopyPath,
    CopyAcross,
    MoveAcross,
    Compress,
    /// Into a folder named after the archive.
    Extract,
    Properties,
    Terminal,
    Pin,
    PinPlace(String),
    Unpin(String),
    Tag(Option<usize>),
    RenameTag(usize),
    Sort(SortBy),
    Descending(bool),
    Group(GroupBy),
    View(View),
    ForgetViews,
    Column(SortBy),
    SelectAll,
    SelectNone,
    Invert,
    SameType,
    SelectBy,
    TwoPanes,
    OtherPane,
    PreviewPane,
    Peek,
    Switch(Switch),
    Tidy,
    MapDrive,
    Eject(String),
    Settings,
}

/// The names that are used in a folder already.
fn used(entries: &[Entry]) -> impl Fn(&str) -> bool + '_ {
    |name| entries.iter().any(|e| e.name.eq_ignore_ascii_case(name))
}

impl Frame {
    /// Whether a command makes sense right now. Greyed out otherwise.
    pub fn can(&self, command: &Command) -> bool {
        let state = self.state.borrow();
        let Some(pane) = state.pane() else {
            return false;
        };
        let some = pane.ready() && pane.marked() > 0;
        let folder = pane.place.folder().is_some();
        let real = !matches!(pane.place, Place::RecycleBin | Place::Zip { .. });
        // Drives, computers and shares are not files that could go elsewhere.
        let top = pane.place == Place::Home || pane.on_network();
        match command {
            Command::Back => !pane.back.is_empty(),
            Command::Forward => !pane.forward.is_empty(),
            Command::Up => pane.place != Place::Home,
            Command::Cut | Command::Delete => some && real && !top,
            Command::Copy => some && real,
            Command::Rename => some && real && !top,
            Command::Paste | Command::PasteLinks => folder && clipboard::has_files(),
            Command::NewFolder | Command::NewFile(_) => folder,
            Command::Restore | Command::Erase => some,
            Command::EmptyBin => !pane.entries.is_empty(),
            Command::Undo => self.app.can_undo(),
            Command::Redo => self.app.can_redo(),
            _ => true,
        }
    }

    pub fn act(self: &Rc<Self>, command: Command) {
        let app = self.app.clone();
        match command {
            Command::Menu(menu) => self.open_menu(menu),
            Command::Back => self.retrace(true),
            Command::Forward => self.retrace(false),
            Command::Up => self.go_up(),
            Command::Refresh => self.refresh(),
            Command::Go(place) => self.go(place),
            Command::NewTab => self.open_tab(app.first_place(), true),
            Command::Tab(place) => self.open_tab(place, false),
            Command::Window(place) => {
                app.open_window(vec![vec![place]], None);
            }
            Command::CloseTab(tab) => self.close_tab(tab),
            Command::CloseOthers(tab) => self.close_others(tab),
            Command::DuplicateTab(tab) => self.duplicate_tab(tab),
            Command::ReopenTab => self.reopen_tab(),
            Command::NextTab(back) => self.next_tab(back),
            Command::CloseWindow => self.window().close(),
            Command::EditAddress => self.edit_address(),
            Command::Find => self.edit_search(),
            Command::NewFolder => self.make(true, "New folder"),
            Command::NewFile(name) => self.make(false, name),
            Command::Cut | Command::Copy => self.to_clipboard(command == Command::Cut),
            Command::Paste => self.paste(),
            Command::PasteLinks => {
                if let (Some(files), Some(folder)) = (clipboard::read_files(), self.folder()) {
                    let files = files.paths;
                    app.work(Work::Link { files, folder }, self.after(true));
                }
            }
            Command::Rename => self.rename(),
            Command::Delete => self.delete(false),
            Command::Erase => self.delete(true),
            Command::Restore => {
                let pairs = self.deleted();
                if !pairs.is_empty() {
                    app.work(Work::Restore(pairs), After::default());
                }
            }
            Command::EmptyBin => sheets::ask_to_empty_bin(&app, &self.window()),
            Command::Undo => app.undo(true),
            Command::Redo => app.undo(false),
            Command::Open => self.open_selected(),
            Command::OpenInTab | Command::OpenInWindow | Command::OpenInOtherPane => {
                let places = self.selected_places();
                match command {
                    Command::OpenInTab => {
                        for place in places {
                            self.open_tab(place, false);
                        }
                    }
                    Command::OpenInWindow => {
                        for place in places {
                            app.open_window(vec![vec![place]], None);
                        }
                    }
                    _ => {
                        if let Some(place) = places.into_iter().next() {
                            self.show_across(place);
                        }
                    }
                }
            }
            Command::ChooseProgram => {
                if let Some(path) = self.selected_paths().first() {
                    files::choose_program(&self.window(), path);
                }
            }
            Command::Administrator => {
                if let Some(path) = self.selected_paths().first() {
                    self.report(shell::open_as_administrator(path));
                }
            }
            Command::ShowInFolder => {
                if let Some(path) = self.selected_paths().first() {
                    if let Some(folder) = parent(path) {
                        self.open_tab(Place::Folder(folder), true);
                        self.want(vec![leaf(path).to_string()]);
                    }
                }
            }
            Command::CopyPath => {
                let mut paths = self.selected_paths();
                if paths.is_empty() {
                    paths.extend(self.folder());
                }
                self.report(clipboard::write(&self.window(), &paths.join("\r\n")));
            }
            Command::CopyAcross | Command::MoveAcross => {
                let files = self.selected_paths();
                if let (Some((pane, to)), false) = (self.other_folder(), files.is_empty()) {
                    let operation = match command {
                        Command::CopyAcross => Operation::Copy { files, to },
                        _ => Operation::Move { files, to },
                    };
                    let after = After {
                        pane: Some(pane),
                        select: true,
                        ..After::default()
                    };
                    app.work(Work::Files(operation), after);
                }
            }
            Command::Compress => self.compress(),
            Command::Extract => self.extract(),
            Command::Properties => {
                let mut paths = self.selected_paths();
                if paths.is_empty() {
                    paths.extend(self.folder());
                }
                if !paths.is_empty() {
                    properties::open(&app, &self.window(), paths);
                }
            }
            Command::Terminal => self.terminal(),
            Command::Pin => {
                let mut pins = app.pins.borrow().clone();
                for place in self.selected_places() {
                    if let Place::Folder(path) = place {
                        if !pins.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
                            pins.push(path);
                        }
                    }
                }
                app.set_pins(pins);
            }
            Command::PinPlace(path) => {
                let mut pins = app.pins.borrow().clone();
                if !pins.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
                    pins.push(path);
                    app.set_pins(pins);
                }
            }
            Command::Unpin(path) => {
                let mut pins = app.pins.borrow().clone();
                pins.retain(|p| !p.eq_ignore_ascii_case(&path));
                app.set_pins(pins);
            }
            Command::Tag(tag) => {
                let paths = self.selected_paths();
                {
                    let mut tags = app.tags.borrow_mut();
                    paths.iter().for_each(|p| tags.set(p, tag));
                }
                app.save_tags();
                app.each(|f| f.tags_changed());
            }
            Command::RenameTag(tag) => sheets::rename_tag(&app, &self.window(), tag),
            Command::Sort(by) => self.look(|look| {
                // Dates and sizes are most useful with the largest first.
                let largest = matches!(by, SortBy::Modified | SortBy::Created | SortBy::Size);
                look.descending = if look.by == by {
                    !look.descending
                } else {
                    largest
                };
                look.by = by;
            }),
            Command::Descending(descending) => self.look(|look| look.descending = descending),
            Command::Group(group) => self.look(|look| look.group = group),
            Command::View(view) => self.look(|look| look.view = view),
            Command::ForgetViews => {
                app.views.borrow_mut().clear();
                app.save_views();
                app.each(|f| f.settings_changed());
            }
            Command::Column(by) => {
                for column in app.columns.borrow_mut().iter_mut() {
                    if column.0 == by {
                        column.2 = !column.2;
                    }
                }
                app.each(|f| f.redraw());
            }
            Command::SelectAll => self.select(|p| p.select_where(false, |_| true)),
            Command::SelectNone => self.select(|p| p.select_none()),
            Command::Invert => self.select(|p| p.invert()),
            Command::SameType => self.select(|p| {
                let mut types: Vec<(bool, String)> = Vec::new();
                for e in p.selected() {
                    types.push((e.is_folder(), e.extension()));
                }
                p.select_where(false, |e| types.contains(&(e.is_folder(), e.extension())));
            }),
            Command::SelectBy => sheets::select_by(self),
            Command::TwoPanes => self.toggle_panes(),
            Command::OtherPane => self.other_pane(),
            Command::PreviewPane => {
                app.preview.set(!app.preview.get());
                self.preview_changed();
                app.each(|f| f.changed());
            }
            Command::Peek => self.toggle_peek(),
            Command::Switch(switch) => {
                let mut settings = app.settings.get();
                let field = switch.field(&mut settings);
                *field = !*field;
                app.use_settings(settings);
            }
            Command::Tidy => {
                if let Some(folder) = self.folder() {
                    sheets::tidy(self, folder);
                }
            }
            Command::MapDrive => files::map_network_drive(&self.window()),
            Command::Eject(path) => {
                let menu = HostedMenu::new(&[path]);
                self.report(menu.and_then(|m| m.run_named("eject")));
            }
            Command::Settings => self.report(process::open_settings("files")),
        }
    }

    pub fn report(&self, result: crate_win::Result<()>) {
        if let Err(e) = result {
            self.app.log.write(&format!("command failed: {e}"));
            self.say(&e.message());
        }
    }

    fn after(&self, select: bool) -> After {
        After {
            pane: self.state.borrow().pane().map(|p| p.id),
            select,
            ..After::default()
        }
    }

    fn make(&self, folder: bool, name: &str) {
        let Some(inside) = self.folder() else { return };
        let name = {
            let state = self.state.borrow();
            let Some(pane) = state.pane() else { return };
            free_name(name, folder, used(&pane.entries))
        };
        let operation = if folder {
            Operation::NewFolder { inside, name }
        } else {
            Operation::NewFile { inside, name }
        };
        let after = After {
            rename: true,
            ..self.after(true)
        };
        self.app.work(Work::Files(operation), after);
    }

    fn to_clipboard(&self, cut: bool) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        self.report(clipboard::write_files(&clipboard::Files { paths, cut }));
        // Cut files look faded everywhere.
        self.app.each(|f| f.clipboard_changed());
    }

    fn paste(&self) {
        let (Some(files), Some(to)) = (clipboard::read_files(), self.folder()) else {
            return;
        };
        let operation = if files.cut {
            clipboard::clear(&self.window());
            self.app.each(|f| f.clipboard_changed());
            Operation::Move {
                files: files.paths,
                to,
            }
        } else {
            Operation::Copy {
                files: files.paths,
                to,
            }
        };
        self.app.work(Work::Files(operation), self.after(true));
    }

    fn delete(self: &Rc<Self>, erase: bool) {
        let files = self.selected_paths();
        let in_bin = self.place() == Some(Place::RecycleBin);
        let allowed = self.can(&Command::Delete) || in_bin;
        if files.is_empty() || !allowed {
            return;
        }
        let erase = erase || in_bin;
        if erase || self.app.settings.get().files.confirm_delete {
            sheets::ask_to_delete(&self.app, &self.window(), files, erase);
        } else {
            let work = Work::Files(Operation::Delete { files });
            self.app.work(work, After::default());
        }
    }

    pub fn open_selected(self: &Rc<Self>) {
        let entries: Vec<(Entry, String)> = {
            let state = self.state.borrow();
            let Some(pane) = state.pane() else { return };
            let selected = pane.selected();
            selected
                .iter()
                .map(|e| ((*e).clone(), pane.path(e)))
                .collect()
        };
        match self.place() {
            Some(Place::RecycleBin) => return self.act(Command::Properties),
            Some(Place::Zip { file, inside }) => return self.open_in_zip(&file, &inside, &entries),
            _ => {}
        }
        // Opening a hundred files at once is never what somebody wanted.
        for (i, (entry, path)) in entries.iter().take(30).enumerate() {
            let place = place_of(entry, path);
            match place {
                Some(place) if i == 0 => self.go(place),
                Some(place) => self.open_tab(place, false),
                None => self.app.open_file(path),
            }
        }
    }

    fn open_in_zip(self: &Rc<Self>, file: &str, inside: &str, entries: &[(Entry, String)]) {
        let Some((entry, _)) = entries.first() else {
            return;
        };
        let name = format!("{inside}{}", entry.name);
        if entry.is_folder() {
            return self.go(Place::Zip {
                file: file.into(),
                inside: name + "/",
            });
        }
        // Programs can only open real files, so take this one out first.
        let number = format!("{}-{}", std::process::id(), self.app.number());
        let to = std::env::temp_dir().join("Crate").join(number);
        let path = to.join(name.replace('/', "\\"));
        let work = Work::Extract {
            archive: file.into(),
            to: to.to_string_lossy().into_owned(),
            only: Some(name),
        };
        let after = After {
            open: Some(path.to_string_lossy().into_owned()),
            ..After::default()
        };
        self.app.work_aside(work, after);
    }

    fn compress(&self) {
        let files = self.selected_paths();
        let Some(folder) = files.first().and_then(|f| parent(f)) else {
            return;
        };
        let inside = |f: &&String| parent(f).as_deref() == Some(folder.as_str());
        let names: Vec<String> = files
            .iter()
            .filter(inside)
            .map(|f| leaf(f).to_string())
            .collect();
        let base = match &names[..] {
            [one] if std::path::Path::new(&files[0]).is_file() => stem(one).to_string(),
            [one] => one.clone(),
            _ => leaf(&folder).trim_end_matches(':').to_string(),
        };
        let taken = |n: &str| std::path::Path::new(&folder).join(n).exists();
        let name = free_name(&format!("{base}.zip"), false, taken);
        let archive = crate_common::files::entry::join(&folder, &name);
        let work = Work::Compress {
            folder,
            names,
            archive,
        };
        let after = After {
            rename: true,
            ..self.after(true)
        };
        self.app.work(work, after);
    }

    fn extract(&self) {
        let archives = match self.place() {
            Some(Place::Zip { file, .. }) => vec![file],
            _ => self.selected_paths(),
        };
        let ending = |f: &String| can_extract(&extension(f).to_lowercase());
        for archive in archives.into_iter().filter(ending) {
            let Some(folder) = parent(&archive) else {
                continue;
            };
            let taken = |n: &str| std::path::Path::new(&folder).join(n).exists();
            let name = free_name(stem(leaf(&archive)), true, taken);
            let to = crate_common::files::entry::join(&folder, &name);
            let work = Work::Extract {
                archive,
                to,
                only: None,
            };
            self.app.work(work, self.after(true));
        }
    }

    fn terminal(&self) {
        let Some(folder) = self.folder() else { return };
        // A semicolon would start a second command in Windows Terminal, and a
        // backslash before the quote would hide the quote.
        let path = folder.replace(';', r"\;");
        let path = path
            .strip_suffix('\\')
            .map_or(path.clone(), |p| format!("{p}/"));
        if shell::open_with("wt.exe", &format!("-d \"{path}\"")).is_err() {
            self.report(shell::open_with(
                "powershell.exe",
                &format!(
                    "-NoExit -Command Set-Location -LiteralPath '{}'",
                    folder.replace('\'', "''")
                ),
            ));
        }
    }
}

/// Where opening an entry leads, if that is a place and not a program.
pub fn place_of(entry: &Entry, path: &str) -> Option<Place> {
    if entry.is_folder() {
        return Some(Place::Folder(path.to_string()));
    }
    match entry.extension().as_str() {
        "zip" => Some(Place::Zip {
            file: path.to_string(),
            inside: String::new(),
        }),
        "lnk" => {
            let target = folders::link_target(path)?;
            let folder = !target.starts_with(r"\\") && std::path::Path::new(&target).is_dir();
            folder.then_some(Place::Folder(target))
        }
        _ => None,
    }
}
