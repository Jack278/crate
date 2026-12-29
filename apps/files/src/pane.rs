//! One list of files: what is in it, in which order, and what is selected.
//! No windows and no drawing.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate_common::files::entry::{Entry, Extra};
use crate_common::files::filter::{Context, Filter};
use crate_common::files::flow::Flow;
use crate_common::files::place::{is_server, Place};
use crate_common::files::sort::{arrange, Facts, Group, GroupBy, Order, SortBy};
use crate_common::files::views::{Shown, View};
use crate_common::layout::{scale, Rect};
use crate_common::settings::Files;
use crate_win::files::Watch;

/// Somewhere the pane was before.
#[derive(Debug, Clone, PartialEq)]
pub struct Past {
    pub place: Place,
    pub scroll: i32,
    /// What was selected first.
    pub name: Option<String>,
}

pub struct Pane {
    pub id: u64,
    pub place: Place,
    /// The place that `entries` are from. Differs while a new one is read.
    pub held: Option<Place>,
    /// Whether `entries` is everything, not only the start.
    pub complete: bool,
    pub back: Vec<Past>,
    pub forward: Vec<Past>,
    pub entries: Vec<Entry>,
    /// Whether a folder's `size` is known.
    pub measured: Vec<bool>,
    marks: Vec<bool>,
    /// Places in `entries`, in the order on the screen.
    pub shown: Vec<usize>,
    pub groups: Vec<Group>,
    pub look: Shown,
    /// Only show what matches this.
    pub filter: String,
    /// Where the keyboard is, and where a range began. Places in `shown`.
    pub focus: Option<usize>,
    pub anchor: usize,
    /// The listing whose results count. Older ones arrive too late.
    pub run: u64,
    pub stop: Arc<AtomicBool>,
    pub loading: bool,
    /// When this was asked for, until it is on the screen.
    pub asked: Option<Instant>,
    /// The folder changed while it was being read.
    pub stale: bool,
    pub problem: Option<String>,
    pub watch: Option<Watch>,
    pub flow: Flow,
    /// Where the items are in the window, and the column titles above them.
    pub list: Rect,
    pub head: Rect,
    /// The strip with the path, when there are two panes.
    pub strip: Rect,
    pub scroll: i32,
    /// Where the list is scrolling to.
    pub goal: i32,
    /// Select these names once they are there, and maybe rename the first.
    pub wanted: Vec<String>,
    pub wanted_scroll: Option<i32>,
    pub then_rename: bool,
}

const MOST_PAST: usize = 100;

impl Pane {
    pub fn new(id: u64, place: Place, look: Shown) -> Pane {
        Pane {
            id,
            place,
            held: None,
            complete: false,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            measured: Vec::new(),
            marks: Vec::new(),
            shown: Vec::new(),
            groups: Vec::new(),
            look,
            filter: String::new(),
            focus: None,
            anchor: 0,
            run: 0,
            stop: Arc::default(),
            loading: false,
            asked: None,
            stale: false,
            problem: None,
            watch: None,
            flow: Flow::default(),
            list: Rect::default(),
            head: Rect::default(),
            strip: Rect::default(),
            scroll: 0,
            goal: 0,
            wanted: Vec::new(),
            wanted_scroll: None,
            then_rename: false,
        }
    }

    /// Stop whatever threads are doing for this pane.
    pub fn abandon(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
    }

    fn now_past(&self) -> Past {
        Past {
            place: self.place.clone(),
            scroll: self.scroll,
            name: self.selected().first().map(|e| e.name.clone()),
        }
    }

    /// Leave for another place. The caller then reads it.
    pub fn leave_for(&mut self, place: Place) {
        let past = self.now_past();
        self.back.push(past);
        if self.back.len() > MOST_PAST {
            self.back.remove(0);
        }
        self.forward.clear();
        self.arrive(place);
    }

    fn arrive(&mut self, place: Place) {
        self.place = place;
        self.filter.clear();
        self.watch = None;
        self.wanted.clear();
        self.wanted_scroll = None;
        self.then_rename = false;
        self.focus = None;
        self.anchor = 0;
    }

