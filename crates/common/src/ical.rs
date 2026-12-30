//! Reading calendars in the iCalendar format (RFC 5545), which Google, Outlook
//! and most others publish.
//!
//! The text comes from the internet, so nothing in it may cause a panic or an
//! endless loop. Lines that make no sense are skipped.
//!
//! Times are seconds since 1 January 1601. "Wall" times are what a clock on the
//! wall shows in the time zone of the event.

use std::collections::HashMap;

use crate::calendar::{weekday, ymd, DAY};
use crate::files::date::days;

const MOST_EVENTS: usize = 50_000;
/// Longer events are cut off, so that looking for them stays quick.
const LONGEST: i64 = 366 * DAY;

/// One event on one date, in local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub start: i64,
    /// The first moment after the event.
    pub end: i64,
    pub all_day: bool,
    pub title: String,
    pub place: String,
}

impl Occurrence {
    /// Whether any of it is on a day, counted from 1601.
    pub fn is_on(&self, day: i64) -> bool {
        let (from, to) = (day * DAY, (day + 1) * DAY);
        self.start < to && (self.end > from || self.start >= from)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Clock {
    /// The same time on the wall wherever you are.
    Floating,
    Utc,
    Zone(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Moment {
    wall: i64,
    date_only: bool,
    clock: Clock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone)]
struct Rule {
    every: Every,
    interval: i64,
    count: Option<u32>,
    until: Option<Moment>,
    /// Which one, such as 2 for the second or -1 for the last, and the weekday.
    /// Zero means all of them.
    weekdays: Vec<(i64, i64)>,
    month_days: Vec<i64>,
    months: Vec<u32>,
    positions: Vec<i64>,
    week_start: i64,
}

#[derive(Debug, Default)]
struct Draft {
    uid: String,
    title: String,
    place: String,
    start: Option<Moment>,
    end: Option<Moment>,
    duration: Option<i64>,
    rule: Option<Rule>,
    extra: Vec<Moment>,
    except: Vec<Moment>,
    /// The date in a series that this event takes the place of.
    replaces: Option<Moment>,
    cancelled: bool,
}

#[derive(Debug)]
struct Event {
    draft: Draft,
    start: Moment,
    length: i64,
}

/// A change to or from summer time.
#[derive(Debug, Default)]
struct Shift {
    start: i64,
    before: i64,
    after: i64,
    rule: Option<Rule>,
    dates: Vec<i64>,
}

#[derive(Debug, Default)]
pub struct Calendar {
    pub name: Option<String>,
    events: Vec<Event>,
    zones: HashMap<String, Vec<Shift>>,
    /// For each series, the dates that have an event of their own.
    replaced: HashMap<String, Vec<Moment>>,
}

impl Calendar {
    /// `None` if this is no calendar at all.
    pub fn parse(text: &str) -> Option<Self> {
        let lines = unfold(text);
        let first = lines.iter().find(|l| !l.trim().is_empty())?;
        let first = first.trim_start_matches('\u{feff}').trim();
        if !first.eq_ignore_ascii_case("BEGIN:VCALENDAR") {
            return None;
        }
        let mut calendar = Self::default();
        let mut inside: Vec<String> = Vec::new();
        let mut drafts: Vec<Draft> = Vec::new();
        let mut draft = Draft::default();
        let (mut zone, mut shifts, mut shift) = (String::new(), Vec::new(), Shift::default());
        for line in &lines {
            let Some(p) = Property::parse(line) else {
                continue;
            };
            match p.name.as_str() {
                "BEGIN" => {
                    let part = p.value.trim().to_ascii_uppercase();
                    match part.as_str() {
                        "VEVENT" => draft = Draft::default(),
                        "VTIMEZONE" => (zone, shifts) = (String::new(), Vec::new()),
                        "STANDARD" | "DAYLIGHT" => shift = Shift::default(),
                        _ => {}
                    }
                    inside.push(part);
                    continue;
                }
                "END" => {
                    match inside.pop().as_deref() {
                        Some("VEVENT") if drafts.len() < MOST_EVENTS => {
                            drafts.push(std::mem::take(&mut draft));
                        }
                        Some("STANDARD" | "DAYLIGHT") => shifts.push(std::mem::take(&mut shift)),
                        Some("VTIMEZONE") => {
                            calendar
                                .zones
                                .insert(std::mem::take(&mut zone), std::mem::take(&mut shifts));
                        }
                        _ => {}
                    }
                    continue;
                }
                _ => {}
            }
            match inside.last().map(String::as_str) {
                Some("VCALENDAR") if p.name == "X-WR-CALNAME" => {
                    calendar.name = Some(plain(&p.value)).filter(|n| !n.is_empty());
                }
                Some("VTIMEZONE") if p.name == "TZID" => zone = p.value.trim().to_string(),
                Some("STANDARD" | "DAYLIGHT") => shift.read(&p),
                Some("VEVENT") => draft.read(&p),
                _ => {}
            }
        }
        for draft in drafts {
            calendar.add(draft);
        }
        Some(calendar)
    }

    fn add(&mut self, draft: Draft) {
        if let Some(replaces) = &draft.replaces {
            self.replaced
                .entry(draft.uid.clone())
                .or_default()
                .push(replaces.clone());
        }
        let Some(start) = draft.start.clone().filter(|_| !draft.cancelled) else {
            return;
        };
        let length = match (&draft.end, draft.duration) {
            (Some(end), _) => self.moment(end) - self.moment(&start),
            (None, Some(length)) => length,
            (None, None) if start.date_only => DAY,
            (None, None) => 0,
        };
        let shortest = if start.date_only { DAY } else { 0 };
        self.events.push(Event {
            length: length.clamp(shortest, LONGEST),
            start,
            draft,
        });
    }

    /// How far a clock is ahead of UTC. `None` if it is not tied to UTC.
    fn offset(&self, clock: &Clock, wall: i64) -> Option<i64> {
        match clock {
            Clock::Floating => None,
            Clock::Utc => Some(0),
            Clock::Zone(name) => {
                let shifts = self.zones.get(name)?;
                let last = shifts
                    .iter()
                    .filter_map(|s| Some((s.latest(wall)?, s.after)))
                    .max_by_key(|(at, _)| *at);
                let first = || shifts.iter().min_by_key(|s| s.start).map(|s| s.before);
                last.map(|(_, after)| after).or_else(first)
            }
        }
    }

    /// In UTC if that is known. Good for comparing moments of one event.
    fn moment(&self, m: &Moment) -> i64 {
        m.wall - self.offset(&m.clock, m.wall).unwrap_or(0)
    }

    /// Everything on the days from `first` up to but not including `last`.
    /// `to_local` turns UTC into local time.
    pub fn occurrences(
        &self,
        first: i64,
        last: i64,
        to_local: impl Fn(i64) -> i64,
    ) -> Vec<Occurrence> {
        let mut found = Vec::new();
        for event in &self.events {
            let start = &event.start;
            // Two days more, because time zones differ by up to 26 hours.
            let from = first * DAY - event.length - 2 * DAY;
            let to = last * DAY + 2 * DAY;
            let mut walls = match &event.draft.rule {
                Some(rule) => {
                    let until = rule
                        .until
                        .as_ref()
                        .map(|u| self.last_moment(u, start, &to_local));
                    rule.expand(start.wall, until, from, to)
                }
                None => vec![start.wall],
            };
            walls.extend(
                event
                    .draft
                    .extra
                    .iter()
                    .map(|m| match (&m.clock, &start.clock) {
                        (Clock::Utc, Clock::Zone(_)) => {
                            m.wall + self.offset(&start.clock, m.wall).unwrap_or(0)
                        }
                        _ => m.wall,
                    }),
            );
            walls.retain(|w| (from..to).contains(w));
            walls.sort_unstable();
            walls.dedup();
            let replaced = match event.draft.replaces {
                None => self.replaced.get(&event.draft.uid),
                Some(_) => None,
            };
            let mut gone = event
                .draft
                .except
                .iter()
                .chain(replaced.into_iter().flatten());
            let gone: Vec<&Moment> = gone.by_ref().collect();
            for wall in walls {
                let offset = self.offset(&start.clock, wall);
                let utc = wall - offset.unwrap_or(0);
                let is_gone = |m: &&Moment| match m.date_only {
                    true => m.wall.div_euclid(DAY) == wall.div_euclid(DAY),
                    false => self.moment(m) == utc,
                };
                if gone.iter().any(is_gone) {
                    continue;
                }
                let (begin, end) = match offset {
                    Some(_) => (to_local(utc), to_local(utc + event.length)),
                    None => (wall, wall + event.length),
                };
                let occurrence = Occurrence {
                    start: begin,
                    // The clocks may go back during a short event.
                    end: end.max(begin),
                    all_day: start.date_only,
                    title: event.draft.title.clone(),
                    place: event.draft.place.clone(),
                };
                let on_a_day = occurrence.start < last * DAY
                    && (occurrence.end > first * DAY || occurrence.start >= first * DAY);
                if on_a_day {
                    found.push(occurrence);
                }
            }
        }
        found
    }

    /// The end of a series, on the wall of the event.
    fn last_moment(&self, until: &Moment, start: &Moment, to_local: &impl Fn(i64) -> i64) -> i64 {
        if until.date_only {
            return until.wall + DAY - 1;
        }
        match (&until.clock, &start.clock) {
            (Clock::Utc, Clock::Utc) => until.wall,
            (Clock::Utc, clock) => match self.offset(clock, until.wall) {
                Some(guess) => {
                    let offset = self.offset(clock, until.wall + guess).unwrap_or(guess);
                    until.wall + offset
                }
                None => to_local(until.wall),
            },
            _ => until.wall,
        }
    }
}

impl Shift {
    fn read(&mut self, p: &Property) {
        match p.name.as_str() {
            "DTSTART" => self.start = p.moments().first().map_or(0, |m| m.wall),
            "TZOFFSETFROM" => self.before = offset(&p.value).unwrap_or(0),
            "TZOFFSETTO" => self.after = offset(&p.value).unwrap_or(0),
            "RRULE" => self.rule = Rule::parse(&p.value),
            "RDATE" => self.dates.extend(p.moments().iter().map(|m| m.wall)),
            _ => {}
        }
    }

    /// The last time this change happened, up to `wall`.
    fn latest(&self, wall: i64) -> Option<i64> {
        if self.start > wall {
            return None;
        }
        let mut last = self.start;
        if let Some(rule) = &self.rule {
            let until = rule.until.as_ref().map(|u| match u.clock {
                Clock::Utc => u.wall + self.before,
                _ => u.wall,
            });
            let end = until.map_or(wall, |u| u.min(wall));
            let found = rule.expand(self.start, until, end - 800 * DAY, end + 1);
            last = found.last().map_or(last, |f| last.max(*f));
        }
        self.dates
            .iter()
            .copied()
            .filter(|d| *d <= wall)
            .chain([last])
            .max()
    }
}

impl Draft {
    fn read(&mut self, p: &Property) {
        match p.name.as_str() {
            "UID" => self.uid = p.value.trim().to_string(),
            "SUMMARY" => self.title = plain(&p.value),
            "LOCATION" => self.place = plain(&p.value),
            "DTSTART" => self.start = p.moments().into_iter().next(),
            "DTEND" => self.end = p.moments().into_iter().next(),
            "DURATION" => self.duration = duration(&p.value),
            "RRULE" => self.rule = Rule::parse(&p.value),
            "RDATE" => self.extra.extend(p.moments()),
            "EXDATE" => self.except.extend(p.moments()),
            "RECURRENCE-ID" => self.replaces = p.moments().into_iter().next(),
            "STATUS" => self.cancelled = p.value.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
}

impl Rule {
    /// `None` for rules that no calendar app offers, such as every hour. The
    /// event is then only on its first date.
    fn parse(text: &str) -> Option<Self> {
        let mut every = None;
        let mut rule = Rule {
            every: Every::Day,
            interval: 1,
            count: None,
            until: None,
            weekdays: Vec::new(),
            month_days: Vec::new(),
            months: Vec::new(),
            positions: Vec::new(),
            week_start: 0,
        };
        for (name, value) in text.split(';').filter_map(|p| p.split_once('=')) {
            let value = value.trim();
            let numbers = |most: i64| -> Vec<i64> {
                value
                    .split(',')
                    .filter_map(|n| n.trim().parse().ok())
                    .filter(|n: &i64| *n != 0 && (-most..=most).contains(n))
                    .collect()
            };
            match name.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    every = Some(match value.to_ascii_uppercase().as_str() {
                        "DAILY" => Every::Day,
                        "WEEKLY" => Every::Week,
                        "MONTHLY" => Every::Month,
                        "YEARLY" => Every::Year,
                        _ => return None,
                    });
                }
                "INTERVAL" => rule.interval = value.parse().unwrap_or(1).clamp(1, 10_000),
                "COUNT" => rule.count = value.parse().ok(),
                "UNTIL" => rule.until = moment(value, None),
                "BYDAY" => rule.weekdays = value.split(',').filter_map(nth_weekday).collect(),
                "BYMONTHDAY" => rule.month_days = numbers(31),
                "BYMONTH" => {
                    let months = numbers(12).into_iter().filter(|m| *m > 0);
                    rule.months = months.map(|m| m as u32).collect();
                }
                "BYSETPOS" => rule.positions = numbers(366),
                "WKST" => rule.week_start = nth_weekday(value).map_or(0, |d| d.1),
                "BYYEARDAY" | "BYWEEKNO" | "BYHOUR" | "BYMINUTE" | "BYSECOND" => return None,
                _ => {}
            }
        }
        rule.every = every?;
        Some(rule)
    }

    /// The wall times in `from..to` of a series that starts at `start`.
    fn expand(&self, start: i64, until: Option<i64>, from: i64, to: i64) -> Vec<i64> {
        let (first, time) = (start.div_euclid(DAY), start.rem_euclid(DAY));
        let mut found = Vec::new();
        let mut seen = 0;
        // Without a count, everything long before `from` can be skipped.
        let mut n = match self.count {
            Some(_) => 0,
            None => self.periods_until(first, from.div_euclid(DAY)),
        };
        // Every step goes at least a day forward, so this ends.
        loop {
            let (begin, mut dates) = self.period(first, n);
            if begin * DAY >= to || until.is_some_and(|u| begin * DAY > u) {
                return found;
            }
            dates.sort_unstable();
            dates.dedup();
            if !self.positions.is_empty() {
                let count = dates.len() as i64;
                let mut index = 0;
                dates.retain(|_| {
                    index += 1;
                    self.positions
                        .iter()
                        .any(|p| *p == index || *p == index - count - 1)
                });
            }
            for date in dates.into_iter().filter(|d| *d >= first) {
                let wall = date * DAY + time;
                seen += 1;
                let over = self.count.is_some_and(|c| seen > c) || until.is_some_and(|u| wall > u);
                if over || wall >= to {
                    return found;
                }
                if wall >= from {
                    found.push(wall);
                }
            }
            n += 1;
        }
    }

    /// How many whole steps lie before a day, less one to be safe.
    fn periods_until(&self, first: i64, day: i64) -> i64 {
        if day <= first {
            return 0;
        }
        let ((y1, m1, _), (y2, m2, _)) = (ymd(first), ymd(day));
        let steps = match self.every {
            Every::Day => day - first,
            Every::Week => (day - first) / 7,
            Every::Month => (y2 - y1) * 12 + i64::from(m2) - i64::from(m1),
            Every::Year => y2 - y1,
        };
        (steps / self.interval - 1).max(0)
    }

    /// The first day of step `n`, and the dates in it.
    fn period(&self, first: i64, n: i64) -> (i64, Vec<i64>) {
        let step = n * self.interval;
        let (year, month, date) = ymd(first);
        let in_months = |m: u32| self.months.is_empty() || self.months.contains(&m);
        match self.every {
            Every::Day => {
                let day = first + step;
                let (y, m, d) = ymd(day);
                let left = month_length(y, m) - i64::from(d) + 1;
                let fits = in_months(m)
                    && (self.month_days.is_empty()
                        || self.month_days.contains(&i64::from(d))
                        || self.month_days.contains(&-left))
                    && self.on_weekday(day);
                (day, if fits { vec![day] } else { Vec::new() })
            }
            Every::Week => {
                let begin = first - (first - self.week_start).rem_euclid(7) + 7 * step;
                let own = [(0, weekday(first))];
                let wanted = match self.weekdays.is_empty() {
                    true => &own[..],
                    false => &self.weekdays[..],
                };
                let dates = wanted
                    .iter()
                    .map(|(_, w)| begin + (w - self.week_start).rem_euclid(7))
                    .filter(|d| in_months(ymd(*d).1))
                    .collect();
                (begin, dates)
            }
            Every::Month => {
                let index = year * 12 + i64::from(month) - 1 + step;
                let (y, m) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
                let dates = match in_months(m) {
                    true => self.in_month(y, m, date),
                    false => Vec::new(),
                };
                (days(y, m, 1), dates)
            }
            Every::Year => {
                let y = year + step;
                let begin = days(y, 1, 1);
                let plain = self.months.is_empty() && self.month_days.is_empty();
                let dates = if plain && !self.weekdays.is_empty() {
                    self.weekdays_in(begin, days(y + 1, 1, 1))
                } else {
                    let months = match (self.months.is_empty(), self.month_days.is_empty()) {
                        (false, _) => self.months.clone(),
                        (true, false) => (1..=12).collect(),
                        (true, true) => vec![month],
                    };
                    let dates = months.into_iter().flat_map(|m| self.in_month(y, m, date));
                    dates.collect()
                };
                (begin, dates)
            }
        }
    }

    fn on_weekday(&self, day: i64) -> bool {
        self.weekdays.is_empty() || self.weekdays.iter().any(|(_, w)| *w == weekday(day))
    }

    fn in_month(&self, year: i64, month: u32, own: u32) -> Vec<i64> {
        let (begin, length) = (days(year, month, 1), month_length(year, month));
        if self.month_days.is_empty() && !self.weekdays.is_empty() {
            return self.weekdays_in(begin, begin + length);
        }
        let own = [i64::from(own)];
        let wanted = match self.month_days.is_empty() {
            true => &own[..],
            false => &self.month_days[..],
        };
        wanted
            .iter()
            .map(|d| if *d < 0 { length + 1 + d } else { *d })
            .filter(|d| (1..=length).contains(d))
            .map(|d| begin + d - 1)
            .filter(|d| self.on_weekday(*d))
            .collect()
    }

    fn weekdays_in(&self, begin: i64, end: i64) -> Vec<i64> {
        let mut found = Vec::new();
        for &(which, wanted) in &self.weekdays {
            let first = begin + (wanted - weekday(begin)).rem_euclid(7);
            let last = end - 1 - (weekday(end - 1) - wanted).rem_euclid(7);
            match which {
                0 => found.extend((first..end).step_by(7)),
                n if n > 0 => found.extend(Some(first + 7 * (n - 1)).filter(|d| *d < end)),
                n => found.extend(Some(last + 7 * (n + 1)).filter(|d| *d >= begin)),
            }
        }
        found
    }
}

fn month_length(year: i64, month: u32) -> i64 {
    let next = match month {
        12 => days(year + 1, 1, 1),
        _ => days(year, month + 1, 1),
    };
    next - days(year, month, 1)
}

/// `TU`, `2TU` or `-1TU`.
fn nth_weekday(text: &str) -> Option<(i64, i64)> {
    let text = text.trim();
    let at = text.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, name) = text.split_at(at);
    let names = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let day = names.iter().position(|n| name.eq_ignore_ascii_case(n))?;
    let number = match number {
        "" => 0,
        n => n.parse().ok().filter(|n| (-53..=53).contains(n))?,
    };
    Some((number, day as i64))
}

/// A line such as `DTSTART;TZID=Europe/London:20260131T090000`.
struct Property {
    name: String,
    zone: Option<String>,
    value: String,
}

impl Property {
    fn parse(line: &str) -> Option<Self> {
        let mut quoted = false;
        let mut parts = Vec::new();
        let mut from = 0;
        let mut value = None;
        for (i, c) in line.char_indices() {
            match c {
                '"' => quoted = !quoted,
                ';' | ':' if !quoted => {
                    parts.push(&line[from..i]);
                    from = i + 1;
                    if c == ':' {
                        value = Some(&line[from..]);
                        break;
                    }
                }
                _ => {}
            }
        }
        let mut parts = parts.into_iter();
        let name = parts.next()?.trim().to_ascii_uppercase();
        let zone = parts.filter_map(|p| p.split_once('=')).find_map(|(n, v)| {
            n.eq_ignore_ascii_case("TZID")
                .then(|| v.trim_matches('"').trim().to_string())
        });
        Some(Self {
            name,
            zone,
            value: value?.to_string(),
        })
    }

    fn moments(&self) -> Vec<Moment> {
        let each = self.value.split(',');
        each.filter_map(|v| moment(v, self.zone.as_deref()))
            .collect()
    }
}

/// `20260131`, `20260131T090000` or `20260131T090000Z`. Of a period, the start.
fn moment(text: &str, zone: Option<&str>) -> Option<Moment> {
    let text = text.split('/').next()?.trim();
    let (text, utc) = match text.strip_suffix(['Z', 'z']) {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let (date, time) = match text.split_once(['T', 't']) {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let year = i64::from(number(date, 0, 4)?);
    let (month, day) = (number(date, 4, 6)?, number(date, 6, 8)?);
    let sensible = (1601..9999).contains(&year) && (1..=12).contains(&month);
    if date.len() != 8 || !sensible || !(1..=month_length(year, month)).contains(&i64::from(day)) {
        return None;
    }
    let mut wall = days(year, month, day) * DAY;
    if let Some(time) = time {
        let (h, m) = (number(time, 0, 2)?, number(time, 2, 4)?);
        let s = number(time, 4, 6).unwrap_or(0);
        if h > 23 || m > 59 {
            return None;
        }
        wall += i64::from(h * 3600 + m * 60 + s.min(59));
    }
    Some(Moment {
        wall,
        date_only: time.is_none(),
        clock: match (time, utc, zone) {
            (None, ..) => Clock::Floating,
            (_, true, _) => Clock::Utc,
            (_, _, Some(zone)) => Clock::Zone(zone.to_string()),
            _ => Clock::Floating,
        },
    })
}

fn number(text: &str, from: usize, to: usize) -> Option<u32> {
    let digits = text.get(from..to)?;
    digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse().ok())?
}

/// `+0530` in seconds.
fn offset(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let (h, m) = (number(digits, 0, 2)?, number(digits, 2, 4)?);
    let s = number(digits, 4, 6).unwrap_or(0);
    Some(sign * i64::from(h * 3600 + m * 60 + s))
}

/// `P1DT2H30M` in seconds.
fn duration(text: &str) -> Option<i64> {
    let text = text.trim().trim_start_matches('+');
    // A negative length makes no sense for an event.
    let mut total = 0i64;
    let mut digits = String::new();
    for c in text.strip_prefix(['P', 'p'])?.chars() {
        let unit = match c.to_ascii_uppercase() {
            'T' => continue,
            'W' => 7 * DAY,
            'D' => DAY,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            c if c.is_ascii_digit() && digits.len() < 9 => {
                digits.push(c);
                continue;
            }
            _ => return None,
        };
        total += digits.parse::<i64>().ok()? * unit;
        digits.clear();
        total = total.min(LONGEST);
    }
    Some(total)
}

/// Put lines back together that were folded because of their length.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match (line.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(line.to_string()),
        }
    }
    lines
}

