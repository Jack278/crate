//! The clock and the calendar below the notifications.

use crate_common::calendar::{ymd, Month, DAY, SHOWN};
use crate_common::edit::TextField;
use crate_common::ical::Occurrence;
use crate_common::settings::Accent;
use crate_ui::{Stack, Widget, PAD};
use crate_win::draw::{glyph, Colour, Font};
use crate_win::text::{date_of, first_weekday, local_clock, time_of, to_local};
use crate_win::theme::{accent, Theme};

use crate::calendars::State;

pub const WIDTH: i32 = 360;
const INSIDE: i32 = WIDTH - 2 * PAD;
/// So many events are listed before "Show all".
const FEW: usize = 3;
const COLOURS: [Accent; 7] = [
    Accent::Blue,
    Accent::Green,
    Accent::Purple,
    Accent::Pink,
    Accent::Teal,
    Accent::Red,
    Accent::Orange,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Google,
    Outlook,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Month,
    /// The list of linked calendars.
    Linked,
    /// How to link one more.
    Link(Service),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Show(View),
    Day(i64),
    /// Months forwards or backwards.
    Step(i64),
    Today,
    AllEvents,
    /// Link the calendar whose address was pasted.
    Link,
    Unlink(u64),
    Refresh,
    Open(&'static str),
}

pub struct Planner {
    pub view: View,
    pub address: TextField,
    /// A calendar is being linked right now.
    pub busy: bool,
    problem: Option<&'static str>,
    month: Month,
    day: i64,
    all: bool,
    /// Everything in the weeks on show, with the number of its calendar.
    events: Vec<(usize, Occurrence)>,
}

impl Default for Planner {
    fn default() -> Self {
        let day = local_clock().day;
        Self {
            view: View::Month,
            address: TextField::default(),
            busy: false,
            problem: None,
            month: Month::of(day),
            day,
            all: false,
            events: Vec::new(),
        }
    }
}

impl Planner {
    /// The panel was opened or closed. Linking goes on where it was, because
    /// fetching the address from the browser closes the panel.
    pub fn reset(&mut self) {
        let view = match self.view {
            View::Link(service) => View::Link(service),
            _ => View::Month,
        };
        *self = Self {
            view,
            busy: self.busy,
            ..Self::default()
        };
    }

    pub fn show(&mut self, view: View) {
        self.view = view;
        self.problem = None;
        self.address = TextField::default();
    }

    pub fn typing(&self) -> bool {
        matches!(self.view, View::Link(_)) && !self.busy
    }

    pub fn answer(&mut self, answer: Result<(), &'static str>) {
        self.busy = false;
        match answer {
            Ok(()) => self.show(View::Month),
            Err(problem) => self.problem = Some(problem),
        }
    }

    pub fn select(&mut self, day: i64, state: &State) {
        let month = Month::of(day);
        if !month.is_shown() {
            return;
        }
        self.day = day;
        self.month = month;
        self.all = false;
        self.load(state);
    }

    pub fn move_days(&mut self, by: i64, state: &State) {
        self.select(self.day + by, state);
    }

    pub fn step(&mut self, by: i64, state: &State) {
        self.select(self.month.step(by).same_date(self.day), state);
    }

    pub fn today(&mut self, state: &State) {
        self.select(local_clock().day, state);
    }

    pub fn show_all(&mut self) {
        self.all = true;
    }

    /// Collect the events of the weeks on show.
    pub fn load(&mut self, state: &State) {
        let first = self.month.first_shown(first_weekday());
        self.events.clear();
        for (i, linked) in state.calendars.iter().enumerate() {
            if let Some(calendar) = &linked.calendar {
                let found = calendar.occurrences(first, first + SHOWN, to_local);
                self.events.extend(found.into_iter().map(|o| (i, o)));
            }
        }
        self.events
            .sort_by_key(|(_, o)| (!o.all_day, o.start, o.end));
    }

    pub fn build(&self, state: &State, theme: &Theme, dpi: u32) -> Stack<Action> {
        let mut s = Stack::new(dpi, WIDTH);
        let line = s.rect(PAD, 0, INSIDE, 1);
        s.place(line, Widget::Fill(theme.field), None);
        clock(&mut s);
        match self.view {
            View::Month => self.month(&mut s, state, theme),
            View::Linked => linked(&mut s, state, theme),
            View::Link(service) => self.link(&mut s, service),
        }
        s
    }

    fn month(&self, s: &mut Stack<Action>, state: &State, theme: &Theme) {
        let y = s.y();
        let name = s.rect(PAD, y, INSIDE - 3 * 34, 32);
        let title = text(
            &date_of(self.month.first(), "MMMM yyyy"),
            Font::Strong,
            false,
        );
        s.place(name, title, Some(Action::Today));
        let buttons = [
            (glyph::UP, Action::Step(-1)),
            (glyph::DOWN, Action::Step(1)),
            (glyph::SETTINGS, Action::Show(View::Linked)),
        ];
        for (i, (symbol, action)) in buttons.into_iter().enumerate() {
            let area = s.rect(WIDTH - PAD - 34 * (3 - i as i32), y, 32, 32);
            s.place(area, Widget::Symbol(symbol), Some(action));
        }
        s.skip(36);

        let today = local_clock().day;
        let first = self.month.first_shown(first_weekday());
        let cell = INSIDE / 7;
        let y = s.y();
        for i in 0..7 {
            let area = s.rect(PAD + cell * i, y, cell, 20);
            s.place(
                area,
                Widget::Label(date_of(first + i64::from(i), "ddd")),
                None,
            );
        }
        s.skip(22);
        let y = s.y();
        for i in 0..SHOWN as i32 {
            let day = first + i64::from(i);
            let area = s.rect(PAD + cell * (i % 7) + 6, y + 32 * (i / 7), cell - 12, 30);
            let mut calendars: Vec<usize> = self.on(day).map(|(c, _)| *c).collect();
            calendars.sort_unstable();
            calendars.dedup();
            calendars.truncate(3);
            let widget = Widget::Day {
                text: ymd(day).2.to_string(),
                today: day == today,
                on: day == self.day,
                faded: Month::of(day) != self.month,
                dots: calendars.iter().map(|c| colour(*c, theme)).collect(),
            };
            s.place(area, widget, Some(Action::Day(day)));
        }
        s.skip(32 * (SHOWN as i32 / 7) + 6);
        self.agenda(s, state, theme, today);
    }

    fn on(&self, day: i64) -> impl Iterator<Item = &(usize, Occurrence)> {
        self.events.iter().filter(move |(_, o)| o.is_on(day))
    }

    fn agenda(&self, s: &mut Stack<Action>, state: &State, theme: &Theme, today: i64) {
        if state.calendars.is_empty() {
            let link = Action::Show(View::Linked);
            return s.button("Link your Google or Outlook calendar", false, link);
        }
        match self.day - today {
            0 => s.heading("Today"),
            1 => s.heading("Tomorrow"),
            _ => s.heading(&date_of(self.day, "dddd, d MMMM")),
        }
        let events: Vec<_> = self.on(self.day).collect();
        let shown = if self.all { events.len() } else { FEW };
        for (calendar, event) in events.iter().take(shown) {
            let y = s.y();
            s.add(42, Widget::Box, None);
            let bar = s.rect(PAD + 6, y + 7, 4, 28);
            s.place(bar, Widget::Fill(colour(*calendar, theme)), None);
            let title = s.rect(PAD + 18, y + 3, INSIDE - 26, 20);
            let name = match event.title.is_empty() {
                true => "Busy",
                false => &event.title,
            };
            s.place(title, text(name, Font::Normal, false), None);
            let detail = s.rect(PAD + 18, y + 21, INSIDE - 26, 17);
            let mut when = when(event, self.day);
            if !event.place.is_empty() {
                when = format!("{when} · {}", event.place);
            }
            s.place(detail, text(&when, Font::Small, true), None);
            s.skip(4);
        }
        if events.len() > shown {
            let all = format!("Show all {}", events.len());
            s.button(&all, false, Action::AllEvents);
        }
        let (failed, loading) = (
            state.calendars.iter().any(|c| c.problem.is_some()),
            state.calendars.iter().any(|c| c.calendar.is_none()),
        );
        if failed {
            s.note(24, "A calendar could not be updated");
        } else if loading {
            s.note(24, "Loading your calendars");
        } else if events.is_empty() {
            s.note(24, "Nothing planned");
        }
    }

    fn link(&self, s: &mut Stack<Action>, service: Service) {
        let (title, steps) = match service {
            Service::Google => (
                "Link Google Calendar",
                [
                    "1. Open the settings and choose your calendar on the left",
                    "2. Go to \u{201c}Integrate calendar\u{201d}",
                    "3. Copy the \u{201c}Secret address in iCal format\u{201d}",
                ],
            ),
            Service::Outlook => (
                "Link Outlook calendar",
                [
                    "1. In the calendar settings, open \u{201c}Shared calendars\u{201d}",
                    "2. Under \u{201c}Publish a calendar\u{201d}, choose all details",
                    "3. Publish it and copy the ICS link",
                ],
            ),
        };
        back(s, title, View::Linked);
        for step in steps {
            s.add(22, text(step, Font::Small, true), None);
        }
        let open = |page| Action::Open(page);
        match service {
            Service::Google => {
                let page = "https://calendar.google.com/calendar/r/settings";
                s.button("Open Google Calendar settings", false, open(page));
            }
            Service::Outlook => {
                let y = s.y() + 4;
                let half = (INSIDE - 8) / 2;
                let pages = [
                    ("Personal account", "https://outlook.live.com/calendar/"),
                    ("Work or school", "https://outlook.office.com/calendar/"),
                ];
                for (i, (name, page)) in pages.into_iter().enumerate() {
                    let area = s.rect(PAD + (half + 8) * i as i32, y, half, 34);
                    let button = Widget::Button {
                        text: name.into(),
                        strong: false,
                    };
                    s.place(area, button, Some(open(page)));
                }
                s.skip(42);
            }
        }
        s.skip(4);
        let field = Widget::Edit {
            field: self.address.clone(),
            hint: "Paste the link here with Ctrl+V",
            active: !self.busy,
        };
        s.add(38, field, None);
        s.skip(4);
        if self.busy {
            s.note(24, "Linking\u{2026}");
        } else {
            if let Some(problem) = self.problem {
                s.note(24, problem);
            }
            s.button("Link calendar", true, Action::Link);
        }
        let private = "The link lets anyone read your calendar. Crate encrypts it.";
        s.add(20, text(private, Font::Small, true), None);
    }
}

fn text(text: &str, font: Font, muted: bool) -> Widget {
    Widget::Text {
        text: text.into(),
        font,
        muted,
    }
}

fn colour(calendar: usize, theme: &Theme) -> Colour {
    accent(COLOURS[calendar % COLOURS.len()], theme.dark)
}

fn clock(s: &mut Stack<Action>) {
    let now = local_clock();
    s.add(36, text(&now.time, Font::Title, false), None);
    s.add(20, text(&now.date, Font::Small, true), None);
    s.skip(8);
}

fn back(s: &mut Stack<Action>, title: &str, to: View) {
    let y = s.y();
    let area = s.rect(PAD, y, 32, 32);
    s.place(area, Widget::Symbol(glyph::BACK), Some(Action::Show(to)));
    let area = s.rect(PAD + 40, y, INSIDE - 80, 32);
    s.place(area, text(title, Font::Strong, false), None);
    s.skip(38);
}

fn linked(s: &mut Stack<Action>, state: &State, theme: &Theme) {
    let y = s.y();
    back(s, "Linked calendars", View::Month);
    if !state.calendars.is_empty() {
        let area = s.rect(WIDTH - PAD - 32, y, 32, 32);
        s.place(area, Widget::Symbol(glyph::REFRESH), Some(Action::Refresh));
    }
    for (i, c) in state.calendars.iter().enumerate() {
        let y = s.y();
        s.add(46, Widget::Box, None);
        let bar = s.rect(PAD + 6, y + 8, 4, 30);
        s.place(bar, Widget::Fill(colour(i, theme)), None);
        let name = s.rect(PAD + 18, y + 4, INSIDE - 60, 20);
        s.place(name, text(&c.name, Font::Normal, false), None);
        let status = match (c.problem, &c.updated) {
            (Some(problem), _) => problem.to_string(),
            (None, Some(time)) => format!("Updated at {time}"),
            (None, None) => "Loading".to_string(),
        };
        let area = s.rect(PAD + 18, y + 23, INSIDE - 60, 18);
        s.place(area, text(&status, Font::Small, true), None);
        let area = s.rect(WIDTH - PAD - 38, y + 7, 32, 32);
        let unlink = Action::Unlink(c.id);
        s.place(area, Widget::Symbol(glyph::CLOSE), Some(unlink));
        s.skip(6);
    }
    let add = |service| Action::Show(View::Link(service));
    s.button("Link Google Calendar", false, add(Service::Google));
    s.button("Link Outlook calendar", false, add(Service::Outlook));
}

/// What to say about the time of an event on one of its days.
fn when(event: &Occurrence, day: i64) -> String {
    let (from, to) = (day * DAY, (day + 1) * DAY);
    let (before, after) = (event.start < from, event.end > to);
    match (before, after) {
        _ if event.all_day => "All day".into(),
        (true, true) => "All day".into(),
        (true, false) => format!("Until {}", time_of(event.end)),
        (false, true) => format!("From {}", time_of(event.start)),
        (false, false) if event.start == event.end => time_of(event.start),
        (false, false) => format!("{} \u{2013} {}", time_of(event.start), time_of(event.end)),
    }
}
