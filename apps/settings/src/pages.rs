//! What each settings page contains. No state and no windows.

use crate_common::edit::TextField;
use crate_common::files::views::View;
use crate_common::settings::{Accent, Edge, Files, Look, Opening, Place, Screen, Settings, Size};
use crate_common::settings_pages::SECTIONS;
use crate_common::status::{Part, Status};
use crate_ui::{Element, Stack, Widget};
use crate_win::draw::{glyph, Font};
use crate_win::theme::{accent, calendar_colour, Theme};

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
    Desktop,
    Taskbar,
    /// Belongs to the page above, which leads here.
    TaskbarItems,
    Calendar,
    Start,
    Search,
    Files,
    FileActions,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Google,
    Outlook,
}

/// A calendar that is being linked.
#[derive(Debug, Clone)]
pub struct Linking {
    pub service: Service,
    pub address: TextField,
    /// Trying the address right now.
    pub busy: bool,
    pub problem: Option<&'static str>,
}

/// What the pages show besides the settings themselves.
#[derive(Debug, Clone, Default)]
pub struct Around {
    /// The numbers that Windows gives the monitors.
    pub monitors: Vec<u16>,
    /// The folders that search is limited to.
    pub folders: Vec<String>,
    /// The names of the linked calendars.
    pub calendars: Vec<String>,
    pub linking: Option<Linking>,
    /// The user clicked Uninstall and has not answered the question yet.
    pub removing: bool,
}

/// As many as there is room for on the page.
pub const MOST_FOLDERS: usize = 5;
pub const MOST_CALENDARS: usize = 6;

impl Page {
    const ALL: [Page; 10] = [
        Page::Home,
        Page::Appearance,
        Page::Desktop,
        Page::Taskbar,
        Page::Calendar,
        Page::Start,
        Page::Search,
        Page::Files,
        Page::FileActions,
        Page::System,
    ];