    /// Go back or forward. False if there is nowhere to go.
    pub fn retrace(&mut self, back: bool) -> bool {
        let from = if back {
            &mut self.back
        } else {
            &mut self.forward
        };
        let Some(past) = from.pop() else {
            return false;
        };
        let now = self.now_past();
        if back {
            self.forward.push(now);
        } else {
            self.back.push(now);
        }
        self.arrive(past.place);
        self.wanted = past.name.into_iter().collect();
        self.wanted_scroll = Some(past.scroll);
        true
    }

    fn folder(&self) -> &str {
        let held = self.held.as_ref().unwrap_or(&self.place);
        held.folder().unwrap_or_default()
    }

    /// Whether the list on the screen is the one of `place`. Clicks on an old
    /// list would do something else than they seem to.
    pub fn ready(&self) -> bool {
        self.held.as_ref() == Some(&self.place)
    }

    pub fn path(&self, entry: &Entry) -> String {
        entry.path_in(self.folder())
    }

    fn key(&self, entry: &Entry) -> String {
        match &entry.path {
            Some(path) => path.to_lowercase(),
            None => entry.name.to_lowercase(),
        }
    }

    /// Take a new list, keeping what was selected if it is the same place.
    pub fn take(&mut self, entries: Vec<Entry>) {
        let same_place = self.ready();
        self.held = Some(self.place.clone());
        let mut kept = HashSet::new();
        let mut focus = None;
        let mut sizes = std::collections::HashMap::new();
        if same_place {
            for (i, e) in self.entries.iter().enumerate() {
                if self.marks[i] {
                    kept.insert(self.key(e));
                }
                if self.measured[i] {
                    sizes.insert(self.key(e), e.size);
                }
            }
            focus = self.focused().map(|e| self.key(e));
        }
        self.entries = entries;
        self.marks = self
            .entries
            .iter()
            .map(|e| kept.contains(&self.key(e)))
            .collect();
        self.measured = vec![false; self.entries.len()];
        if !sizes.is_empty() {
            // Old sizes stay until new ones arrive, so that nothing jumps.
            for i in 0..self.entries.len() {
                if self.entries[i].is_folder() {
                    if let Some(size) = sizes.get(&self.key(&self.entries[i])) {
                        self.entries[i].size = *size;
                        self.measured[i] = true;
                    }
                }
            }
        }
        // `arrange` finds the place again.
        self.focus = None;
        self.shown = (0..self.entries.len()).collect();
        if let Some(focus) = focus {
            self.focus = self.entries.iter().position(|e| self.key(e) == focus);
        }
    }

    /// Shows computers, or what one of them shares.
    pub fn on_network(&self) -> bool {
        match &self.place {
            Place::Network => true,
            Place::Folder(path) => is_server(path),
            _ => false,
        }
    }

    /// Search results arrive bit by bit.
    pub fn add(&mut self, entries: Vec<Entry>) {
        self.entries.extend(entries);
        self.marks.resize(self.entries.len(), false);
        self.measured.resize(self.entries.len(), false);
    }

