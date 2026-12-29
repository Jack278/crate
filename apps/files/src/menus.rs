//! Every menu of the file manager.

use std::cell::OnceCell;
use std::rc::Rc;

use crate_common::files::entry::{can_extract, extension};
use crate_common::files::place::Place;
use crate_common::files::sort::{GroupBy, SortBy};
use crate_common::files::views::View;
use crate_common::layout::scale;
use crate_ui::menu::{self, At, Entry, Item};
use crate_ui::shell_rows;
use crate_win::draw::glyph;
use crate_win::files;

use crate::chrome::Hit;
use crate::command::{Command, Menu, Switch};
use crate::frame::{entry_tags, tag_colour, Frame};

/// What a menu row does.
#[derive(Clone)]
enum Choice {
    Do(Command),
    /// Open with this program from the list.
    With(usize),
    /// A command of Windows or another program.
    Shell(u32),
}

type Row = Entry<Choice>;

fn item(text: &str, glyph: &'static str, command: Command) -> Item<Choice> {
    Item::new(text, Choice::Do(command)).glyph(glyph)
}

/// One of several choices, with a tick if it is the current one.
fn option(text: &str, on: bool, command: Command) -> Row {
    Item::new(text, Choice::Do(command)).tick(on).into()
}

pub const SORTS: [(SortBy, &str); 7] = [
    (SortBy::Name, "Name"),
    (SortBy::Modified, "Date changed"),
    (SortBy::Type, "Type"),
    (SortBy::Size, "Size"),
    (SortBy::Created, "Date created"),
    (SortBy::Tag, "Tag"),
    (SortBy::Place, "Folder"),
];

impl Frame {
    /// Show a menu and do what was chosen.
    fn choose(self: &Rc<Self>, at: At, rows: Vec<Row>) {
        let theme = self.app.theme.get();
        let window = self.window();
        if let Some(Choice::Do(command)) = menu::show(&self.app.factory, theme, &window, at, rows) {
            self.act(command);
        }
    }

    /// An item that is greyed out if it makes no sense now.
    fn able(&self, text: &str, glyph: &'static str, command: Command) -> Item<Choice> {
        let can = self.can(&command);
        item(text, glyph, command).enabled(can)
    }

    pub fn open_menu(self: &Rc<Self>, menu: Menu) {
        let area = {
            let state = self.state.borrow();
            let hit = Hit::Button(Command::Menu(menu));
            let part = state.chrome.parts.iter().find(|p| p.hit == hit);
            part.map(|p| p.area)
        };
        let window = self.window();
        let at = area.map_or(At::Mouse, |a| At::Under(window.rect_to_screen(a)));
        let rows = match menu {
            Menu::New => self.new_rows(),
            Menu::Sort => self.sort_rows(),
            Menu::View => self.view_rows(),
            Menu::Select => self.select_rows(),
            Menu::More => self.more_rows(),
        };
        self.choose(at, rows);
    }

    fn new_rows(&self) -> Vec<Row> {
        new_rows(self.can(&Command::NewFolder))
    }

    fn sort_rows(&self) -> Vec<Row> {
        let state = self.state.borrow();
        let Some(pane) = state.pane() else {
            return Vec::new();
        };
        sort_rows(pane.look, pane.extra_column().is_some())
    }

