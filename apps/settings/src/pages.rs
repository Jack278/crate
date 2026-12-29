//! What each settings page contains. No state and no windows.

use crate_common::files::views::View;
use crate_common::settings::{Accent, Edge, Files, Look, Opening, Place, Settings, Size};
use crate_common::settings_pages::SECTIONS;
use crate_ui::{Element, Stack, Widget};
use crate_win::draw::{glyph, Font};
use crate_win::theme::{accent, Theme};

pub const WIDTH: i32 = 860;
pub const HEIGHT: i32 = 620;
const SIDE: i32 = 216;
const EDGE: i32 = 28;
const INSIDE: i32 = 18;
const GAP: i32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The way into the Settings app of Windows.
    Home,
    Appearance,
    Taskbar,
    Start,
    Files,
    FileActions,
    System,
}

impl Page {
    const ALL: [Page; 7] = [
        Page::Home,
        Page::Appearance,
        Page::Taskbar,
        Page::Start,
        Page::Files,
        Page::FileActions,
        Page::System,
    ];

    /// The word that opens this page from the command line.
    pub fn from_word(word: &str) -> Option<Page> {
        Some(match word {
            "home" => Page::Home,
            "appearance" => Page::Appearance,
            "taskbar" => Page::Taskbar,
            "start" => Page::Start,
            "files" => Page::Files,
            "file-actions" => Page::FileActions,
            "system" => Page::System,
            _ => return None,
        })
    }