    /// Work out which entries to show and in which order.
    pub fn arrange(&mut self, s: &Files, facts: &Facts<'_>) {
        let focused = self.focus.and_then(|at| self.shown.get(at).copied());
        let filter = Filter::parse(&self.filter);
        let entries = &self.entries;
        let visible = |e: &Entry| {
            if matches!(self.place, Place::Home | Place::RecycleBin | Place::Tag(_)) {
                return true;
            }
            (s.hidden || !e.is_hidden()) && (s.system || !e.is_system())
        };
        let matches = |e: &Entry| {
            if filter.is_empty() {
                return true;
            }
            let tag = (facts.tag)(e).map(facts.tag_name);
            let context = Context {
                now: facts.now,
                tag: tag.as_deref(),
            };
            filter.matches(e, &context)
        };
        self.shown.clear();
        self.shown
            .extend((0..entries.len()).filter(|&i| visible(&entries[i]) && matches(&entries[i])));
        if self.place == Place::Home {
            // The home page has an order of its own.
            self.groups.clear();
            for &i in &self.shown {
                let title = match entries[i].extra.as_deref() {
                    Some(Extra::Group(name)) => *name,
                    _ => "Drives",
                };
                match self.groups.last_mut() {
                    Some(g) if g.title == title => g.count += 1,
                    _ => self.groups.push(Group {
                        title: title.into(),
                        count: 1,
                    }),
                }
            }
        } else {
            let order = Order {
                by: self.look.by,
                descending: self.look.descending,
                group: self.look.group,
                folders_first: s.folders_first,
            };
            self.groups = arrange(entries, &mut self.shown, order, facts);
        }
        // What cannot be seen must not be deleted by accident.
        let mut seen = vec![false; self.entries.len()];
        self.shown.iter().for_each(|&i| seen[i] = true);
        self.marks.iter_mut().zip(&seen).for_each(|(m, s)| *m &= s);
        self.focus = focused.and_then(|e| self.shown.iter().position(|&i| i == e));
        self.anchor = self.focus.unwrap_or(0);
    }

    /// Lay the items out again. `view` differs from `look` on the home page.
    pub fn lay_out(&mut self, compact: bool, dpi: u32) {
        let ((width, height), _) = self.view().cell(compact);
        let width = if self.view() == View::Details {
            self.list.width().max(1)
        } else {
            scale(width, dpi)
        };
        let room = self.list.width() - self.margin(dpi) * 2;
        self.flow = Flow::new(
            &self.groups,
            if self.view() == View::Details {
                self.list.width()
            } else {
                room
            },
            (width, scale(height, dpi)),
            scale(38, dpi),
        );
        self.goal = self.goal.clamp(0, self.most_scroll());
        self.scroll = self.scroll.clamp(0, self.most_scroll());
    }

    /// Empty space at both sides of a grid.
    pub fn margin(&self, dpi: u32) -> i32 {
        if self.view() == View::Details {
            0
        } else {
            scale(8, dpi)
        }
    }

    pub fn view(&self) -> View {
        match self.place {
            Place::Home => View::Tiles,
            _ => self.look.view,
        }
    }

    pub fn most_scroll(&self) -> i32 {
        // A little room after the last item, to click on.
        (self.flow.height + self.list.height() / 6 - self.list.height()).max(0)
    }

    pub fn scroll_by(&mut self, by: i32) {
        self.goal = (self.goal + by).clamp(0, self.most_scroll());
    }

    /// Where an item is in the window.
    pub fn area(&self, at: usize, dpi: u32) -> Option<Rect> {
        let a = self.flow.area(at)?;
        let (x, y) = (
            self.list.left + self.margin(dpi),
            self.list.top - self.scroll,
        );
        Some(Rect {
            left: a.left + x,
            top: a.top + y,
            right: a.right + x,
            bottom: a.bottom + y,
        })
    }

    pub fn at(&self, x: i32, y: i32, dpi: u32) -> Option<usize> {
        if !self.list.contains(x, y) || !self.ready() {
            return None;
        }
        let x = x - self.list.left - self.margin(dpi);
        self.flow.at(x, y - self.list.top + self.scroll)
    }

    /// Scroll as little as possible until an item can be seen.
    pub fn reveal(&mut self, at: usize) {
        if let Some(a) = self.flow.area(at) {
            let most = a.top.min(self.most_scroll());
            let least = a.bottom - self.list.height();
            self.goal = self.goal.min(most).max(least).max(0);
        }
    }

    pub fn entry(&self, at: usize) -> Option<&Entry> {
        self.entries.get(*self.shown.get(at)?)
    }

    pub fn focused(&self) -> Option<&Entry> {
        if !self.ready() {
            return None;
        }
        self.entry(self.focus?)
    }

    pub fn is_marked(&self, at: usize) -> bool {
        self.shown.get(at).is_some_and(|&i| self.marks[i])
    }

    fn mark(&mut self, at: usize, on: bool) {
        if let Some(&i) = self.shown.get(at) {
            self.marks[i] = on;
        }
    }