    /// The word that opens this page from the command line.
    pub fn from_word(word: &str) -> Option<Page> {
        Some(match word {
            "home" => Page::Home,
            "appearance" => Page::Appearance,
            "desktop" => Page::Desktop,
            "taskbar" => Page::Taskbar,
            "taskbar-items" => Page::TaskbarItems,
            "calendar" => Page::Calendar,
            "start" => Page::Start,
            "search" => Page::Search,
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
            Page::Desktop => "Desktop",
            Page::Taskbar => "Taskbar",
            Page::TaskbarItems => "Taskbar items",
            Page::Calendar => "Calendar",
            Page::Start => "Start",
            Page::Search => "Search",
            Page::Files => "File display",
            Page::FileActions => "File actions",
            Page::System => "About",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Page::Home => glyph::HOME,
            Page::Appearance => glyph::COLOUR,
            Page::Desktop => glyph::SCREEN,
            Page::Taskbar | Page::TaskbarItems => glyph::TASKBAR,
            Page::Calendar => glyph::CALENDAR,
            Page::Start => glyph::START,
            Page::Search => glyph::SEARCH,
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
    /// Ask for a folder to search in.
    AddFolder,
    /// Stop limiting the search to this folder.
    RemoveFolder(String),
    /// Show how to link a calendar.
    StartLinking(Service),
    StopLinking,
    /// Link the calendar whose address was pasted.
    Link,
    /// The field for the address.
    Address,
    /// Forget the calendar at this place in the list.
    Unlink(usize),
    /// Ask whether Crate should really go, or stop asking.
    AskToRemove(bool),
    /// Uninstall Crate.
    Remove,
}

pub fn build(
    page: Page,
    s: &Settings,
    around: &Around,
    theme: &Theme,
    dpi: u32,
) -> Vec<Element<Action>> {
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
        Page::Desktop => desktop(&mut b, s),
        Page::Taskbar => taskbar(&mut b, s, &around.monitors),
        Page::TaskbarItems => taskbar_items(&mut b, s),
        Page::Calendar => calendar(&mut b, s, around, theme),
        Page::Start => start(&mut b, s, &around.monitors, theme),
        Page::Search => search(&mut b, s, &around.folders),
        Page::Files => file_display(&mut b, s),
        Page::FileActions => file_actions(&mut b, s),
        Page::System => system(&mut b, around.removing),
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
                on: p == page || (p, page) == (Page::Taskbar, Page::TaskbarItems),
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

    /// One card with a line for each switch, for pages that have many. Each has
    /// a title, a detail, whether it is on, and the settings after a click.
    fn switches(&mut self, lines: &[(&str, &str, bool, Settings)]) {
        const LINE: i32 = 54;
        let height = LINE * lines.len() as i32 + 8;
        let (left, top) = (SIDE + EDGE, self.y + 4);
        self.place((left, self.y, card_width(), height), Widget::Box, None);
        for (i, (title, detail, on, changed)) in lines.iter().enumerate() {
            let y = top + LINE * i as i32;
            self.words((left + INSIDE, y + 6, 440, 22), title, Font::Strong, false);
            self.words((left + INSIDE, y + 27, 460, 18), detail, Font::Small, true);
            let at = (left + card_width() - INSIDE - 44, y + 15, 44, 24);
            self.place(at, Widget::Switch(*on), Some(Action::Use(*changed)));
        }
        self.y += height + GAP;
    }

    fn file_switches(&mut self, s: &Settings, lines: &[(&str, &str, Field)]) {
        let lines: Vec<_> = lines
            .iter()
            .map(|&(title, detail, field)| {
                let mut changed = *s;
                let on = field(&mut changed.files);
                *on = !*on;
                let before = !*on;
                (title, detail, before, changed)
            })
            .collect();
        self.switches(&lines);
    }

    /// A card for picking a monitor. `first` are the choices without a number.
    fn monitors(
        &mut self,
        (title, detail): (&str, &str),
        first: &[(&str, Screen)],
        numbers: &[u16],
        now: Screen,
        change: impl Fn(Screen) -> Settings,
    ) {
        // With one monitor there is nothing to choose.
        if numbers.len() < 2 {
            return;
        }
        let mut numbers = numbers.to_vec();
        numbers.sort_unstable();
        // More would not leave room for the words.
        numbers.truncate(4);
        let names: Vec<(String, Screen)> = first
            .iter()
            .map(|(text, screen)| (text.to_string(), *screen))
            .chain(
                numbers
                    .iter()
                    .map(|n| (format!("Monitor {n}"), Screen::Number(*n))),
            )
            .collect();
        let options: Vec<_> = names
            .iter()
            .map(|(text, screen)| (text.as_str(), now == *screen, change(*screen)))
            .collect();
        self.choices(title, detail, &options);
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

fn desktop(b: &mut Builder, s: &Settings) {
    let icon = |text, size| {
        let settings = Settings {
            desktop_icon: size,
            ..*s
        };
        (text, s.desktop_icon == size, settings)
    };
    b.choices(
        "Icon size",
        "Or hold Ctrl and turn the mouse wheel over the desktop",
        &[
            icon("Small", 32),
            icon("Medium", 48),
            icon("Large", 96),
            icon("Extra large", 128),
        ],
    );
    b.switches(&[
        (
            "Show icons",
            "Turn this off to see only the wallpaper. Your files stay",
            s.desktop_icons,
            Settings {
                desktop_icons: !s.desktop_icons,
                ..*s
            },
        ),
        (
            "Show names",
            "The name of each file below its icon",
            s.desktop_names,
            Settings {
                desktop_names: !s.desktop_names,
                ..*s
            },
        ),
        (
            "Show Recycle Bin",
            "It also stays in Crate's file manager",
            s.desktop_bin,
            Settings {
                desktop_bin: !s.desktop_bin,
                ..*s
            },
        ),
    ]);
    b.link(
        glyph::BRUSH,
        "Wallpaper",
        "Choose a picture or a colour in Windows settings",
        Action::Open("ms-settings:personalization-background"),
    );
}

fn taskbar(b: &mut Builder, s: &Settings, monitors: &[u16]) {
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
    let (first, last) = ends(s);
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
    b.monitors(
        (
            "Main taskbar",
            "Which monitor has the tray, sound, network and notifications",
        ),
        &[("As in Windows", Screen::Main)],
        monitors,
        s.bar_main,
        |bar_main| Settings { bar_main, ..*s },
    );
    b.link(
        glyph::SORT,
        "Taskbar items",
        "Move or hide the clock, sound, network and others, and add dividers",
        Action::Go(Page::TaskbarItems),
    );
}

fn taskbar_items(b: &mut Builder, s: &Settings) {
    let right = SIDE + EDGE + card_width();
    let button = |text: &str| Widget::Button {
        text: text.into(),
        strong: false,
    };
    let back = Some(Action::Go(Page::Taskbar));
    b.place((right - 84, 28, 84, 32), button("Back"), back);

    let place = |text, bar_status_place| {
        let settings = Settings {
            bar_status_place,
            ..*s
        };
        (text, s.bar_status_place == bar_status_place, settings)
    };
    let (first, last) = ends(s);
    b.choices(
        "Position",
        "They stay together, and join your apps if both have the same position",
        &[
            place(first, Place::Start),
            place("Centre", Place::Centre),
            place(last, Place::End),
        ],
    );

    const LINE: i32 = 34;
    let entries = s.bar_status.list();
    let count = entries.len();
    let change = |bar_status: Status| Some(Action::Use(Settings { bar_status, ..*s }));
    let title_at = b.y;
    let top = b.card(
        60 + LINE * count as i32 + 8,
        "Order",
        "You can also drag them on the taskbar",
    );
    if s.bar_status.can_divide() {
        let at = (right - INSIDE - 112, title_at + 14, 112, 32);
        // In front of the last one, where it can be seen to divide something.
        let divided = s.bar_status.divided(count.saturating_sub(1));
        b.place(at, button("Add divider"), change(divided));
    }
    let left = SIDE + EDGE + INSIDE;
    for (i, entry) in entries.iter().enumerate() {
        let y = top + LINE * i as i32;
        let (symbol, name) = match entry.part {
            Part::Icons => (glyph::UP, "Hidden icons arrow"),
            Part::Battery => (glyph::BATTERY, "Device batteries"),
            Part::Bluetooth => (glyph::BLUETOOTH, "Bluetooth"),
            Part::Network => (glyph::WIFI, "Wi-Fi and Ethernet"),
            Part::Volume => (glyph::VOLUME, "Volume"),
            Part::Clock => (glyph::CLOCK, "Time and date"),
            Part::Divider => (glyph::MORE, "Divider"),
        };
        b.place((left, y, 32, 32), Widget::Symbol(symbol), None);
        b.words((left + 42, y, 240, 32), name, Font::Normal, !entry.shown);
        let end = right - INSIDE;
        if entry.part == Part::Battery {
            let percent = Widget::Choice {
                text: "Percentage".into(),
                on: s.battery_percent,
            };
            let battery_percent = !s.battery_percent;
            let to = Settings {
                battery_percent,
                ..*s
            };
            b.place((end - 262, y + 2, 110, 28), percent, Some(Action::Use(to)));
        }
        if i > 0 {
            let at = (end - 136, y, 32, 32);
            let up = change(s.bar_status.moved(i, i - 1));
            b.place(at, Widget::Symbol(glyph::UP), up);
        }
        if i + 1 < count {
            let at = (end - 100, y, 32, 32);
            let down = change(s.bar_status.moved(i, i + 1));
            b.place(at, Widget::Symbol(glyph::DOWN), down);
        }
        if entry.part == Part::Divider {
            let at = (end - 38, y, 32, 32);
            let remove = change(s.bar_status.joined(i));
            b.place(at, Widget::Symbol(glyph::CLOSE), remove);
        } else {
            let at = (end - 44, y + 4, 44, 24);
            let toggle = change(s.bar_status.toggled(i));
            b.place(at, Widget::Switch(entry.shown), toggle);
        }
    }
    let note = "To divide your apps, right-click one on the taskbar";
    b.text(b.y - 2, 18, note, Font::Small, true);
}

/// What the two ends of the taskbar are called.
fn ends(s: &Settings) -> (&'static str, &'static str) {
    match s.bar_edge.is_side() {
        true => ("Top", "Bottom"),
        false => ("Left", "Right"),
    }
}

fn calendar(b: &mut Builder, s: &Settings, around: &Around, theme: &Theme) {
    b.switch(
        "Show the calendar",
        "A clock, the month and your events, below the notifications",
        s.calendar,
        Settings {
            calendar: !s.calendar,
            ..*s
        },
    );
    if !s.calendar {
        return;
    }
    b.y += 6;
    if let Some(linking) = &around.linking {
        return link_calendar(b, linking);
    }
    b.text(b.y, 24, "Linked calendars", Font::Strong, false);
    let detail = "Crate can only read them, and updates them every 15 minutes";
    b.text(b.y + 23, 18, detail, Font::Small, true);
    b.y += 48;
    let left = SIDE + EDGE;
    for (i, name) in around.calendars.iter().take(MOST_CALENDARS).enumerate() {
        let y = b.y;
        b.place((left, y, card_width(), 38), Widget::Box, None);
        let mark = Widget::Fill(calendar_colour(i, theme.dark));
        b.place((left + 18, y + 8, 4, 22), mark, None);
        let room = card_width() - 44 - 50;
        b.words((left + 44, y, room, 38), name, Font::Normal, false);
        let at = (left + card_width() - 36, y + 3, 32, 32);
        b.place(at, Widget::Symbol(glyph::CLOSE), Some(Action::Unlink(i)));
        b.y += 38 + 6;
    }
    if around.calendars.len() >= MOST_CALENDARS {
        return;
    }
    for (title, service) in [
        ("Link Google Calendar", Service::Google),
        ("Link Outlook calendar", Service::Outlook),
    ] {
        let at = (left, b.y, card_width(), 38);
        let row = Widget::Row {
            glyph: glyph::ADD,
            title: title.into(),
            detail: String::new(),
            mark: "",
            on: false,
        };
        b.place(at, Widget::Box, None);
        b.place(at, row, Some(Action::StartLinking(service)));
        b.y += 38 + 6;
    }
}

fn link_calendar(b: &mut Builder, linking: &Linking) {
    type Pages = &'static [(&'static str, &'static str)];
    let (title, steps, pages): (_, _, Pages) = match linking.service {
        Service::Google => (
            "Link Google Calendar",
            [
                "1.  Open the settings of Google Calendar and choose your calendar on the left",
                "2.  Go to \u{201c}Integrate calendar\u{201d}",
                "3.  Copy the \u{201c}Secret address in iCal format\u{201d} and paste it here",
            ],
            &[(
                "Open Google Calendar settings",
                "https://calendar.google.com/calendar/r/settings",
            )],
        ),
        Service::Outlook => (
            "Link Outlook calendar",
            [
                "1.  Open Outlook, and in its calendar settings go to \u{201c}Shared calendars\u{201d}",
                "2.  Under \u{201c}Publish a calendar\u{201d}, choose your calendar and all details",
                "3.  Publish it, copy the ICS link and paste it here",
            ],
            &[
                ("Personal account", "https://outlook.live.com/calendar/"),
                ("Work or school", "https://outlook.office.com/calendar/"),
            ],
        ),
    };
    let button = |text: &str, strong| Widget::Button {
        text: text.into(),
        strong,
    };
    let private = "Anyone who has the link can read your calendar, so Crate encrypts it";
    let y = b.card(312, title, private);
    let (left, room) = (SIDE + EDGE + INSIDE, card_width() - 2 * INSIDE);
    for (i, step) in steps.into_iter().enumerate() {
        let at = (left, y + 24 * i as i32, room, 22);
        b.words(at, step, Font::Normal, false);
    }
    let y = y + 82;
    let each = (room - 8 * (pages.len() as i32 - 1)) / pages.len() as i32;
    for (i, (name, page)) in pages.iter().enumerate() {
        let at = (left + (each + 8) * i as i32, y, each, 34);
        b.place(at, button(name, false), Some(Action::Open(page)));
    }
    let field = Widget::Edit {
        field: linking.address.clone(),
        hint: "Paste the link here with Ctrl+V",
        active: !linking.busy,
    };
    b.place((left, y + 46, room, 38), field, Some(Action::Address));
    let status = match linking.busy {
        true => "Linking\u{2026}",
        false => linking.problem.unwrap_or_default(),
    };
    b.words((left, y + 88, room, 22), status, Font::Normal, true);
    let half = (room - 8) / 2;
    let cancel = Some(Action::StopLinking);
    b.place((left, y + 116, half, 34), button("Cancel", false), cancel);
    let link = (!linking.busy).then_some(Action::Link);
    let at = (left + half + 8, y + 116, half, 34);
    b.place(at, button("Link calendar", true), link);
}

fn start(b: &mut Builder, s: &Settings, monitors: &[u16], theme: &Theme) {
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
    b.monitors(
        (
            "Monitor",
            "Where the Windows key opens Start. A Start button uses its own monitor",
        ),
        &[
            ("With the mouse", Screen::Mouse),
            ("Main taskbar", Screen::Main),
        ],
        monitors,
        s.start_screen,
        |start_screen| Settings { start_screen, ..*s },
    );
}

fn search(b: &mut Builder, s: &Settings, folders: &[String]) {
    b.switches(&[
        (
            "Find files",
            "Show files in search results",
            s.search_files,
            Settings {
                search_files: !s.search_files,
                ..*s
            },
        ),
        (
            "Find folders",
            "Show folders in search results",
            s.search_folders,
            Settings {
                search_folders: !s.search_folders,
                ..*s
            },
        ),
        (
            "Find open windows",
            "Switch to a window by typing part of its title",
            s.search_windows,
            Settings {
                search_windows: !s.search_windows,
                ..*s
            },
        ),
        (
            "Work out sums and units",
            "Type 12 * 1.2 or 5 km in miles, and press Enter to copy the answer",
            s.search_sums,
            Settings {
                search_sums: !s.search_sums,
                ..*s
            },
        ),
    ]);
    b.text(b.y, 24, "Folders to search", Font::Strong, false);
    let detail = if folders.is_empty() {
        "Everywhere. Add folders to only search in those"
    } else {
        "Only these folders and what is in them. Click one to remove it"
    };
    b.text(b.y + 23, 18, detail, Font::Small, true);
    b.y += 48;
    let mut row = |glyph, title: &str, mark, action| {
        let at = (SIDE + EDGE, b.y, card_width(), 38);
        let row = Widget::Row {
            glyph,
            title: title.into(),
            detail: String::new(),
            mark,
            on: false,
        };
        b.place(at, Widget::Box, None);
        b.place(at, row, Some(action));
        b.y += 38 + 6;
    };
    for folder in folders.iter().take(MOST_FOLDERS) {
        let remove = Action::RemoveFolder(folder.clone());
        row(glyph::FOLDER, folder, glyph::CLOSE, remove);
    }
    if folders.len() < MOST_FOLDERS {
        row(glyph::ADD, "Add a folder", "", Action::AddFolder);
    }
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
    b.file_switches(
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
    b.file_switches(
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

fn system(b: &mut Builder, removing: bool) {
    let defaults = Action::Use(Settings::default());
    b.link(
        glyph::UNDO,
        "Reset Crate settings",
        "Go back to how everything looked at first. Pins and folders stay",
        defaults,
    );
    if removing {
        remove(b);
    } else {
        b.link(
            glyph::DELETE,
            "Uninstall Crate",
            "Remove Crate and go back to the taskbar, Start and desktop of Windows",
            Action::AskToRemove(true),
        );
    }
    let version = format!("Crate {}", env!("CARGO_PKG_VERSION"));
    b.text(HEIGHT - 64, 20, &version, Font::Small, true);
    let license = "Copyright © 2026 Jack Shuter. Released under the MIT License.";
    b.text(HEIGHT - 44, 20, license, Font::Small, true);
}

/// The question before Crate removes itself.
fn remove(b: &mut Builder) {
    const LINES: [&str; 4] = [
        "Crate closes and Explorer takes over at once. Save your work first.",
        "The taskbar, Start, desktop and File Explorer of Windows come back as you left them.",
        "Crate's programs, settings, pins, tags and rules are deleted for good.",
        "Your own files stay where they are.",
    ];
    let left = SIDE + EDGE + INSIDE;
    let (top, line) = (b.y, 22);
    let height = 44 + line * LINES.len() as i32 + 62;
    b.place((SIDE + EDGE, top, card_width(), height), Widget::Box, None);
    let title = "Uninstall Crate?";
    b.words((left, top + 12, 420, 22), title, Font::Strong, false);
    let width = card_width() - 2 * INSIDE;
    for (i, text) in LINES.iter().enumerate() {
        let y = top + 40 + line * i as i32;
        b.words((left, y, width, 18), text, Font::Small, true);
    }
    let y = top + height - 34 - INSIDE;
    for (i, (text, strong, action)) in [
        ("Keep Crate", true, Action::AskToRemove(false)),
        ("Uninstall", false, Action::Remove),
    ]
    .into_iter()
    .enumerate()
    {
        let text = text.into();
        let at = (left + 148 * i as i32, y, 140, 34);
        b.place(at, Widget::Button { text, strong }, Some(action));
    }
    b.y += height + GAP;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As much as the pages ever have to show.
    fn full() -> Around {
        Around {
            monitors: vec![2, 1, 3, 4, 5],
            folders: vec![r"C:\A folder".into(); MOST_FOLDERS],
            calendars: vec!["Home".into(); MOST_CALENDARS],
            linking: None,
            removing: true,
        }
    }

    #[test]
    fn everything_fits_and_no_two_controls_overlap() {
        for &bar_edge in Edge::ALL {
            for dpi in [96, 120, 144, 192] {
                for page in Page::ALL.into_iter().chain([Page::TaskbarItems]) {
                    let s = Settings {
                        bar_edge,
                        // As many lines as there can be.
                        bar_status: Status::default().divided(1).divided(3).divided(5),
                        look: Look::Dark,
                        ..Settings::default()
                    };
                    let all = build(page, &s, &full(), &Theme::of(&s), dpi);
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
        let opened: Vec<_> = build(Page::Home, &s, &full(), &Theme::of(&s), 96)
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
            for e in build(page, &s, &full(), &Theme::of(&s), 96) {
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
        let all = build(Page::Start, &s, &full(), &Theme::of(&s), 96);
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

    #[test]
    fn taskbar_items_can_be_moved_hidden_and_divided() {
        let changes = |bar_status: Status| -> Vec<Status> {
            let s = Settings {
                bar_status,
                ..Settings::default()
            };
            let all = build(Page::TaskbarItems, &s, &full(), &Theme::of(&s), 96);
            assert!(all.iter().all(|e| e.area.bottom <= HEIGHT));
            let uses = all.into_iter().filter_map(|e| match e.action {
                Some(Action::Use(to)) if to.bar_status != bar_status => Some(to.bar_status),
                _ => None,
            });
            uses.collect()
        };
        let plain = Status::default();
        // One to divide, a switch for each, and arrows but for the two ends.
        assert_eq!(changes(plain).len(), 1 + 6 + 10);
        assert!(changes(plain).contains(&plain.toggled(4)));
        assert!(changes(plain).contains(&plain.moved(5, 4)));
        let divided = plain.divided(1);
        assert!(changes(divided).contains(&plain));
        // Moving a divider past another one changes nothing.
        let full = plain.divided(0).divided(2).divided(5);
        assert!(!full.can_divide());
        assert_eq!(changes(full).len(), 9 + 16);
    }

    #[test]
    fn monitors_are_only_offered_when_there_are_several() {
        let s = Settings::default();
        let choices = |page, monitors: &[u16]| -> Vec<(String, Settings)> {
            let around = Around {
                monitors: monitors.to_vec(),
                ..Around::default()
            };
            build(page, &s, &around, &Theme::of(&s), 96)
                .into_iter()
                .filter_map(|e| match (e.widget, e.action) {
                    (Widget::Choice { text, .. }, Some(Action::Use(to))) => Some((text, to)),
                    _ => None,
                })
                .filter(|(text, _)| text.starts_with("Monitor"))
                .collect()
        };
        for page in [Page::Taskbar, Page::Start] {
            assert!(choices(page, &[1]).is_empty());
            let names: Vec<_> = choices(page, &[2, 1]).into_iter().map(|c| c.0).collect();
            assert_eq!(names, ["Monitor 1", "Monitor 2"]);
        }
        let second = Screen::Number(2);
        assert_eq!(choices(Page::Taskbar, &[2, 1])[1].1.bar_main, second);
        assert_eq!(choices(Page::Start, &[2, 1])[1].1.start_screen, second);
    }

    #[test]
    fn crate_is_only_removed_after_a_question() {
        let s = Settings::default();
        let actions = |removing| -> Vec<Action> {
            let around = Around {
                removing,
                ..Around::default()
            };
            build(Page::System, &s, &around, &Theme::of(&s), 96)
                .into_iter()
                .filter_map(|e| e.action)
                .collect()
        };
        assert!(actions(false).contains(&Action::AskToRemove(true)));
        assert!(!actions(false).contains(&Action::Remove));
        assert!(actions(true).contains(&Action::Remove));
        assert!(actions(true).contains(&Action::AskToRemove(false)));
    }

    #[test]
    fn calendars_are_linked_here_unless_switched_off() {
        let on = Settings::default();
        let off = Settings {
            calendar: false,
            ..on
        };
        let actions = |s: &Settings, around: &Around| -> Vec<Action> {
            build(Page::Calendar, s, around, &Theme::of(s), 96)
                .into_iter()
                .filter(|e| e.area.left >= SIDE)
                .filter_map(|e| e.action)
                .collect()
        };
        let one = Around {
            calendars: vec!["Home".into()],
            ..Around::default()
        };
        let google = Action::StartLinking(Service::Google);
        assert!(actions(&on, &one).contains(&google));
        assert!(actions(&on, &one).contains(&Action::Unlink(0)));
        assert!(!actions(&on, &full()).contains(&google));
        assert_eq!(actions(&off, &one), [Action::Use(on)]);

        for service in [Service::Google, Service::Outlook] {
            let mut linking = Linking {
                service,
                address: TextField::default(),
                busy: false,
                problem: Some("A problem"),
            };
            for busy in [false, true] {
                linking.busy = busy;
                let around = Around {
                    linking: Some(linking.clone()),
                    ..full()
                };
                assert_eq!(actions(&on, &around).contains(&Action::Link), !busy);
                assert!(actions(&on, &around).contains(&Action::StopLinking));
                for e in build(Page::Calendar, &on, &around, &Theme::of(&on), 96) {
                    assert!(e.area.bottom <= HEIGHT);
                }
            }
        }
    }

    #[test]
    fn folders_can_be_added_until_the_page_is_full() {
        let s = Settings::default();
        let actions = |around: &Around| -> Vec<Action> {
            build(Page::Search, &s, around, &Theme::of(&s), 96)
                .into_iter()
                .filter_map(|e| e.action)
                .filter(|a| matches!(a, Action::AddFolder | Action::RemoveFolder(_)))
                .collect()
        };
        assert_eq!(actions(&Around::default()), [Action::AddFolder]);
        let all = actions(&full());
        assert_eq!(all.len(), MOST_FOLDERS);
        assert!(!all.contains(&Action::AddFolder));
    }
}