/// Undo the escapes, and make it fit on one line.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut escaped = false;
    for c in text.chars() {
        match (escaped, c) {
            (false, '\\') => {
                escaped = true;
                continue;
            }
            (true, 'n' | 'N') => out.push(' '),
            (_, c) if c.is_control() => out.push(' '),
            (_, c) => out.push(c),
        }
        escaped = false;
    }
    out.trim().chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::date::{iso, parse_iso};

    const ZONES: &str = "BEGIN:VTIMEZONE\r\nTZID:Europe/London\r\n\
        BEGIN:DAYLIGHT\r\nTZOFFSETFROM:+0000\r\nTZOFFSETTO:+0100\r\nDTSTART:19700329T010000\r\n\
        RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nEND:DAYLIGHT\r\n\
        BEGIN:STANDARD\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0000\r\nDTSTART:19701025T020000\r\n\
        RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
        BEGIN:VTIMEZONE\r\nTZID:Pacific Standard Time\r\n\
        BEGIN:STANDARD\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:-0700\r\nTZOFFSETTO:-0800\r\n\
        RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=1SU;BYMONTH=11\r\nEND:STANDARD\r\n\
        BEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:-0800\r\nTZOFFSETTO:-0700\r\n\
        RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=2SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n";

    fn day(text: &str) -> i64 {
        (parse_iso(text).unwrap() / crate::files::date::DAY) as i64
    }

    fn calendar(events: &str) -> Calendar {
        let events = events.replace('\n', "\r\n");
        let text = format!("BEGIN:VCALENDAR\r\n{ZONES}{events}\r\nEND:VCALENDAR\r\n");
        Calendar::parse(&text).unwrap()
    }

    /// Starts as `2026-01-31 09:00`, for somebody who lives in UTC.
    fn starts(calendar: &Calendar, from: &str, to: &str) -> Vec<String> {
        let mut found = calendar.occurrences(day(from), day(to), |utc| utc);
        found.sort_by_key(|o| o.start);
        found.iter().map(|o| show(o.start)).collect()
    }

    fn show(at: i64) -> String {
        let date = iso(at as u64 * crate::files::date::SECOND);
        let minutes = at.rem_euclid(DAY) / 60;
        format!("{date} {:02}:{:02}", minutes / 60, minutes % 60)
    }

    fn series(start: &str, rule: &str, from: &str, to: &str) -> Vec<String> {
        let text = format!("BEGIN:VEVENT\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT");
        let found = starts(&calendar(&text), from, to);
        found.iter().map(|s| s[..10].to_string()).collect()
    }

    #[test]
    fn words_and_all_day_events() {
        let c = calendar(
            "X-WR-CALNAME:Home\\, sweet\nBEGIN:VEVENT\nUID:1\nSUMMARY:Lunch\\; with\n  Sam\\nand co\n\
             LOCATION:Caf\u{e9}\nDTSTART;VALUE=DATE:20260130\nDTEND;VALUE=DATE:20260201\n\
             BEGIN:VALARM\nSUMMARY:not this\nEND:VALARM\nEND:VEVENT",
        );
        assert_eq!(c.name.as_deref(), Some("Home, sweet"));
        let found = c.occurrences(day("2026-01-31"), day("2026-02-10"), |t| t + 3600);
        assert_eq!(found.len(), 1);
        let o = &found[0];
        assert_eq!(
            (o.title.as_str(), o.place.as_str()),
            ("Lunch; with Sam and co", "Café")
        );
        assert!(o.all_day && o.is_on(day("2026-01-30")) && o.is_on(day("2026-01-31")));
        assert!(!o.is_on(day("2026-02-01")) && !o.is_on(day("2026-01-29")));
    }

    #[test]
    fn a_weekly_meeting_keeps_its_time_when_the_clocks_change() {
        let c = calendar(
            "BEGIN:VEVENT\nUID:1\nDTSTART;TZID=Europe/London:20260323T090000\n\
             DTEND;TZID=Europe/London:20260323T100000\nRRULE:FREQ=WEEKLY\nEND:VEVENT",
        );
        let found = starts(&c, "2026-03-20", "2026-04-02");
        assert_eq!(found, ["2026-03-23 09:00", "2026-03-30 08:00"]);
        let winter = starts(&c, "2026-10-20", "2026-11-01");
        assert_eq!(winter, ["2026-10-26 09:00"]);
    }

    #[test]
    fn outlook_names_zones_in_its_own_way() {
        let c = calendar(
            "BEGIN:VEVENT\nDTSTART;TZID=\"Pacific Standard Time\":20260701T170000\nDURATION:PT1H30M\n\
             END:VEVENT\nBEGIN:VEVENT\nDTSTART;TZID=Pacific Standard Time:20260102T090000\nEND:VEVENT",
        );
        assert_eq!(starts(&c, "2026-07-02", "2026-07-03"), ["2026-07-02 00:00"]);
        assert_eq!(starts(&c, "2026-01-01", "2026-01-05"), ["2026-01-02 17:00"]);
    }

    #[test]
    fn changed_moved_and_deleted_dates() {
        let c = calendar(
            "BEGIN:VEVENT\nUID:a\nDTSTART;TZID=Europe/London:20260601T090000\n\
             RRULE:FREQ=DAILY;COUNT=5\nEXDATE;TZID=Europe/London:20260602T090000\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20260603T080000Z\n\
             DTSTART;TZID=Europe/London:20260603T140000\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:a\nRECURRENCE-ID;TZID=Europe/London:20260604T090000\n\
             DTSTART;TZID=Europe/London:20260604T090000\nSTATUS:CANCELLED\nEND:VEVENT",
        );
        assert_eq!(
            starts(&c, "2026-05-01", "2026-07-01"),
            ["2026-06-01 08:00", "2026-06-03 13:00", "2026-06-05 08:00"]
        );
    }

    #[test]
    fn rules_of_every_kind() {
        let every = |rule, from, to| series("20260105T100000Z", rule, from, to);
        assert_eq!(
            every(
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR",
                "2026-01-01",
                "2026-01-31"
            ),
            ["2026-01-05", "2026-01-09", "2026-01-19", "2026-01-23"]
        );
        assert_eq!(
            every("FREQ=MONTHLY;BYDAY=2TU", "2026-02-01", "2026-04-01"),
            ["2026-02-10", "2026-03-10"]
        );
        assert_eq!(
            every(
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
                "2026-01-01",
                "2026-03-01"
            ),
            ["2026-01-30", "2026-02-27"]
        );
        assert_eq!(
            every("FREQ=MONTHLY;BYMONTHDAY=-1", "2028-02-01", "2028-03-01"),
            ["2028-02-29"]
        );
        assert_eq!(
            every(
                "FREQ=DAILY;UNTIL=20260107T100000Z",
                "2026-01-01",
                "2027-01-01"
            )
            .len(),
            3
        );
        assert_eq!(
            every("FREQ=YEARLY", "2030-01-01", "2031-12-31"),
            ["2030-01-05", "2031-01-05"]
        );
        // The 31st and 29 February are skipped where they do not exist.
        assert_eq!(
            series("20260131", "FREQ=MONTHLY", "2026-02-01", "2026-04-30"),
            ["2026-03-31"]
        );
        assert_eq!(
            series("20240229", "FREQ=YEARLY", "2025-01-01", "2029-01-01"),
            ["2028-02-29"]
        );
        // Counting starts at the first date, not where we look.
        assert_eq!(
            every("FREQ=DAILY;COUNT=40", "2026-02-12", "2027-01-01"),
            ["2026-02-12", "2026-02-13"]
        );
        // Never happens, but must not take forever either.
        let never = "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30";
        assert!(every(never, "2026-01-01", "2199-01-01").is_empty());
    }

    #[test]
    fn a_web_page_is_no_calendar() {
        assert!(Calendar::parse("<!DOCTYPE html>").is_none());
        assert!(Calendar::parse("").is_none());
        assert!(Calendar::parse("\u{feff}BEGIN:VCALENDAR\nEND:VCALENDAR").is_some());
    }

    /// The taskbar ends if this panics, and it would read the same file again
    /// after it restarts.
    #[test]
    fn damaged_files_do_no_harm() {
        let good = format!(
            "BEGIN:VCALENDAR\n{ZONES}BEGIN:VEVENT\nUID:1\nSUMMARY:a\\\nDTSTART;TZID=Europe/London:20260105T100000\n\
             DTEND:20260105T110000Z\nRRULE:FREQ=MONTHLY;INTERVAL=1;COUNT=9;BYDAY=-1MO;BYSETPOS=1\n\
             EXDATE:20260126\nDURATION:P1W\nEND:VEVENT\nEND:VCALENDAR"
        );
        let junk = [
            "",
            "9",
            "-",
            "é",
            ":",
            ";",
            "=",
            "\n",
            "\"",
            "99999999999999999999",
            "T",
            "0",
        ];
        let mut seed = 7u32;
        let mut random = |most: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % most
        };
        for _ in 0..4_000 {
            let mut text: Vec<char> = good.chars().collect();
            for _ in 0..=random(6) {
                let at = random(text.len());
                let end = (at + random(4)).min(text.len());
                text.splice(at..end, junk[random(junk.len())].chars());
            }
            let text: String = text.into_iter().collect();
            if let Some(c) = Calendar::parse(&text) {
                c.occurrences(day("2026-01-01"), day("2026-02-12"), |t| t);
            }
        }
    }
}