    fn view_rows(&self) -> Vec<Row> {
        let state = self.state.borrow();
        let look = state.pane().map(|p| p.look.view);
        let files = self.app.settings.get().files;
        let keys = |view| match view {
            View::ExtraLarge => "Ctrl+Shift+1",
            View::Large => "Ctrl+Shift+2",
            View::Medium => "Ctrl+Shift+3",
            View::List => "Ctrl+Shift+4",
            View::Tiles => "Ctrl+Shift+5",
            View::Details => "Ctrl+Shift+6",
        };
        let mut rows: Vec<Row> = View::ALL
            .iter()
            .map(|&v| {
                let choice = Choice::Do(Command::View(v));
                let on = look == Some(v);
                Item::new(v.title(), choice).tick(on).keys(keys(v)).into()
            })
            .collect();
        rows.push(Entry::Line);
        for (text, on, switch) in [
            ("File name extensions", files.extensions, Switch::Extensions),
            ("Hidden files", files.hidden, Switch::Hidden),
            ("Item check boxes", files.checkboxes, Switch::Checkboxes),
            ("Compact view", files.compact, Switch::Compact),
            ("Folder sizes", files.folder_sizes, Switch::FolderSizes),
        ] {
            rows.push(option(text, on, Command::Switch(switch)));
        }
        rows.push(Entry::Line);
        let two = state.panes().len() > 1;
        rows.push(option("Two panes", two, Command::TwoPanes));
        let preview = self.app.preview.get();
        let row = Item::new("Preview pane", Choice::Do(Command::PreviewPane));
        rows.push(row.tick(preview).keys("Alt+P").into());
        rows
    }

    fn select_rows(&self) -> Vec<Row> {
        vec![
            item("Everything", glyph::SELECT, Command::SelectAll)
                .keys("Ctrl+A")
                .into(),
            item("Nothing", glyph::CLOSE, Command::SelectNone)
                .keys("Esc")
                .into(),
            item("The other files", glyph::UPDATE, Command::Invert)
                .keys("Ctrl+Shift+I")
                .into(),
            Entry::Line,
            item("Files of the same type", glyph::FILE, Command::SameType).into(),
            item(
                "By name, type, size or date…",
                glyph::FILTER,
                Command::SelectBy,
            )
            .into(),
        ]
    }

    fn more_rows(&self) -> Vec<Row> {
        let mut rows = vec![
            self.able("Undo", glyph::UNDO, Command::Undo)
                .keys("Ctrl+Z")
                .into(),
            self.able("Redo", glyph::REDO, Command::Redo)
                .keys("Ctrl+Y")
                .into(),
            Entry::Line,
        ];
        if self.folder().is_some() {
            rows.push(item("Sort files by rules…", glyph::RULES, Command::Tidy).into());
            rows.push(item("Open Terminal here", glyph::TERMINAL, Command::Terminal).into());
        }
        rows.extend([
            item("Copy this path", glyph::LINK, Command::CopyPath)
                .keys("Ctrl+Shift+C")
                .into(),
            item(
                "Connect a network drive…",
                glyph::NETWORK,
                Command::MapDrive,
            )
            .into(),
            Entry::Line,
            item("Reopen closed tab", glyph::ADD, Command::ReopenTab)
                .keys("Ctrl+Shift+T")
                .into(),
            item("Forget folder views", glyph::VIEW, Command::ForgetViews).into(),
            item("Properties", glyph::INFO, Command::Properties)
                .keys("Alt+Enter")
                .into(),
            item("File settings", glyph::SETTINGS, Command::Settings).into(),
        ]);
        rows
    }

    pub fn tab_menu(self: &Rc<Self>, tab: usize) {
        let count = self.state.borrow().tabs.len();
        let rows = vec![
            item("New tab", glyph::ADD, Command::NewTab)
                .keys("Ctrl+T")
                .into(),
            item("Duplicate tab", glyph::COPY, Command::DuplicateTab(tab)).into(),
            item("Reopen closed tab", glyph::UNDO, Command::ReopenTab)
                .keys("Ctrl+Shift+T")
                .into(),
            Entry::Line,
            item("Close tab", glyph::CLOSE, Command::CloseTab(tab))
                .keys("Ctrl+W")
                .into(),
            item("Close other tabs", "", Command::CloseOthers(tab))
                .enabled(count > 1)
                .into(),
        ];
        self.choose(At::Mouse, rows);
    }

    pub fn address_menu(self: &Rc<Self>) {
        let rows = vec![
            item("Copy this path", glyph::COPY, Command::CopyPath).into(),
            item("Edit address", glyph::RENAME, Command::EditAddress)
                .keys("Ctrl+L")
                .into(),
        ];
        self.act(Command::SelectNone);
        self.choose(At::Mouse, rows);
    }