    fn title(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Appearance => "Appearance",
            Page::Taskbar => "Taskbar",
            Page::Start => "Start and search",
            Page::Files => "File display",
            Page::FileActions => "File actions",
            Page::System => "About",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Page::Home => glyph::HOME,
            Page::Appearance => glyph::COLOUR,
            Page::Taskbar => glyph::TASKBAR,
            Page::Start => glyph::START,
            Page::Files => glyph::FOLDER,
            Page::FileActions => glyph::OPEN_WITH,
            Page::System => glyph::INFO,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Go(Page),
    /// Use these settings from now on.
    Use(Settings),
    Open(&'static str),
}

pub fn build(page: Page, s: &Settings, theme: &Theme, dpi: u32) -> Vec<Element<Action>> {
    let mut b = Builder {
        stack: Stack::new(dpi, WIDTH),
        y: 24,
    };
    b.side_bar(page);
    b.text(24, 40, page.title(), Font::Title, false);
    b.y = 80;
    match page {
        Page::Home => home(&mut b),
        Page::Appearance => appearance(&mut b, s, theme),
        Page::Taskbar => taskbar(&mut b, s),
        Page::Start => start(&mut b, s, theme),
        Page::Files => file_display(&mut b, s),
        Page::FileActions => file_actions(&mut b, s),
        Page::System => system(&mut b),
    }
    b.stack.elements
}

struct Builder {
    stack: Stack<Action>,
    y: i32,
}

impl Builder {
    fn place(&mut self, at: (i32, i32, i32, i32), widget: Widget, action: Option<Action>) {
        let area = self.stack.rect(at.0, at.1, at.2, at.3);
        self.stack.place(area, widget, action);
    }

    fn side_bar(&mut self, page: Page) {
        self.words((26, 24, 170, 40), "Crate", Font::Title, false);
        for (i, p) in Page::ALL.into_iter().enumerate() {
            let row = Widget::Row {
                glyph: p.glyph(),
                title: p.title().into(),
                detail: String::new(),
                mark: "",
                on: p == page,
            };
            let y = 80 + 44 * i as i32;
            self.place((14, y, SIDE - 28, 40), row, Some(Action::Go(p)));
        }
    }

    fn words(&mut self, at: (i32, i32, i32, i32), text: &str, font: Font, muted: bool) {
        let text = Widget::Text {
            text: text.into(),
            font,
            muted,
        };
        self.place(at, text, None);
    }

    fn text(&mut self, y: i32, height: i32, text: &str, font: Font, muted: bool) {
        self.words((SIDE + EDGE, y, 500, height), text, font, muted);
    }

    /// Start a card and write its title. Returns where its contents begin.
    fn card(&mut self, height: i32, title: &str, detail: &str) -> i32 {
        let top = self.y;
        self.place((SIDE + EDGE, top, card_width(), height), Widget::Box, None);
        let left = SIDE + EDGE + INSIDE;
        self.words((left, top + 12, 420, 22), title, Font::Strong, false);
        self.words((left, top + 33, 440, 18), detail, Font::Small, true);
        self.y += height + GAP;
        top + 60
    }

    /// A card with one row of choices.
    fn choices(&mut self, title: &str, detail: &str, options: &[(&str, bool, Settings)]) {
        let y = self.card(108, title, detail);
        let room = card_width() - 2 * INSIDE;
        let gap = 8;
        let count = options.len() as i32;
        let width = (room - gap * (count - 1)) / count;
        for (i, (text, on, settings)) in options.iter().enumerate() {
            let left = SIDE + EDGE + INSIDE + (width + gap) * i as i32;
            let choice = Widget::Choice {
                text: text.to_string(),
                on: *on,
            };
            let action = Action::Use(*settings);
            self.place((left, y, width, 34), choice, Some(action));
        }
    }

    fn switch(&mut self, title: &str, detail: &str, on: bool, settings: Settings) {
        let y = self.card(64, title, detail);
        let left = SIDE + EDGE + card_width() - INSIDE - 44;
        let action = Some(Action::Use(settings));
        self.place((left, y - 40, 44, 24), Widget::Switch(on), action);
    }

    /// One card with a line for each switch, for pages that have many.
    fn switches(&mut self, s: &Settings, lines: &[(&str, &str, Field)]) {
        const LINE: i32 = 54;
        let height = LINE * lines.len() as i32 + 8;
        let (left, top) = (SIDE + EDGE, self.y + 4);
        self.place((left, self.y, card_width(), height), Widget::Box, None);
        for (i, (title, detail, field)) in lines.iter().enumerate() {
            let y = top + LINE * i as i32;
            self.words((left + INSIDE, y + 6, 440, 22), title, Font::Strong, false);
            self.words((left + INSIDE, y + 27, 460, 18), detail, Font::Small, true);
            let mut changed = *s;
            let on = {
                let on = field(&mut changed.files);
                *on = !*on;
                !*on
            };
            let at = (left + card_width() - INSIDE - 44, y + 15, 44, 24);
            self.place(at, Widget::Switch(on), Some(Action::Use(changed)));
        }
        self.y += height + GAP;
    }

    fn link(&mut self, glyph: &'static str, title: &str, detail: &str, action: Action) {
        let row = Widget::Row {
            glyph,
            title: title.into(),
            detail: detail.into(),
            mark: glyph::NEXT,
            on: false,
        };
        let at = (SIDE + EDGE, self.y, card_width(), 52);
        self.place(at, Widget::Box, None);
        self.place(at, row, Some(action));
        self.y += 52 + 6;
    }
}

/// Which switch of the file manager a line is about.
type Field = fn(&mut Files) -> &mut bool;

fn card_width() -> i32 {
    WIDTH - SIDE - 2 * EDGE
}

fn appearance(b: &mut Builder, s: &Settings, theme: &Theme) {
    let look = |text, look| (text, s.look == look, Settings { look, ..*s });
    b.choices(
        "Colour mode",
        "For the taskbar, Start, menus and this window",
        &[
            look("Same as Windows", Look::System),
            look("Light", Look::Light),
            look("Dark", Look::Dark),
        ],
    );
    let y = b.card(114, "Accent colour", "Marks what is active or selected");
    for (i, &choice) in Accent::ALL.iter().enumerate() {
        let left = SIDE + EDGE + INSIDE + 48 * i as i32;
        let swatch = Widget::Swatch {
            colour: accent(choice, theme.dark),
            on: s.accent == choice,
        };
        let action = Action::Use(Settings {
            accent: choice,
            ..*s
        });
        b.place((left, y, 38, 38), swatch, Some(action));
    }
}

fn taskbar(b: &mut Builder, s: &Settings) {
    let edge = |text, bar_edge| (text, s.bar_edge == bar_edge, Settings { bar_edge, ..*s });
    b.choices(
        "Position",
        "Which side of the screen the taskbar is on",
        &[
            edge("Bottom", Edge::Bottom),
            edge("Top", Edge::Top),
            edge("Left", Edge::Left),
            edge("Right", Edge::Right),
        ],
    );
    let icons = |text, icons| {
        let settings = Settings {
            bar_icons: icons,
            ..*s
        };
        (text, s.bar_icons == icons, settings)
    };
    let (first, last) = if s.bar_edge.is_side() {
        ("Top", "Bottom")
    } else {
        ("Left", "Right")
    };
    b.choices(
        "Icons",
        "Where the Start button and your apps sit on the taskbar",
        &[
            icons(first, Place::Start),
            icons("Centre", Place::Centre),
            icons(last, Place::End),
        ],
    );
    let size = |text, bar_size| (text, s.bar_size == bar_size, Settings { bar_size, ..*s });
    b.choices(
        "Size",
        "How thick the taskbar is",
        &[
            size("Small", Size::Small),
            size("Normal", Size::Normal),
            size("Large", Size::Large),
        ],
    );
}

fn start(b: &mut Builder, s: &Settings, theme: &Theme) {
    let y = b.card(
        216,
        "Position",
        "Pick where Start opens. This is a picture of your screen",
    );
    // A small screen with the taskbar where it really is.
    let (left, width, height) = (SIDE + EDGE + INSIDE, 232, 138);
    let screen = Widget::Fill(theme.background);
    b.place((left, y, width, height), screen, None);
    let bar = 10;
    let (bar_at, free) = match s.bar_edge {
        Edge::Bottom => (
            (left, y + height - bar, width, bar),
            (left, y, width, height - bar),
        ),
        Edge::Top => ((left, y, width, bar), (left, y + bar, width, height - bar)),
        Edge::Left => ((left, y, bar, height), (left + bar, y, width - bar, height)),
        Edge::Right => (
            (left + width - bar, y, bar, height),
            (left, y, width - bar, height),
        ),
    };
    b.place(bar_at, Widget::Fill(theme.muted), None);
    let gap = 6;
    let cell = ((free.2 - 4 * gap) / 3, (free.3 - 4 * gap) / 3);
    let order = [Place::Start, Place::Centre, Place::End];
    for (row, &down) in order.iter().enumerate() {
        for (column, &across) in order.iter().enumerate() {
            let at = (
                free.0 + gap + (cell.0 + gap) * column as i32,
                free.1 + gap + (cell.1 + gap) * row as i32,
                cell.0,
                cell.1,
            );
            let start = (across, down);
            let action = Action::Use(Settings { start, ..*s });
            b.place(at, Widget::Spot(s.start == start), Some(action));
        }
    }
    let name = place_name(s.start);
    b.words((left + width + 24, y, 240, 22), name, Font::Strong, false);

    b.switch(
        "Names under icons",
        "Show the names of pinned apps and folders",
        s.start_names,
        Settings {
            start_names: !s.start_names,
            ..*s
        },
    );
    b.switch(
        "Find files",
        "Show files in search results",
        s.search_files,
        Settings {
            search_files: !s.search_files,
            ..*s
        },
    );
    b.switch(
        "Find folders",
        "Show folders in search results",
        s.search_folders,
        Settings {
            search_folders: !s.search_folders,
            ..*s
        },
    );
}

fn file_display(b: &mut Builder, s: &Settings) {
    let view = |text, view| {
        let files = Files { view, ..s.files };
        (text, s.files.view == view, Settings { files, ..*s })
    };
    b.choices(
        "View",
        "For folders that have no view of their own yet",
        &[
            view("Details", View::Details),
            view("List", View::List),
            view("Tiles", View::Tiles),
            view("Medium", View::Medium),
            view("Large", View::Large),
            view("Largest", View::ExtraLarge),
        ],
    );
    b.switches(
        s,
        &[
            (
                "File name extensions",
                "Show endings such as .txt and .jpg",
                |f| &mut f.extensions,
            ),
            (
                "Hidden files",
                "Show files and folders that are marked as hidden",
                |f| &mut f.hidden,
            ),
            (
                "Protected system files",
                "Show files that Windows needs. Best left off",
                |f| &mut f.system,
            ),
            (
                "Item check boxes",
                "Select several files without holding Ctrl",
                |f| &mut f.checkboxes,
            ),
            (
                "Compact view",
                "Less space between rows, so more fits on the screen",
                |f| &mut f.compact,
            ),
            (
                "Folder sizes",
                "Add up what is in each folder, on this computer's own drives",
                |f| &mut f.folder_sizes,
            ),
            (
                "Folders first",
                "Keep folders above files in every order",
                |f| &mut f.folders_first,
            ),
        ],
    );
}

fn file_actions(b: &mut Builder, s: &Settings) {
    let open = |text, opening| {
        let files = Files { opening, ..s.files };
        (text, s.files.opening == opening, Settings { files, ..*s })
    };
    b.choices(
        "Start with",
        "What a new file window shows",
        &[
            open("Home", Opening::Home),
            open("Downloads", Opening::Downloads),
            open("Documents", Opening::Documents),
            open("Last tabs", Opening::LastTabs),
        ],
    );
    b.switches(
        s,
        &[
            (
                "Change extensions when renaming",
                "When off, renaming only changes the part before the last dot",
                |f| &mut f.edit_extensions,
            ),
            (
                "Open with one click",
                "Hold Ctrl or drag a frame to select instead",
                |f| &mut f.single_click,
            ),
            (
                "Ask before deleting",
                "Even if files only go to the Recycle Bin",
                |f| &mut f.confirm_delete,
            ),
            (
                "Use tabs",
                "Folders opened by other programs become a tab, not a window",
                |f| &mut f.in_tabs,
            ),
            (
                "Remember each folder's view",
                "Keep the view, order and groups you pick for a folder",
                |f| &mut f.remember_views,
            ),
            (
                "Recent files",
                "Show files you opened lately on the Home page",
                |f| &mut f.recent,
            ),
            (
                "Use Crate for all folders",
                "Open folders in Crate when other programs show them",
                |f| &mut f.take_folders,
            ),
        ],
    );
}

fn place_name((across, down): (Place, Place)) -> &'static str {
    match (down, across) {
        (Place::Start, Place::Start) => "Top left",
        (Place::Start, Place::Centre) => "Top middle",
        (Place::Start, Place::End) => "Top right",
        (Place::Centre, Place::Start) => "Middle left",
        (Place::Centre, Place::Centre) => "Middle",
        (Place::Centre, Place::End) => "Middle right",
        (Place::End, Place::Start) => "Bottom left",
        (Place::End, Place::Centre) => "Bottom middle",
        (Place::End, Place::End) => "Bottom right",
    }
}

/// Two columns with the main sections of the Settings app.
fn home(b: &mut Builder) {
    const SYMBOLS: [&str; 12] = [
        glyph::SETTINGS,
        glyph::SYSTEM,
        glyph::BLUETOOTH,
        glyph::WIFI,
        glyph::BRUSH,
        glyph::APP,
        glyph::USER,
        glyph::CLOCK,
        glyph::GAMES,
        glyph::ACCESS,
        glyph::SHIELD,
        glyph::UPDATE,
    ];
    b.text(68, 18, "Open a part of Windows settings", Font::Small, true);
    b.y = 104;
    let width = (card_width() - GAP) / 2;
    for (i, (&(title, detail, page), glyph)) in SECTIONS.iter().zip(SYMBOLS).enumerate() {
        let (across, down) = (i as i32 % 2, i as i32 / 2);
        let at = (
            SIDE + EDGE + (width + GAP) * across,
            b.y + 66 * down,
            width,
            58,
        );
        let row = Widget::Row {
            glyph,
            title: title.into(),
            detail: detail.into(),
            mark: glyph::NEXT,
            on: false,
        };
        b.place(at, Widget::Box, None);
        b.place(at, row, Some(Action::Open(page)));
    }
}

fn system(b: &mut Builder) {
    let defaults = Action::Use(Settings::default());
    b.link(
        glyph::UNDO,
        "Reset Crate settings",
        "Go back to how everything looked at first. Pins and folders stay",
        defaults,
    );
    let version = format!("Crate {}", env!("CARGO_PKG_VERSION"));
    b.text(HEIGHT - 44, 20, &version, Font::Small, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_and_no_two_controls_overlap() {
        for &bar_edge in Edge::ALL {
            for dpi in [96, 120, 144, 192] {
                for page in Page::ALL {
                    let s = Settings {
                        bar_edge,
                        look: Look::Dark,
                        ..Settings::default()
                    };
                    let all = build(page, &s, &Theme::of(&s), dpi);
                    let scale = |v| crate_common::layout::scale(v, dpi);
                    for e in &all {
                        let inside = e.area.left >= 0
                            && e.area.right <= scale(WIDTH)
                            && e.area.bottom <= scale(HEIGHT);
                        assert!(inside, "{page:?} {dpi} {:?}", e.widget);
                    }
                    let controls: Vec<_> = all.iter().filter(|e| e.action.is_some()).collect();
                    for (i, a) in controls.iter().enumerate() {
                        for b in &controls[i + 1..] {
                            let apart = a.area.right <= b.area.left
                                || b.area.right <= a.area.left
                                || a.area.bottom <= b.area.top
                                || b.area.bottom <= a.area.top;
                            assert!(apart, "{page:?} {:?} {:?}", a.widget, b.widget);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn home_opens_every_section_of_windows_settings() {
        let s = Settings::default();
        let opened: Vec<_> = build(Page::Home, &s, &Theme::of(&s), 96)
            .into_iter()
            .filter_map(|e| match e.action {
                Some(Action::Open(page)) => Some(page),
                _ => None,
            })
            .collect();
        let sections: Vec<_> = SECTIONS.iter().map(|s| s.2).collect();
        assert_eq!(opened, sections);
        assert_eq!(Page::from_word("home"), Some(Page::Home));
    }

    #[test]
    fn every_file_switch_can_be_changed() {
        let s = Settings::default();
        let mut lines = Vec::new();
        for page in [Page::Files, Page::FileActions] {
            for e in build(page, &s, &Theme::of(&s), 96) {
                if let (Widget::Switch(on), Some(Action::Use(to))) = (e.widget, e.action) {
                    let (old, new) = (s.to_lines(), to.to_lines());
                    let changed: Vec<_> = old.iter().zip(&new).filter(|(a, b)| a != b).collect();
                    assert_eq!(changed.len(), 1);
                    assert!(changed[0].0.ends_with(if on { "=on" } else { "=off" }));
                    lines.push(changed[0].0.clone());
                }
            }
        }
        lines.sort();
        lines.dedup();
        assert_eq!(lines.len(), 14);
    }

    #[test]
    fn start_offers_all_nine_places() {
        let s = Settings::default();
        let all = build(Page::Start, &s, &Theme::of(&s), 96);
        let spots: Vec<_> = all
            .iter()
            .filter_map(|e| match (&e.widget, &e.action) {
                (Widget::Spot(on), Some(Action::Use(to))) => Some((*on, place_name(to.start))),
                _ => None,
            })
            .collect();
        assert_eq!(spots.len(), 9);
        assert_eq!((spots[0].1, spots[8].1), ("Top left", "Bottom right"));
        assert_eq!(spots.iter().filter(|s| s.0).count(), 1);
    }
}