    pub fn marked(&self) -> usize {
        self.marks.iter().filter(|m| **m).count()
    }

    /// The selected entries in the order on the screen.
    pub fn selected(&self) -> Vec<&Entry> {
        if !self.ready() {
            return Vec::new();
        }
        let on = |i: &&usize| self.marks[**i];
        self.shown
            .iter()
            .filter(on)
            .map(|&i| &self.entries[i])
            .collect()
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.selected().iter().map(|e| self.path(e)).collect()
    }

    pub fn select_none(&mut self) {
        self.marks.fill(false);
    }

    /// Select one item only.
    pub fn select(&mut self, at: usize) {
        self.select_none();
        self.mark(at, true);
        self.focus = Some(at);
        self.anchor = at;
    }

    pub fn toggle(&mut self, at: usize) {
        self.mark(at, !self.is_marked(at));
        self.focus = Some(at);
        self.anchor = at;
    }

    /// Select from the last single choice up to here.
    pub fn select_to(&mut self, at: usize, add: bool) {
        if !add {
            self.select_none();
        }
        for i in self.anchor.min(at)..=self.anchor.max(at) {
            self.mark(i, true);
        }
        self.focus = Some(at);
    }

    /// Select by a test on each shown entry.
    pub fn select_where(&mut self, add: bool, test: impl Fn(&Entry) -> bool) {
        for &i in &self.shown {
            self.marks[i] = (add && self.marks[i]) || test(&self.entries[i]);
        }
        let first = (0..self.shown.len()).find(|&at| self.is_marked(at));
        self.focus = first.or(self.focus);
    }

    pub fn invert(&mut self) {
        for &i in &self.shown {
            self.marks[i] = !self.marks[i];
        }
    }

    /// Select what a rubber band covers, on top of what was selected before.
    pub fn select_band(&mut self, before: &[bool], items: &[usize]) {
        if self.marks.len() == before.len() {
            self.marks.copy_from_slice(before);
        }
        items.iter().for_each(|&at| self.mark(at, true));
    }

    pub fn marks(&self) -> Vec<bool> {
        self.marks.clone()
    }

    /// Select the names that were asked for, if they are there by now.
    pub fn find_wanted(&mut self) -> bool {
        if self.wanted.is_empty() {
            return false;
        }
        let wanted: HashSet<String> = self.wanted.iter().map(|w| w.to_lowercase()).collect();
        let found: Vec<usize> = (0..self.shown.len())
            .filter(|&at| {
                self.entry(at)
                    .is_some_and(|e| wanted.contains(&e.name.to_lowercase()))
            })
            .collect();
        let Some(&first) = found.first() else {
            return false;
        };
        self.select(first);
        found.iter().for_each(|&at| self.mark(at, true));
        self.wanted.clear();
        self.reveal(first);
        true
    }

    /// The next item whose name starts with `text`, after where we are.
    pub fn starting_with(&self, text: &str, extensions: bool) -> Option<usize> {
        let text = text.to_lowercase();
        let count = self.shown.len();
        // One letter goes on to the next match, more letters stay on this one.
        let from = match self.focus {
            Some(at) if text.chars().count() == 1 => at + 1,
            Some(at) => at,
            None => 0,
        };
        (0..count).map(|i| (from + i) % count).find(|&at| {
            self.entry(at)
                .is_some_and(|e| e.label(extensions).to_lowercase().starts_with(&text))
        })
    }

    /// The columns that make sense here, whatever the user picked.
    pub fn extra_column(&self) -> Option<SortBy> {
        let elsewhere = matches!(
            self.place,
            Place::RecycleBin | Place::Search { .. } | Place::Tag(_)
        );
        elsewhere.then_some(SortBy::Place)
    }
}