    pub fn column_menu(self: &Rc<Self>) {
        let columns = self.app.columns.borrow().clone();
        let mut rows = vec![Entry::Heading("Columns".into())];
        for (by, _, on) in columns {
            let name = SORTS.iter().find(|s| s.0 == by).map_or("", |s| s.1);
            // The folder shows up by itself where it is of use.
            if by != SortBy::Place {
                rows.push(option(name, on, Command::Column(by)));
            }
        }
        self.choose(At::Mouse, rows);
    }

    pub fn side_menu(self: &Rc<Self>, row: usize) {
        let row = self.state.borrow().side_rows.get(row).cloned();
        let Some(row) = row else { return };
        let Some(place) = row.place else { return };
        let mut rows: Vec<Row> = vec![
            item("Open", glyph::FOLDER, Command::Go(place.clone())).into(),
            item("Open in new tab", glyph::ADD, Command::Tab(place.clone())).into(),
            item(
                "Open in new window",
                glyph::NEW_WINDOW,
                Command::Window(place.clone()),
            )
            .into(),
            Entry::Line,
        ];
        match &place {
            Place::Folder(path) if row.pinned => {
                rows.push(item("Unpin", glyph::UNPIN, Command::Unpin(path.clone())).into());
            }
            Place::Folder(path) if path.len() == 3 => {
                rows.push(item("Eject", glyph::EJECT, Command::Eject(path.clone())).into());
            }
            Place::Folder(path) => {
                rows.push(item("Pin", glyph::PIN, Command::PinPlace(path.clone())).into());
            }
            Place::RecycleBin => {
                let empty = item("Empty Recycle Bin", glyph::DELETE, Command::EmptyBin);
                rows.push(empty.danger().into());
            }
            Place::Tag(tag) => {
                rows.push(item("Rename tag…", glyph::RENAME, Command::RenameTag(*tag)).into());
            }
            _ => {}
        }
        self.choose(At::Mouse, rows);
    }

    pub fn blank_menu(self: &Rc<Self>) {
        let place = self.place();
        if place == Some(Place::RecycleBin) {
            let rows = vec![
                self.able("Empty Recycle Bin", glyph::DELETE, Command::EmptyBin)
                    .danger()
                    .into(),
                Entry::Line,
                item("Refresh", glyph::REFRESH, Command::Refresh).into(),
            ];
            return self.choose(At::Mouse, rows);
        }
        let folder = self.folder();
        let (look, extra) = {
            let state = self.state.borrow();
            match state.pane() {
                Some(p) => (p.look, p.extra_column().is_some()),
                None => return,
            }
        };
        let mut rows: Vec<Row> = Vec::new();
        if folder.is_some() {
            rows.push(Item::sub("New", || new_rows(true)).glyph(glyph::ADD).into());
            rows.push(
                self.able("Paste", glyph::PASTE, Command::Paste)
                    .keys("Ctrl+V")
                    .into(),
            );
            rows.push(
                self.able("Paste shortcuts", glyph::LINK, Command::PasteLinks)
                    .into(),
            );
            rows.push(Entry::Line);
        }
        let views = move || {
            let on = |v: View| option(v.title(), look.view == v, Command::View(v));
            View::ALL.iter().map(|v| on(*v)).collect()
        };
        rows.extend([
            Item::sub("View", views).glyph(glyph::VIEW).into(),
            Item::sub("Sort and group", move || sort_rows(look, extra))
                .glyph(glyph::SORT)
                .into(),
            item("Refresh", glyph::REFRESH, Command::Refresh)
                .keys("F5")
                .into(),
            Entry::Line,
        ]);
        let mut background = None;
        if let Some(folder) = &folder {
            rows.push(item("Open Terminal here", glyph::TERMINAL, Command::Terminal).into());
            rows.push(item("Sort files by rules…", glyph::RULES, Command::Tidy).into());
            rows.push(item("Properties", glyph::INFO, Command::Properties).into());
            let (window, folder) = (self.window(), folder.clone());
            let made: Rc<OnceCell<Option<Rc<files::ShellMenu>>>> = Rc::default();
            background = Some(made.clone());
            // Other programs are only asked once somebody wants to see them.
            let more = Item::sub("More options", move || {
                let menu = made.get_or_init(|| {
                    files::ShellMenu::background(&window, &folder)
                        .ok()
                        .map(Rc::new)
                });
                match menu {
                    Some(menu) => shell_rows::shell(menu, None, Choice::Shell),
                    None => Vec::new(),
                }
            });
            rows.push(more.glyph(glyph::MORE).into());
        }
        let theme = self.app.theme.get();
        let window = self.window();
        match menu::show(&self.app.factory, theme, &window, At::Mouse, rows) {
            Some(Choice::Do(command)) => self.act(command),
            Some(Choice::Shell(id)) => {
                let menu = background.and_then(|b| b.get().cloned().flatten());
                if let Some(menu) = menu {
                    self.report(menu.run(id));
                }
            }
            _ => {}
        }
    }

