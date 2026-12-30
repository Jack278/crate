//! The clock and the calendar below the notifications.

use crate_common::calendar::{ymd, Month, DAY, SHOWN};
use crate_common::ical::Occurrence;
use crate_ui::{Stack, Widget, PAD};
use crate_win::draw::{glyph, Font};
use crate_win::text::{date_of, first_weekday, local_clock, time_of, to_local};
use crate_win::theme::{calendar_colour, Theme};

use crate::calendars::Feed;

pub const WIDTH: i32 = 360;
const INSIDE: i32 = WIDTH - 2 * PAD;
/// So many events are listed before "Show all".
const FEW: usize = 3;
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Day(i64),
    /// Months forwards or backwards.
    Step(i64),
    Today,
    AllEvents,
    /// Open the page about the calendar in Crate Settings.
    Settings,
}

pub struct Planner {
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
            month: Month::of(day),
            day,
            all: false,
            events: Vec::new(),
        }
    }
}

impl Planner {
    pub fn select(&mut self, day: i64, feeds: &[Feed]) {
        let month = Month::of(day);
        if !month.is_shown() {
            return;
        }
        self.day = day;
        self.month = month;
        self.all = false;
        self.load(feeds);
    }

    pub fn move_days(&mut self, by: i64, feeds: &[Feed]) {
        self.select(self.day + by, feeds);
    }

    pub fn step(&mut self, by: i64, feeds: &[Feed]) {
        self.select(self.month.step(by).same_date(self.day), feeds);
    }

    pub fn today(&mut self, feeds: &[Feed]) {
        self.select(local_clock().day, feeds);
    }

    pub fn show_all(&mut self) {
        self.all = true;
    }

    /// Collect the events of the weeks on show.
    pub fn load(&mut self, feeds: &[Feed]) {
        let first = self.month.first_shown(first_weekday());
        self.events.clear();
        for (i, feed) in feeds.iter().enumerate() {
            if let Some(calendar) = &feed.calendar {
                let found = calendar.occurrences(first, first + SHOWN, to_local);
                self.events.extend(found.into_iter().map(|o| (i, o)));
            }
        }
        self.events
            .sort_by_key(|(_, o)| (!o.all_day, o.start, o.end));
    }

    pub fn build(&self, feeds: &[Feed], theme: &Theme, dpi: u32) -> Stack<Action> {
        let mut s = Stack::new(dpi, WIDTH);
        let line = s.rect(PAD, 0, INSIDE, 1);
        s.place(line, Widget::Fill(theme.field), None);
        clock(&mut s);
        self.month(&mut s, feeds, theme);
        s
    }

    fn month(&self, s: &mut Stack<Action>, feeds: &[Feed], theme: &Theme) {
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
            (glyph::SETTINGS, Action::Settings),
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
                dots: calendars
                    .iter()
                    .map(|c| calendar_colour(*c, theme.dark))
                    .collect(),
            };
            s.place(area, widget, Some(Action::Day(day)));
        }
        s.skip(32 * (SHOWN as i32 / 7) + 6);
        self.agenda(s, feeds, theme, today);
    }

    fn on(&self, day: i64) -> impl Iterator<Item = &(usize, Occurrence)> {
        self.events.iter().filter(move |(_, o)| o.is_on(day))
    }

    fn agenda(&self, s: &mut Stack<Action>, feeds: &[Feed], theme: &Theme, today: i64) {
        if feeds.is_empty() {
            let text = "Link your Google or Outlook calendar";
            return s.button(text, false, Action::Settings);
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
            s.place(
                bar,
                Widget::Fill(calendar_colour(*calendar, theme.dark)),
                None,
            );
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
            feeds.iter().any(|c| c.failed),
            feeds.iter().any(|c| c.calendar.is_none()),
        );
        if failed {
            s.note(24, "A calendar could not be updated");
        } else if loading {
            s.note(24, "Loading your calendars");
        } else if events.is_empty() {
            s.note(24, "Nothing planned");
        }
    }
}

fn text(text: &str, font: Font, muted: bool) -> Widget {
    Widget::Text {
        text: text.into(),
        font,
        muted,
    }
}

fn clock(s: &mut Stack<Action>) {
    let now = local_clock();
    s.add(36, text(&now.time, Font::Title, false), None);
    s.add(20, text(&now.date, Font::Small, true), None);
    s.skip(8);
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