/// How a place looks when nobody chose anything.
pub fn usual_look(place: &Place, s: &Files) -> Shown {
    let (by, descending) = match place {
        Place::RecycleBin => (SortBy::Modified, true),
        _ => (SortBy::Name, false),
    };
    let view = match place {
        Place::RecycleBin | Place::Search { .. } | Place::Zip { .. } => View::Details,
        Place::Network => View::Tiles,
        Place::Folder(path) if is_server(path) => View::Tiles,
        _ => s.view,
    };
    Shown {
        view,
        by,
        descending,
        group: GroupBy::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate_common::files::entry::{DIRECTORY, HIDDEN};

    fn entry(name: &str, attributes: u32) -> Entry {
        Entry {
            name: name.into(),
            attributes,
            ..Entry::default()
        }
    }

    fn sorted(pane: &mut Pane, s: &Files) {
        let facts = Facts {
            tag: &|_| None,
            tag_name: &|_| String::new(),
            now: 0,
        };
        pane.arrange(s, &facts);
        pane.list = Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 100,
        };
        pane.lay_out(false, 96);
    }

    fn pane() -> Pane {
        let s = Files::default();
        let place = Place::Folder(r"C:\a".into());
        let mut pane = Pane::new(1, place.clone(), usual_look(&place, &s));
        let names = ["b.txt", "a.txt", "c.txt"].map(|n| entry(n, 0));
        let mut all = names.to_vec();
        all.push(entry("z", DIRECTORY));
        all.push(entry("secret", HIDDEN));
        pane.take(all);
        sorted(&mut pane, &s);
        pane
    }

    fn names(pane: &Pane) -> Vec<String> {
        pane.selected().iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn folders_come_first_and_hidden_files_are_left_out() {
        let pane = pane();
        let shown: Vec<&str> = pane.shown.iter().map(|&i| &*pane.entries[i].name).collect();
        assert_eq!(shown, ["z", "a.txt", "b.txt", "c.txt"]);
    }

    #[test]
    fn ranges_toggles_and_inverting() {
        let mut pane = pane();
        pane.select(1);
        pane.select_to(3, false);
        assert_eq!(names(&pane), ["a.txt", "b.txt", "c.txt"]);
        pane.toggle(2);
        assert_eq!(names(&pane), ["a.txt", "c.txt"]);
        pane.invert();
        assert_eq!(names(&pane), ["z", "b.txt"]);
        assert_eq!(pane.marked(), 2);
    }

    #[test]
    fn a_new_list_keeps_the_selection_and_sizes_by_name() {
        let mut pane = pane();
        pane.select(2);
        pane.measured[3] = true;
        pane.entries[3].size = 77;
        let again = vec![entry("z", DIRECTORY), entry("a0.txt", 0), entry("b.txt", 0)];
        pane.take(again);
        sorted(&mut pane, &Files::default());
        assert_eq!(names(&pane), ["b.txt"]);
        assert_eq!(pane.focused().map(|e| &*e.name), Some("b.txt"));
        assert_eq!((pane.entries[0].size, pane.measured[0]), (77, true));
    }

    #[test]
    fn what_a_filter_hides_is_no_longer_selected() {
        let mut pane = pane();
        pane.select_where(false, |_| true);
        pane.filter = "b".into();
        sorted(&mut pane, &Files::default());
        pane.filter.clear();
        sorted(&mut pane, &Files::default());
        assert_eq!(names(&pane), ["b.txt"]);
    }

    #[test]
    fn back_and_forward_remember_the_selection() {
        let mut pane = pane();
        pane.select(1);
        pane.leave_for(Place::Home);
        assert!(!pane.ready() && pane.selected().is_empty());
        assert!(pane.retrace(true));
        assert_eq!(pane.place, Place::Folder(r"C:\a".into()));
        assert_eq!(pane.wanted, ["a.txt"]);
        assert!(!pane.retrace(true));
        assert!(pane.retrace(false));
        assert_eq!(pane.place, Place::Home);
    }

    #[test]
    fn typing_letters_finds_names() {
        let mut pane = pane();
        assert_eq!(pane.starting_with("B", true), Some(2));
        pane.select(2);
        assert_eq!(pane.starting_with("b", true), Some(2));
        assert_eq!(pane.starting_with("c.t", true), Some(3));
        assert_eq!(pane.starting_with("x", true), None);
        assert_eq!(
            Pane::new(1, Place::Home, pane.look).starting_with("a", true),
            None
        );
    }
}