    /// The menu key opens the menu next to what is selected.
    pub fn menu_by_key(self: &Rc<Self>) {
        self.lay_out();
        let area = {
            let state = self.state.borrow();
            state.pane().and_then(|p| {
                let at = p.focus.filter(|_| p.marked() > 0)?;
                p.area(at, state.chrome.dpi)
            })
        };
        match area {
            Some(a) => {
                let window = self.window();
                let (x, y) = window.to_screen((a.left + a.right) / 2, (a.top + a.bottom) / 2);
                self.item_menu(Some((x, y)));
            }
            None => self.blank_menu(),
        }
    }

    /// For computers and the folders they share.
    fn network_menu(self: &Rc<Self>, at: At, paths: &[String]) {
        let mut rows: Vec<Row> = vec![
            item("Open", glyph::FOLDER, Command::Open)
                .keys("Enter")
                .into(),
            item("Open in new tab", glyph::ADD, Command::OpenInTab)
                .keys("Ctrl+Enter")
                .into(),
            item(
                "Open in new window",
                glyph::NEW_WINDOW,
                Command::OpenInWindow,
            )
            .into(),
            Entry::Line,
        ];
        if let [path] = paths {
            rows.push(item("Pin", glyph::PIN, Command::PinPlace(path.clone())).into());
        }
        rows.extend([
            item("Copy path", glyph::LINK, Command::CopyPath)
                .keys("Ctrl+Shift+C")
                .into(),
            item(
                "Connect a network drive…",
                glyph::NETWORK,
                Command::MapDrive,
            )
            .into(),
        ]);
        self.choose(at, rows);
    }

    pub fn item_menu(self: &Rc<Self>, at: Option<(i32, i32)>) {
        let at = at.map_or(At::Mouse, |(x, y)| At::Point(x, y));
        let paths = self.selected_paths();
        let Some(first) = paths.first().cloned() else {
            return;
        };
        let place = self.place().unwrap_or(Place::Home);
        match place {
            Place::RecycleBin => {
                let rows = vec![
                    item("Restore", glyph::UNDO, Command::Restore).into(),
                    item("Delete for good", glyph::DELETE, Command::Erase)
                        .danger()
                        .into(),
                    Entry::Line,
                    item("Properties", glyph::INFO, Command::Properties).into(),
                ];
                return self.choose(at, rows);
            }
            Place::Zip { .. } => {
                let rows = vec![
                    item("Open", glyph::FILE, Command::Open).into(),
                    item("Extract all", glyph::ARCHIVE, Command::Extract).into(),
                ];
                return self.choose(at, rows);
            }
            _ => {}
        }
        let network = {
            let state = self.state.borrow();
            state.pane().is_some_and(|p| p.on_network())
        };
        if network {
            return self.network_menu(at, &paths);
        }
        let (folders, drive, tag) = {
            let state = self.state.borrow();
            let Some(pane) = state.pane() else { return };
            let selected = pane.selected();
            let tags = self.app.tags.borrow();
            (
                selected.iter().all(|e| e.is_folder()),
                selected.iter().any(|e| e.is_drive()),
                tags.of(&first),
            )
        };
        let single = paths.len() == 1;
        let ending = extension(&first).to_lowercase();
        let archives = !folders
            && paths
                .iter()
                .all(|p| can_extract(&extension(p).to_lowercase()));
        let elsewhere = !matches!(place, Place::Folder(_));
        let mut rows: Vec<Row> = Vec::new();
        if !drive {
            rows.push(Entry::Strip(vec![
                self.able("Cut", glyph::CUT, Command::Cut),
                item("Copy", glyph::COPY, Command::Copy),
                self.able("Rename", glyph::RENAME, Command::Rename),
                self.able("Delete", glyph::DELETE, Command::Delete).danger(),
            ]));
            rows.push(Entry::Line);
        }
        let open = if folders { glyph::FOLDER } else { glyph::FILE };
        rows.push(item("Open", open, Command::Open).keys("Enter").into());
        let openers = Rc::new(OnceCell::new());
        if folders {
            rows.push(
                item("Open in new tab", glyph::ADD, Command::OpenInTab)
                    .keys("Ctrl+Enter")
                    .into(),
            );
            let open_in = || {
                vec![
                    item("New window", glyph::NEW_WINDOW, Command::OpenInWindow).into(),
                    item("Other pane", glyph::TWO_PANES, Command::OpenInOtherPane).into(),
                ]
            };
            rows.push(
                Item::sub("Open in", open_in)
                    .glyph(glyph::NEW_WINDOW)
                    .into(),
            );
        } else if single {
            let (found, size) = (openers.clone(), scale(16, self.window().dpi()));
            let kind = ending.clone();
            let with = Item::sub("Open with", move || {
                let list = found.get_or_init(|| files::openers(&kind));
                let mut rows = shell_rows::openers(list, size, Choice::With);
                rows.push(Entry::Line);
                rows.push(item("Choose another app", glyph::APP, Command::ChooseProgram).into());
                rows
            });
            rows.push(with.glyph(glyph::OPEN_WITH).into());
            if matches!(ending.as_str(), "exe" | "msi" | "bat" | "cmd" | "lnk") {
                let admin = "Run as administrator";
                rows.push(item(admin, glyph::SHIELD, Command::Administrator).into());
            }
        }
        if single && !drive {
            rows.push(
                item("Preview", glyph::EYE, Command::Peek)
                    .keys("Space")
                    .into(),
            );
        }
        if elsewhere && !drive {
            let show = "Show in its folder";
            rows.push(item(show, glyph::FOLDER, Command::ShowInFolder).into());
        }
        rows.push(Entry::Line);
        if !drive {
            let names: Vec<String> = {
                let tags = self.app.tags.borrow();
                (0..entry_tags())
                    .map(|t| tags.name(t).to_string())
                    .collect()
            };
            let tags = move || {
                let mut rows: Vec<Row> = names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let row = item(name, glyph::TAG, Command::Tag(Some(i)));
                        row.colour(tag_colour(i)).into()
                    })
                    .collect();
                rows.push(Entry::Line);
                let none = item("No tag", glyph::CLOSE, Command::Tag(None));
                rows.push(none.enabled(tag.is_some()).into());
                rows
            };
            let row = Item::sub("Tag", tags).glyph(glyph::TAG);
            rows.push(
                match tag {
                    Some(tag) => row.colour(tag_colour(tag)),
                    None => row,
                }
                .into(),
            );
        }
        if folders {
            let pinned = self
                .app
                .pins
                .borrow()
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&first));
            rows.push(if pinned && single {
                item("Unpin", glyph::UNPIN, Command::Unpin(first.clone())).into()
            } else {
                item("Pin to the side", glyph::PIN, Command::Pin).into()
            });
        }
        if drive {
            rows.push(item("Eject", glyph::EJECT, Command::Eject(first.clone())).into());
        }
        if archives {
            rows.push(item("Extract", glyph::ARCHIVE, Command::Extract).into());
        } else if !drive && !elsewhere {
            rows.push(item("Compress to ZIP", glyph::ARCHIVE, Command::Compress).into());
        }
        if self.other_folder().is_some() && !drive {
            let copy = "Copy to other pane";
            let shift = "Move to other pane";
            rows.push(item(copy, glyph::TWO_PANES, Command::CopyAcross).into());
            rows.push(item(shift, "", Command::MoveAcross).into());
        }
        rows.push(
            item("Copy path", glyph::LINK, Command::CopyPath)
                .keys("Ctrl+Shift+C")
                .into(),
        );
        rows.push(Entry::Line);
        rows.push(
            item("Properties", glyph::INFO, Command::Properties)
                .keys("Alt+Enter")
                .into(),
        );
        let made: Rc<OnceCell<Option<Rc<files::ShellMenu>>>> = Rc::default();
        let more = {
            let (made, window, paths) = (made.clone(), self.window(), paths.clone());
            Item::sub("More options", move || {
                let menu =
                    made.get_or_init(|| files::ShellMenu::new(&window, &paths).ok().map(Rc::new));
                match menu {
                    Some(menu) => shell_rows::shell(menu, None, Choice::Shell),
                    None => Vec::new(),
                }
            })
        };
        rows.push(more.glyph(glyph::MORE).into());
        let theme = self.app.theme.get();
        let window = self.window();
        match menu::show(&self.app.factory, theme, &window, at, rows) {
            Some(Choice::Do(command)) => self.act(command),
            Some(Choice::With(i)) => {
                if let Some(opener) = openers.get().and_then(|o: &Vec<files::Opener>| o.get(i)) {
                    self.report(opener.open(&paths));
                }
            }
            Some(Choice::Shell(id)) => {
                if let Some(menu) = made.get().cloned().flatten() {
                    self.report(menu.run(id));
                }
            }
            None => {}
        }
    }
}

fn new_rows(can: bool) -> Vec<Row> {
    let row = |text: &str, glyph, command| item(text, glyph, command).enabled(can);
    vec![
        row("Folder", glyph::NEW_FOLDER, Command::NewFolder)
            .keys("Ctrl+Shift+N")
            .into(),
        Entry::Line,
        row(
            "Text file",
            glyph::FILE,
            Command::NewFile("New text file.txt"),
        )
        .into(),
        row(
            "Markdown file",
            glyph::FILE,
            Command::NewFile("New notes.md"),
        )
        .into(),
        row("Empty file", glyph::FILE, Command::NewFile("New file")).into(),
    ]
}

fn sort_rows(look: crate_common::files::views::Shown, extra: bool) -> Vec<Row> {
    let mut rows: Vec<Row> = SORTS
        .iter()
        .filter(|s| s.0 != SortBy::Place || extra)
        .map(|(by, name)| option(name, look.by == *by, Command::Sort(*by)))
        .collect();
    rows.push(Entry::Line);
    rows.push(option(
        "Ascending",
        !look.descending,
        Command::Descending(false),
    ));
    rows.push(option(
        "Descending",
        look.descending,
        Command::Descending(true),
    ));
    rows.push(Entry::Line);
    let group = move || {
        [
            (GroupBy::None, "No groups"),
            (GroupBy::Name, "Name"),
            (GroupBy::Modified, "Date changed"),
            (GroupBy::Type, "Type"),
            (GroupBy::Size, "Size"),
            (GroupBy::Tag, "Tag"),
        ]
        .into_iter()
        .map(|(by, name)| option(name, look.group == by, Command::Group(by)))
        .collect()
    };
    rows.push(Item::sub("Group by", group).glyph(glyph::LIST).into());
    rows
}
