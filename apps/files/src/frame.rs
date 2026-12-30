//! One window with its tabs, and going from place to place.
//!
//! `state` is only ever borrowed for a moment. Menus, dragging and some calls to
//! Windows deliver messages to this window while they run, so no borrow may be
//! held across them.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

use crate_common::edit::TextField;
use crate_common::files::entry::{self, Entry, Extra, REPARSE};
use crate_common::files::place::{is_within, parent, Place};
use crate_common::files::sort::{Facts, SortBy};
use crate_common::files::views::Shown;
use crate_common::layout::{scale, Rect};
use crate_ui::form;
use crate_win::draw::{glyph, Colour, Font, Painter};
use crate_win::files::{Change, Operation, Watch};
use crate_win::folders::{self, Contents};
use crate_win::media::Player;
use crate_win::window::{self, Kind, OwnedWindow, Window};
use crate_win::{clipboard, dragdrop, Result};

use crate::app::{written_out, After, App};
use crate::chrome::{Chrome, Hit, MediaPart, SideRow, Wish};
use crate::command::place_of;
use crate::paint;
use crate::pane::{usual_look, Pane};
use crate::preview::{self, Content, Controls};
use crate::workers::{self, Work};

pub const FILES_CLASS: &str = "Crate.Files";

pub const TIMER_LOADING: usize = 1;
pub const TIMER_PREVIEW: usize = 2;
pub const TIMER_SPRING: usize = 3;
pub const TIMER_BAND: usize = 4;
pub const TIMER_MESSAGE: usize = 5;
pub const TIMER_MEDIA: usize = 6;

pub struct Tab {
    /// One or two.
    pub panes: Vec<Pane>,
    pub active: usize,
}

/// Which text the user is typing in.
#[derive(Debug, Clone, PartialEq)]
pub enum Typing {
    Address,
    Search,
    Rename {
        pane: u64,
        path: String,
        /// Put back behind the name if the user cannot change it.
        ending: String,
    },
}

pub struct Edit {
    pub what: Typing,
    pub field: TextField,
    /// Where the text is, as last drawn.
    pub words: Cell<Rect>,
    pub selecting: bool,
}

/// What the mouse button went down on.
#[derive(Debug, Clone)]
pub enum Press {
    Part(Hit),
    Tab {
        tab: usize,
        start: (i32, i32),
        moved: bool,
    },
    Item {
        start: (i32, i32),
        /// Select only this one if the button comes up without a drag.
        only: Option<usize>,
        /// Open it when the button comes up.
        open: bool,
    },
    Side {
        row: usize,
        start: (i32, i32),
    },
    /// Selecting with a frame around the items.
    Band {
        pane: usize,
        /// In the list, not on the screen: it scrolls along.
        start: (i32, i32),
        now: (i32, i32),
        before: Vec<bool>,
    },
    Bar {
        pane: usize,
        grab: i32,
    },
    SideEdge,
    PreviewEdge,
    Split,
    /// Moving along an audio or video file.
    Seek,
    Column {
        by: SortBy,
        right: i32,
    },
}

pub struct State {
    pub tabs: Vec<Tab>,
    pub tab: usize,
    /// Tabs that were closed, the last one at the end.
    pub closed: Vec<Vec<Place>>,
    pub chrome: Chrome,
    /// The chrome no longer fits what it shows.
    pub stale: bool,
    pub side_rows: Vec<SideRow>,
    pub side_scroll: i32,
    /// Folders whose contents are shown in the tree.
    pub open: Vec<String>,
    pub hover: Option<Hit>,
    pub press: Option<Press>,
    pub edit: Option<Edit>,
    pub preview: Option<preview::Shown>,
    /// The preview fills the window instead of the side.
    pub peek: bool,
    preview_run: u64,
    /// Look for new pictures this many more times, though nothing plays.
    settling: u32,
    /// Letters typed to find a name, and when the last one came.
    pub typed: Option<(String, Instant)>,
    /// Something the user should know, and whether it is a problem.
    pub message: Option<String>,
    /// Where files that are dragged over the window would go.
    pub drop_at: Option<Hit>,
    /// The share of the first of two panes.
    pub split: f32,
    /// Cut files, in lower case. They look faded.
    pub cut: Vec<String>,
}

impl State {
    pub fn pane(&self) -> Option<&Pane> {
        let tab = self.tabs.get(self.tab)?;
        tab.panes.get(tab.active)
    }

    pub fn pane_mut(&mut self) -> Option<&mut Pane> {
        let tab = self.tabs.get_mut(self.tab)?;
        tab.panes.get_mut(tab.active)
    }

    /// The panes on the screen.
    pub fn panes(&self) -> &[Pane] {
        self.tabs.get(self.tab).map_or(&[], |t| &t.panes)
    }

    pub fn panes_mut(&mut self) -> &mut [Pane] {
        self.tabs
            .get_mut(self.tab)
            .map_or(&mut [], |t| &mut t.panes)
    }

    fn find(&mut self, id: u64) -> Option<&mut Pane> {
        self.tabs
            .iter_mut()
            .flat_map(|t| &mut t.panes)
            .find(|p| p.id == id)
    }

    pub fn active(&self) -> usize {
        self.tabs.get(self.tab).map_or(0, |t| t.active)
    }
}

pub struct Frame {
    pub app: Rc<App>,
    owned: RefCell<Option<OwnedWindow>>,
    handle: Cell<Window>,
    pub painter: Painter,
    pub state: RefCell<State>,
    accepts: RefCell<Option<dragdrop::Registration>>,
    pub me: Weak<Frame>,
}

impl Frame {
    pub fn open(app: &Rc<App>, area: Rect, maximised: bool) -> Result<Rc<Frame>> {
        let _ = maximised;
        let frame = Rc::new_cyclic(|me| Frame {
            app: app.clone(),
            owned: RefCell::new(None),
            handle: Cell::new(Window::none()),
            painter: Painter::default(),
            state: RefCell::new(State {
                tabs: Vec::new(),
                tab: 0,
                closed: Vec::new(),
                chrome: Chrome::default(),
                stale: true,
                side_rows: Vec::new(),
                side_scroll: 0,
                open: Vec::new(),
                hover: None,
                press: None,
                edit: None,
                preview: None,
                peek: false,
                preview_run: 0,
                settling: 0,
                typed: None,
                message: None,
                drop_at: None,
                split: 0.5,
                cut: Vec::new(),
            }),
            accepts: RefCell::new(None),
            me: me.clone(),
        });
        let composited = app.factory.composited();
        let window = window::create(FILES_CLASS, Kind::Frame, area, composited, frame.clone())?;
        frame.handle.set(*window);
        window.dark_title_bar(app.theme.get().dark);
        let target = Rc::new(crate::drop::Target(frame.me.clone()));
        frame
            .accepts
            .replace(dragdrop::accept(&window, target).ok());
        frame.owned.replace(Some(window));
        frame.fill_side();
        frame.read_clipboard();
        Ok(frame)
    }

    pub fn window(&self) -> Window {
        self.handle.get()
    }

    pub fn show(&self, maximised: bool) {
        self.window().show(maximised);
        self.window().focus();
    }

    pub fn redraw(&self) {
        self.window().redraw();
    }

    /// Lay everything out again before the next frame is drawn.
    pub fn changed(&self) {
        self.state.borrow_mut().stale = true;
        self.redraw();
    }

    pub fn close(self: &Rc<Self>) {
        let places = {
            let mut state = self.state.borrow_mut();
            let places = |t: &Tab| t.panes.iter().map(|p| p.place.clone()).collect();
            let all = state.tabs.iter().map(places).collect();
            state
                .tabs
                .iter_mut()
                .for_each(|t| t.panes.iter_mut().for_each(Pane::abandon));
            state.tabs.clear();
            all
        };
        self.stop_media();
        self.app.closed(self, places);
        self.accepts.take();
        // Destroys the window, which still sends it messages.
        let window = self.owned.take();
        drop(window);
        self.app.quit_if_idle();
    }

    /// Close without saving, because its last tab went to another window.
    pub fn vanish(self: &Rc<Self>) {
        self.app
            .frames
            .borrow_mut()
            .retain(|f| !Rc::ptr_eq(f, self));
        self.stop_media();
        self.accepts.take();
        let window = self.owned.take();
        drop(window);
    }

    /// Tell the user something in the status bar.
    pub fn say(&self, message: &str) {
        self.state.borrow_mut().message = Some(message.trim().to_string());
        self.window().start_timer(TIMER_MESSAGE, 8_000, 500);
        self.redraw();
    }

    // ---- What is where ----

    pub fn has(&self, pane: u64) -> bool {
        self.state.borrow_mut().find(pane).is_some()
    }

    pub fn place(&self) -> Option<Place> {
        self.state.borrow().pane().map(|p| p.place.clone())
    }

    /// The folder that is shown, if it is an ordinary one.
    pub fn folder(&self) -> Option<String> {
        self.place()?.folder().map(str::to_string)
    }

    /// The other of two panes and its folder.
    pub fn other_folder(&self) -> Option<(u64, String)> {
        let state = self.state.borrow();
        let tab = state.tabs.get(state.tab)?;
        let other = tab.panes.get(1 - tab.active.min(1))?;
        Some((other.id, other.place.folder()?.to_string()))
    }

    pub fn selected_paths(&self) -> Vec<String> {
        let state = self.state.borrow();
        state.pane().map(Pane::selected_paths).unwrap_or_default()
    }

    pub fn selected_places(&self) -> Vec<Place> {
        let entries: Vec<(Entry, String)> = {
            let state = self.state.borrow();
            let Some(pane) = state.pane() else {
                return Vec::new();
            };
            let selected = pane.selected();
            selected
                .iter()
                .map(|e| ((*e).clone(), pane.path(e)))
                .collect()
        };
        entries
            .iter()
            .filter_map(|(e, path)| place_of(e, path))
            .collect()
    }

    /// Where selected files in the recycle bin are, and where they were.
    pub fn deleted(&self) -> Vec<(String, String)> {
        let state = self.state.borrow();
        let selected = state.pane().map(Pane::selected).unwrap_or_default();
        let pair = |e: &&Entry| match (&e.path, e.extra.as_deref()) {
            (Some(kept), Some(Extra::Deleted { from })) => Some((kept.to_string(), from.clone())),
            _ => None,
        };
        selected.iter().filter_map(pair).collect()
    }

    /// Whether a tab shows this place already. Goes to it if so.
    pub fn shows(&self, place: &Place) -> bool {
        let found = {
            let state = self.state.borrow();
            let shows = |t: &Tab| t.panes.iter().any(|p| p.place == *place);
            state.tabs.iter().position(shows)
        };
        if let Some(tab) = found {
            self.show_tab(tab);
        }
        found.is_some()
    }

    // ---- Tabs ----

    fn look_for(&self, place: &Place) -> Shown {
        let files = self.app.settings.get().files;
        let own = match place.folder() {
            Some(path) if files.remember_views => self.app.views.borrow().of(path),
            _ => None,
        };
        own.unwrap_or_else(|| usual_look(place, &files))
    }

    fn new_pane(&self, place: Place) -> Pane {
        let place = written_out(place);
        let look = self.look_for(&place);
        Pane::new(self.app.number(), place, look)
    }

    pub fn add_tab(&self, places: Vec<Place>) {
        let panes: Vec<Pane> = places.into_iter().map(|p| self.new_pane(p)).collect();
        if panes.is_empty() {
            return;
        }
        let ids: Vec<u64> = panes.iter().map(|p| p.id).collect();
        self.state.borrow_mut().tabs.push(Tab { panes, active: 0 });
        ids.into_iter().for_each(|id| self.load(id));
        self.changed();
    }

    /// Open a place in a new tab next to the current one.
    pub fn open_tab(&self, place: Place, show: bool) {
        let pane = self.new_pane(place);
        let id = pane.id;
        let tab = Tab {
            panes: vec![pane],
            active: 0,
        };
        let at = {
            let mut state = self.state.borrow_mut();
            let at = (state.tab + 1).min(state.tabs.len());
            state.tabs.insert(at, tab);
            at
        };
        self.load(id);
        if show {
            self.show_tab(at);
        }
        self.changed();
    }

    /// Take over a tab from another window.
    pub fn adopt(&self, tab: Tab, at: usize) {
        let at = {
            let mut state = self.state.borrow_mut();
            let at = at.min(state.tabs.len());
            state.tabs.insert(at, tab);
            at
        };
        self.show_tab(at);
    }

    pub fn show_tab(&self, tab: usize) {
        self.end_typing(true);
        {
            let mut state = self.state.borrow_mut();
            state.tab = tab.min(state.tabs.len().saturating_sub(1));
            state.hover = None;
        }
        self.preview_changed();
        self.changed();
    }

    pub fn next_tab(&self, back: bool) {
        let (now, count) = {
            let state = self.state.borrow();
            (state.tab, state.tabs.len().max(1))
        };
        let step = if back { count - 1 } else { 1 };
        self.show_tab((now + step) % count);
    }

    /// Remove a tab from the window.
    pub fn take_tab(&self, tab: usize) -> Option<Tab> {
        self.end_typing(false);
        let mut state = self.state.borrow_mut();
        if tab >= state.tabs.len() {
            return None;
        }
        let taken = state.tabs.remove(tab);
        if state.tab > tab || state.tab >= state.tabs.len() {
            state.tab = state.tab.saturating_sub(1);
        }
        state.stale = true;
        state.hover = None;
        Some(taken)
    }

    pub fn close_tab(self: &Rc<Self>, tab: usize) {
        if self.state.borrow().tabs.len() <= 1 {
            return self.close();
        }
        if let Some(mut taken) = self.take_tab(tab) {
            taken.panes.iter_mut().for_each(Pane::abandon);
            let places = taken.panes.iter().map(|p| p.place.clone()).collect();
            self.state.borrow_mut().closed.push(places);
        }
        self.preview_changed();
        self.changed();
    }

    pub fn close_others(self: &Rc<Self>, tab: usize) {
        for other in (0..self.state.borrow().tabs.len()).rev() {
            if other != tab {
                self.close_tab(other);
            }
        }
    }

    pub fn duplicate_tab(&self, tab: usize) {
        let place = {
            let state = self.state.borrow();
            let Some(tab) = state.tabs.get(tab) else {
                return;
            };
            tab.panes.get(tab.active).map(|p| p.place.clone())
        };
        if let Some(place) = place {
            self.open_tab(place, true);
        }
    }

    pub fn reopen_tab(&self) {
        let places = self.state.borrow_mut().closed.pop();
        if let Some(places) = places {
            self.add_tab(places);
            let last = self.state.borrow().tabs.len() - 1;
            self.show_tab(last);
        }
    }

    pub fn toggle_panes(&self) {
        let place = self.place().unwrap_or(Place::Home);
        let two = self.state.borrow().panes().len() > 1;
        if two {
            let mut state = self.state.borrow_mut();
            let tab = state.tab;
            if let Some(tab) = state.tabs.get_mut(tab) {
                // The pane the user is in stays.
                let mut gone = tab.panes.remove(1 - tab.active.min(1));
                gone.abandon();
                tab.active = 0;
            }
        } else {
            self.show_across(place);
        }
        self.changed();
    }

    /// Show a place in the other pane, which appears if there is only one.
    pub fn show_across(&self, place: Place) {
        let pane = self.new_pane(place.clone());
        let mut id = pane.id;
        {
            let mut state = self.state.borrow_mut();
            let tab = state.tab;
            let Some(tab) = state.tabs.get_mut(tab) else {
                return;
            };
            if tab.panes.len() < 2 {
                tab.panes.push(pane);
            } else {
                let look = pane.look;
                let other = &mut tab.panes[1 - tab.active.min(1)];
                other.leave_for(place);
                other.look = look;
                id = other.id;
            }
        }
        self.load(id);
        self.changed();
    }

    pub fn other_pane(&self) {
        let active = self.state.borrow().active();
        if self.state.borrow().panes().len() > 1 {
            self.activate(1 - active.min(1));
        }
    }

    /// Make a pane the one that buttons and keys act on.
    pub fn activate(&self, pane: usize) {
        {
            let mut state = self.state.borrow_mut();
            let tab = state.tab;
            let Some(tab) = state.tabs.get_mut(tab) else {
                return;
            };
            if tab.active == pane || pane >= tab.panes.len() {
                return;
            }
            tab.active = pane;
        }
        self.preview_changed();
        self.changed();
    }

    // ---- Going places ----

    pub fn go(&self, place: Place) {
        let place = written_out(place);
        self.end_typing(false);
        let look = self.look_for(&place);
        let id = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.pane_mut() else { return };
            if pane.place == place {
                None
            } else {
                pane.leave_for(place);
                pane.look = look;
                Some(pane.id)
            }
        };
        match id {
            Some(id) => self.load(id),
            None => self.refresh(),
        }
        self.preview_changed();
        self.changed();
    }

    pub fn retrace(&self, back: bool) {
        self.end_typing(false);
        let id = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.pane_mut() else { return };
            if !pane.retrace(back) {
                return;
            }
            pane.id
        };
        let look = self.place().map(|p| self.look_for(&p));
        if let (Some(pane), Some(look)) = (self.state.borrow_mut().pane_mut(), look) {
            pane.look = look;
        }
        self.load(id);
        self.preview_changed();
        self.changed();
    }

    pub fn go_up(&self) {
        let Some(place) = self.place() else { return };
        let Some(up) = place.up() else { return };
        let from = place.title();
        self.go(up);
        // So that Enter goes back down again.
        self.want(vec![from]);
    }

    pub fn refresh(&self) {
        let id = self.state.borrow().pane().map(|p| p.id);
        if let Some(id) = id {
            self.load(id);
        }
    }

    /// Select these names in the current pane once they are there.
    pub fn want(&self, names: Vec<String>) {
        if names.is_empty() {
            return;
        }
        if let Some(pane) = self.state.borrow_mut().pane_mut() {
            pane.wanted = names;
            if pane.ready() && !pane.loading {
                pane.find_wanted();
            }
        }
        self.redraw();
    }

    pub fn select_later(&self, pane: Option<u64>, names: Vec<String>, rename: bool) {
        let Some(id) = pane else { return };
        {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id) else { return };
            pane.wanted = names;
            pane.then_rename = rename;
        }
        self.load(id);
    }

    /// Read what is in a pane's place, on another thread.
    pub fn load(&self, id: u64) {
        let run = self.app.number();
        let wish = {
            let mut state = self.state.borrow_mut();
            let seen = state.panes().iter().any(|p| p.id == id);
            let Some(pane) = state.find(id) else { return };
            pane.abandon();
            pane.run = run;
            pane.loading = true;
            pane.asked = seen.then(Instant::now);
            pane.stale = false;
            pane.problem = None;
            if pane.watch.is_none() {
                if let Some(path) = pane.place.folder() {
                    let poster = self.app.control().poster();
                    pane.watch = Watch::new(path, poster, id as usize).ok();
                }
            }
            if matches!(pane.place, Place::Search { .. }) {
                pane.held = None;
                pane.take(Vec::new());
                pane.shown.clear();
                pane.groups.clear();
            }
            workers::Wish {
                pane: id,
                run,
                place: pane.place.clone(),
                stop: pane.stop.clone(),
                pins: self.app.pins.borrow().clone(),
                recent: self.app.settings.get().files.recent,
                tagged: match pane.place {
                    Place::Tag(tag) => self.app.tags.borrow().files(tag),
                    _ => Vec::new(),
                },
            }
        };
        workers::list(&self.app.post, wish);
        // Only say "loading" if it takes long enough to wonder.
        self.window().start_timer(TIMER_LOADING, 250, 50);
    }

    pub fn listed(&self, id: u64, run: u64, entries: Vec<Entry>, last: bool) {
        let again = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id).filter(|p| p.run == run) else {
                return;
            };
            if !last && pane.ready() && pane.complete {
                // Reading again: the old list is better than half of the new.
                return;
            }
            let new = !pane.ready();
            pane.take(entries);
            pane.complete = last;
            pane.loading = !last;
            if new {
                pane.scroll = 0;
                pane.goal = 0;
            }
            last && std::mem::take(&mut pane.stale)
        };
        self.arrange(id);
        if last {
            self.landed(id);
        }
        if again {
            self.load(id);
        }
    }

    pub fn failed(&self, id: u64, run: u64, problem: String) {
        if let Some(pane) = self.state.borrow_mut().find(id).filter(|p| p.run == run) {
            pane.take(Vec::new());
            pane.shown.clear();
            pane.groups.clear();
            pane.loading = false;
            pane.problem = Some(problem);
        }
        self.changed();
    }

    pub fn found(&self, id: u64, run: u64, entries: Vec<Entry>, last: bool) {
        {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id).filter(|p| p.run == run) else {
                return;
            };
            pane.add(entries);
            pane.loading = !last;
            pane.complete = last;
        }
        self.arrange(id);
    }

    /// A pane has everything there is to show.
    fn landed(&self, id: u64) {
        let rename = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id) else { return };
            if let Some(scroll) = pane.wanted_scroll.take() {
                pane.scroll = scroll.clamp(0, pane.most_scroll());
                pane.goal = pane.scroll;
            }
            let found = pane.find_wanted();
            // Names that are not there by now never will be.
            pane.wanted.clear();
            std::mem::take(&mut pane.then_rename) && found
        };
        self.measure_folders(id);
        let current = self.state.borrow().pane().map(|p| p.id) == Some(id);
        if current {
            self.preview_changed();
            if rename {
                self.rename();
            }
        }
        self.tidy_by_itself(id);
    }

    /// Sort, filter and lay out one pane again.
    pub fn arrange(&self, id: u64) {
        let files = self.app.settings.get().files;
        let dpi = self.window().dpi();
        {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id) else { return };
            let tags = self.app.tags.borrow();
            let folder = pane.place.folder().unwrap_or_default().to_string();
            let tag = |e: &Entry| tags.of(&e.path_in(&folder));
            let name = |tag: usize| tags.name(tag).to_string();
            let facts = Facts {
                tag: &tag,
                tag_name: &name,
                now: folders::now(),
            };
            pane.arrange(&files, &facts);
            pane.lay_out(files.compact, dpi);
        }
        self.changed();
    }

    fn arrange_all(&self) {
        let ids: Vec<u64> = {
            let state = self.state.borrow();
            state
                .tabs
                .iter()
                .flat_map(|t| t.panes.iter().map(|p| p.id))
                .collect()
        };
        ids.into_iter().for_each(|id| self.arrange(id));
    }

    /// Change how the current pane shows its files, and remember it.
    pub fn look(&self, change: impl FnOnce(&mut Shown)) {
        let (id, place, look) = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.pane_mut() else { return };
            change(&mut pane.look);
            (pane.id, pane.place.clone(), pane.look)
        };
        self.arrange(id);
        if let Some(pane) = self.state.borrow_mut().pane_mut() {
            if let Some(focus) = pane.focus {
                pane.reveal(focus);
                pane.scroll = pane.goal;
            }
        }
        if let Some(folder) = place.folder() {
            if self.app.settings.get().files.remember_views {
                self.app.views.borrow_mut().set(folder, look);
                self.app.save_views();
            }
        }
    }

    pub fn select(&self, change: impl FnOnce(&mut Pane)) {
        if let Some(pane) = self.state.borrow_mut().pane_mut() {
            if pane.ready() {
                change(pane);
            }
        }
        self.selection_changed();
    }

    /// The buttons at the top depend on whether something is selected.
    pub fn selection_changed(&self) {
        self.preview_changed();
        self.changed();
    }

    // ---- What happens elsewhere ----

    /// A folder on the screen changed on the disk.
    pub fn folder_changed(&self, id: u64) {
        {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id) else { return };
            if pane.loading {
                pane.stale = true;
                return;
            }
        }
        self.load(id);
    }

    /// An operation of ours finished. Folders tell us themselves; other places
    /// have to be read again.
    pub fn files_changed(&self, changes: &[Change]) {
        let ids: Vec<u64> = {
            let state = self.state.borrow();
            let panes = state.tabs.iter().flat_map(|t| &t.panes);
            let affected = |p: &&Pane| match &p.place {
                Place::Home | Place::RecycleBin | Place::Tag(_) => true,
                Place::Network => false,
                Place::Search { root, .. } => changes
                    .iter()
                    .any(|c| is_within(&c.from, root) || is_within(&c.to, root)),
                // A network drive may not tell.
                Place::Folder(path) => changes.iter().any(|c| {
                    [&c.from, &c.to]
                        .iter()
                        .any(|f| parent(f).as_deref() == Some(path.as_str()))
                }),
                Place::Zip { .. } => false,
            };
            panes.filter(affected).map(|p| p.id).collect()
        };
        ids.into_iter().for_each(|id| self.folder_changed(id));
        self.redraw();
    }

    pub fn settings_changed(&self) {
        let theme = self.app.theme.get();
        self.window().dark_title_bar(theme.dark);
        form::refresh_all();
        let places: Vec<(u64, Place)> = {
            let state = self.state.borrow();
            let panes = state.tabs.iter().flat_map(|t| &t.panes);
            panes.map(|p| (p.id, p.place.clone())).collect()
        };
        for (id, place) in places {
            let look = self.look_for(&place);
            let home = place == Place::Home;
            if let Some(pane) = self.state.borrow_mut().find(id) {
                pane.look = look;
            }
            if home {
                self.load(id);
            } else {
                self.arrange(id);
                self.measure_folders(id);
            }
        }
        self.side_changed();
    }

    pub fn tags_changed(&self) {
        self.arrange_all();
        let ids: Vec<u64> = {
            let state = self.state.borrow();
            let panes = state.tabs.iter().flat_map(|t| &t.panes);
            let tagged = |p: &&Pane| matches!(p.place, Place::Tag(_));
            panes.filter(tagged).map(|p| p.id).collect()
        };
        ids.into_iter().for_each(|id| self.load(id));
        self.side_changed();
    }

    pub fn drives_changed(&self) {
        let ids: Vec<u64> = {
            let state = self.state.borrow();
            let panes = state.tabs.iter().flat_map(|t| &t.panes);
            panes.map(|p| p.id).collect()
        };
        for id in ids {
            let home = {
                let mut state = self.state.borrow_mut();
                state
                    .find(id)
                    .is_some_and(|p| p.place == Place::Home && p.complete)
            };
            if home {
                self.load(id);
            } else {
                self.measure_folders(id);
            }
        }
        self.side_changed();
    }

    pub fn clipboard_changed(&self) {
        self.read_clipboard();
        self.changed();
    }

    fn read_clipboard(&self) {
        let files = clipboard::read_files().filter(|f| f.cut);
        let cut = files.map(|f| f.paths).unwrap_or_default();
        let cut = cut.iter().map(|p| p.to_lowercase()).collect();
        self.state.borrow_mut().cut = cut;
    }

    // ---- Folder sizes ----

    fn measure_folders(&self, id: u64) {
        if !self.app.settings.get().files.folder_sizes {
            return;
        }
        let wanted = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id) else { return };
            let local = pane.place.folder().is_some_and(|p| self.app.is_local(p));
            if !local || !pane.ready() {
                return;
            }
            let mut wanted = Vec::new();
            for &i in &pane.shown {
                let e = &pane.entries[i];
                if !e.is_folder() || e.attributes & REPARSE != 0 {
                    continue;
                }
                let path = pane.path(e);
                match self.app.sizes.known(&path, e.modified) {
                    Some(contents) => {
                        pane.entries[i].size = contents.bytes;
                        pane.measured[i] = true;
                    }
                    None => wanted.push((path, e.modified)),
                }
            }
            (wanted, pane.stop.clone(), pane.look.by == SortBy::Size)
        };
        let (folders, stop, by_size) = wanted;
        if !folders.is_empty() {
            self.app.sizes.ask(folders, &stop);
        }
        if by_size {
            self.arrange(id);
        }
    }

    pub fn measured(&self, path: &str, contents: Contents) {
        let Some(folder) = parent(path) else { return };
        let name = crate_common::files::place::leaf(path);
        let mut again = Vec::new();
        {
            let mut state = self.state.borrow_mut();
            for pane in state.tabs.iter_mut().flat_map(|t| &mut t.panes) {
                if !pane.ready() || pane.place.folder() != Some(folder.as_str()) {
                    continue;
                }
                if let Some(i) = pane.entries.iter().position(|e| e.name == name) {
                    pane.entries[i].size = contents.bytes;
                    pane.measured[i] = true;
                    if pane.look.by == SortBy::Size {
                        again.push(pane.id);
                    }
                }
            }
            if let Some(shown) = state.preview.as_mut().filter(|s| s.path == path) {
                shown.contents = Some(contents);
            }
        }
        again.into_iter().for_each(|id| self.arrange(id));
        self.redraw();
    }

    // ---- Preview ----

    /// Something else may be selected now. Wait until the keys come to rest.
    pub fn preview_changed(&self) {
        let peek = self.state.borrow().peek;
        if self.app.preview.get() || peek {
            self.window().start_timer(TIMER_PREVIEW, 50, 10);
        } else {
            self.stop_media();
            self.state.borrow_mut().preview = None;
        }
    }

    pub fn load_preview(&self) {
        self.window().stop_timer(TIMER_PREVIEW);
        let run = self.app.number();
        // Outlives the borrow: letting go of a player takes a moment.
        let mut _gone = None;
        let (entry, path, room) = {
            let mut state = self.state.borrow_mut();
            let found = state.pane().and_then(|p| {
                let e = p.focused().filter(|_| p.marked() == 1)?;
                Some((e.clone(), p.path(e), !matches!(p.place, Place::Zip { .. })))
            });
            let Some((entry, path, real)) = found else {
                _gone = state.preview.take();
                state.stale |= state.peek;
                state.peek = false;
                drop(state);
                return self.redraw();
            };
            let same = |s: &preview::Shown| s.path == path && s.entry.modified == entry.modified;
            let sharper = state.peek;
            if state.preview.as_ref().is_some_and(same) && !sharper {
                drop(state);
                return self.sharpen_media();
            }
            let mut shown = preview::Shown::new(entry.clone(), path.clone());
            if entry.is_folder() && !entry.is_drive() {
                shown.contents = self.app.sizes.known(&path, entry.modified);
            }
            // Keep the old picture until the new one is there.
            match state.preview.take() {
                Some(old) if same(&old) => {
                    shown.content = old.content;
                    shown.player = old.player;
                }
                old => _gone = old,
            }
            shown.playable =
                real && matches!(entry.kind(), entry::Kind::Audio | entry::Kind::Video);
            if !real {
                shown.content = Some(preview::Loaded::Nothing);
            }
            state.preview = Some(shown);
            state.preview_run = run;
            if !real {
                drop(state);
                return self.redraw();
            }
            let (w, h) = if state.peek {
                state.chrome.size
            } else {
                (state.chrome.preview.width(), state.chrome.preview.height())
            };
            (entry, path, (w.max(200) as u32, h.max(200) as u32))
        };
        let local = self.app.is_local(&path);
        if entry.is_folder() && local && self.app.sizes.known(&path, entry.modified).is_none() {
            let stop = {
                let state = self.state.borrow();
                state.pane().map(|p| p.stop.clone())
            };
            if let Some(stop) = stop {
                self.app
                    .sizes
                    .ask(vec![(path.clone(), entry.modified)], &stop);
            }
        }
        workers::preview(&self.app.post, run, entry, path, room);
        self.sharpen_media();
        self.redraw();
    }

    pub fn previewed(&self, run: u64, content: &Cell<Option<Content>>) {
        let mut state = self.state.borrow_mut();
        if state.preview_run != run {
            return;
        }
        if let (Some(shown), Some(content)) = (state.preview.as_mut(), content.take()) {
            shown.content = Some(content.into());
        }
        drop(state);
        self.redraw();
    }

    pub fn toggle_peek(&self) {
        {
            let mut state = self.state.borrow_mut();
            let one = state.pane().is_some_and(|p| p.marked() == 1);
            state.peek = !state.peek && one;
        }
        if self.state.borrow().peek || self.app.preview.get() {
            self.load_preview();
        } else {
            self.stop_media();
            self.state.borrow_mut().preview = None;
        }
        self.changed();
    }

    // ---- Audio and video ----

    /// Where the controls are, if they are on show.
    fn controls(&self) -> Option<Controls> {
        let state = self.state.borrow();
        state.preview.as_ref().filter(|p| p.playable)?;
        let chrome = &state.chrome;
        let area = if state.peek {
            paint::peek_room(chrome).1
        } else if chrome.preview.width() > 0 {
            paint::preview_room(chrome)
        } else {
            return None;
        };
        Some(Controls::new(area, chrome.dpi))
    }

    pub fn media_at(&self, x: i32, y: i32) -> Option<MediaPart> {
        self.controls()?.at(x, y)
    }

    pub fn use_media(&self, part: MediaPart, x: i32) {
        match part {
            MediaPart::Screen | MediaPart::Play => self.play_or_pause(),
            MediaPart::Track => self.seek_to(x),
            MediaPart::Mute => {
                let muted = !self.app.muted.get();
                self.app.muted.set(muted);
                self.app.each(|f| {
                    f.with_player(|p| p.mute(muted));
                    f.redraw();
                });
            }
        }
    }

    fn with_player<T>(&self, act: impl FnOnce(&Player) -> T) -> Option<T> {
        let state = self.state.borrow();
        state.preview.as_ref()?.player.as_ref().map(act)
    }

    /// False if there is nothing to play.
    pub fn can_play(&self) -> bool {
        let state = self.state.borrow();
        state.preview.as_ref().is_some_and(|p| p.playable)
    }

    pub fn play_or_pause(&self) {
        let new = {
            let state = self.state.borrow();
            let shown = state.preview.as_ref().filter(|p| p.playable);
            let Some(shown) = shown else { return };
            let video = shown.entry.kind() == entry::Kind::Video;
            shown.player.is_none().then(|| (shown.path.clone(), video))
        };
        if let Some((path, video)) = new {
            match Player::open(&path, video) {
                Ok(player) => {
                    player.mute(self.app.muted.get());
                    if let Some(shown) = &mut self.state.borrow_mut().preview {
                        shown.player = Some(player);
                    }
                }
                Err(e) => {
                    self.app.log.write(&format!("could not play a file: {e}"));
                    return self.say("Windows cannot play this file");
                }
            }
        }
        self.with_player(|p| if p.playing() { p.pause() } else { p.play() });
        self.watch_media();
    }

    pub fn seek_to(&self, x: i32) {
        if let Some(controls) = self.controls() {
            self.with_player(|p| p.seek(controls.along(x)));
            self.watch_media();
        }
    }

    /// Video needs every picture, sound only a line that moves on.
    fn watch_media(&self) {
        let video = {
            let mut state = self.state.borrow_mut();
            state.settling = 20;
            let shown = state.preview.as_ref();
            shown.is_some_and(|p| p.entry.kind() == entry::Kind::Video)
        };
        let every = if video { 15 } else { 100 };
        self.window().start_timer(TIMER_MEDIA, every, 0);
        self.redraw();
    }

    fn screen_size(&self) -> Option<(u32, u32)> {
        let screen = self.controls()?.screen;
        Some((screen.width().max(1) as u32, screen.height().max(1) as u32))
    }

    pub fn media_tick(&self) {
        let room = self.screen_size();
        let state = self.with_player(|p| {
            let new = room.is_some_and(|room| p.tick(room));
            (new, p.playing(), p.seeking() && !p.failed())
        });
        let Some((new, playing, seeking)) = state else {
            return self.window().stop_timer(TIMER_MEDIA);
        };
        let left = {
            let mut state = self.state.borrow_mut();
            state.settling = match playing || seeking {
                true => 20,
                false => state.settling.saturating_sub(1),
            };
            let shown = state.preview.as_ref();
            let video = shown.is_some_and(|p| p.entry.kind() == entry::Kind::Video);
            // Between two pictures there is nothing new to draw.
            if video && playing && !new {
                return;
            }
            state.settling
        };
        if left == 0 {
            self.window().stop_timer(TIMER_MEDIA);
        }
        self.redraw();
    }

    /// The picture has more or less room than before.
    fn sharpen_media(&self) {
        if let Some(room) = self.screen_size() {
            self.with_player(|p| p.redo(room));
        }
    }

    /// Let go of the file that plays, if any.
    pub fn stop_media(&self) {
        let player = {
            let mut state = self.state.borrow_mut();
            state.preview.as_mut().and_then(|p| p.player.take())
        };
        if player.is_some() {
            drop(player);
            self.redraw();
        }
    }

    // ---- The side bar ----

    pub fn side_changed(&self) {
        self.fill_side();
        self.changed();
    }

    fn fill_side(&self) {
        let app = &self.app;
        let mut rows = Vec::new();
        let row = |title: &str, place, glyph| SideRow {
            title: title.to_string(),
            place,
            glyph,
            colour: None,
            depth: 0,
            branches: None,
            pinned: false,
            full: None,
        };
        rows.push(row("Home", Some(Place::Home), glyph::HOME));
        let open = self.state.borrow().open.clone();
        let pins = app.pins.borrow();
        if !pins.is_empty() {
            rows.push(row("Pinned", None, ""));
        }
        for pin in pins.iter() {
            let title = crate_common::files::place::leaf(pin);
            rows.push(SideRow {
                pinned: true,
                ..row(title, Some(Place::Folder(pin.clone())), glyph::FOLDER)
            });
        }
        rows.push(row("Drives", None, ""));
        for drive in app.drives.borrow().iter() {
            let Some(path) = drive.path.as_deref() else {
                continue;
            };
            let full = match drive.extra.as_deref() {
                Some(Extra::Drive { free, total, .. }) if *total > 0 => {
                    Some(1.0 - *free as f32 / *total as f32)
                }
                _ => None,
            };
            let is_open = open.iter().any(|o| o == path);
            rows.push(SideRow {
                branches: Some(is_open),
                full,
                ..row(&drive.name, Some(Place::Folder(path.into())), glyph::DRIVE)
            });
            if is_open {
                self.fill_branches(&mut rows, path, 1, &open);
            }
        }
        let tags = app.tags.borrow();
        let used: Vec<usize> = (0..entry_tags()).filter(|t| tags.is_used(*t)).collect();
        if !used.is_empty() {
            rows.push(row("Tags", None, ""));
        }
        for tag in used {
            rows.push(SideRow {
                colour: Some(tag_colour(tag)),
                ..row(tags.name(tag), Some(Place::Tag(tag)), glyph::TAG)
            });
        }
        rows.push(row("", None, ""));
        rows.push(row("Network", Some(Place::Network), glyph::NETWORK));
        rows.push(row("Recycle Bin", Some(Place::RecycleBin), glyph::DELETE));
        self.state.borrow_mut().side_rows = rows;
    }

    fn fill_branches(&self, rows: &mut Vec<SideRow>, path: &str, depth: i32, open: &[String]) {
        let names = self
            .app
            .branches
            .borrow()
            .get(&path.to_lowercase())
            .cloned();
        for name in names.unwrap_or_default() {
            let inner = entry::join(path, &name);
            let is_open = open.contains(&inner);
            rows.push(SideRow {
                title: name,
                place: Some(Place::Folder(inner.clone())),
                glyph: glyph::FOLDER,
                colour: None,
                depth,
                branches: Some(is_open),
                pinned: false,
                full: None,
            });
            if is_open {
                self.fill_branches(rows, &inner, depth + 1, open);
            }
        }
    }

    /// Show or hide the folders inside a folder of the tree.
    pub fn unfold(&self, row: usize) {
        let path = {
            let mut state = self.state.borrow_mut();
            let place = state.side_rows.get(row).and_then(|r| r.place.clone());
            let Some(Place::Folder(path)) = place else {
                return;
            };
            if let Some(at) = state.open.iter().position(|o| *o == path) {
                state.open.remove(at);
                None
            } else {
                state.open.push(path.clone());
                Some(path)
            }
        };
        if let Some(path) = path {
            workers::branches(&self.app.post, path);
        }
        self.side_changed();
    }

    // ---- Typing ----

    pub fn edit_address(&self) {
        self.end_typing(true);
        let text = match self.place() {
            Some(Place::Folder(path)) => path,
            Some(Place::Zip { file, .. }) => file,
            Some(Place::Search { root, .. }) => root,
            _ => String::new(),
        };
        self.begin_typing(Typing::Address, &text);
    }

    pub fn edit_search(&self) {
        self.end_typing(true);
        let text = {
            let state = self.state.borrow();
            match state.pane() {
                Some(p) => match &p.place {
                    Place::Search { query, .. } if p.filter.is_empty() => query.clone(),
                    _ => p.filter.clone(),
                },
                None => String::new(),
            }
        };
        self.begin_typing(Typing::Search, &text);
    }

    fn begin_typing(&self, what: Typing, text: &str) {
        let mut field = TextField::new(text);
        field.select_all();
        self.state.borrow_mut().edit = Some(Edit {
            what,
            field,
            words: Cell::default(),
            selecting: false,
        });
        self.changed();
    }

    /// Rename in place, or open the window for renaming many files.
    pub fn rename(&self) {
        if !self.can(&crate::command::Command::Rename) {
            return;
        }
        let files = self.app.settings.get().files;
        let many = self.state.borrow().pane().is_some_and(|p| p.marked() > 1);
        if many {
            if let Some(me) = self.me.upgrade() {
                crate::sheets::rename_many(&me);
            }
            return;
        }
        let found = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.pane_mut() else { return };
            let at = (0..pane.shown.len()).find(|&at| pane.is_marked(at));
            let Some(at) = at else { return };
            pane.focus = Some(at);
            pane.reveal(at);
            pane.scroll = pane.goal;
            pane.entry(at).map(|e| (pane.id, pane.path(e), e.clone()))
        };
        let Some((pane, path, e)) = found else { return };
        // The whole name, or without an ending that must stay as it is.
        let ending = entry::extension(&e.name);
        let hidden = !e.is_folder() && !ending.is_empty();
        let fixed = hidden && !(files.extensions && files.edit_extensions);
        let (text, ending) = if fixed {
            (entry::stem(&e.name).to_string(), format!(".{ending}"))
        } else {
            (e.name.clone(), String::new())
        };
        self.begin_typing(Typing::Rename { pane, path, ending }, &text);
        if let Some(edit) = &mut self.state.borrow_mut().edit {
            if e.is_folder() || fixed {
                edit.field.select_all();
            } else {
                edit.field.select_stem();
            }
        }
    }

    /// Stop typing. A new file name counts if `keep` is set.
    pub fn end_typing(&self, keep: bool) {
        let edit = self.state.borrow_mut().edit.take();
        let Some(edit) = edit else { return };
        if keep {
            if let Typing::Rename { pane, path, ending } = edit.what {
                self.give_name(
                    pane,
                    &path,
                    &(edit.field.text().trim().to_string() + &ending),
                );
            }
        }
        self.changed();
    }

    fn give_name(&self, pane: u64, path: &str, name: &str) {
        let old = crate_common::files::place::leaf(path);
        if name == old || name.is_empty() {
            return;
        }
        if let Some(problem) = entry::name_problem(name) {
            return self.say(problem);
        }
        let taken = {
            let mut state = self.state.borrow_mut();
            let entries = state.find(pane).map(|p| &p.entries);
            entries.is_some_and(|all| {
                all.iter()
                    .any(|e| e.name.eq_ignore_ascii_case(name) && e.name != old)
            })
        };
        if taken {
            return self.say("There is already a file with this name here");
        }
        let operation = Operation::Rename {
            file: path.to_string(),
            name: name.to_string(),
        };
        let after = After {
            pane: Some(pane),
            select: true,
            ..After::default()
        };
        self.app.work(Work::Files(operation), after);
    }

    // ---- Sorting files by rules ----

    /// Apply the rules of a folder that wants that by itself.
    fn tidy_by_itself(&self, id: u64) {
        let work = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.find(id) else { return };
            let Some(folder) = pane.place.folder() else {
                return;
            };
            let tidies = self.app.tidies.borrow();
            let same = |t: &&crate_common::files::rules::Tidy| {
                t.automatic && t.folder.eq_ignore_ascii_case(folder)
            };
            let Some(tidy) = tidies.iter().find(same) else {
                return;
            };
            tidy_moves(tidy, &pane.entries)
        };
        if !work.is_empty() {
            let moved = work.len();
            self.app
                .work(Work::Files(Operation::Put(work)), After::default());
            self.say(&format!("Sorted {moved} files by the rules of this folder"));
        }
    }

    // ---- Layout ----

    /// Bring the layout up to date with the window and its contents.
    pub fn lay_out(&self) {
        let window = self.window();
        let (size, dpi) = (window.client_size(), window.dpi());
        {
            let state = self.state.borrow();
            let fits = state.chrome.size == size && state.chrome.dpi == dpi;
            if fits && !state.stale {
                return;
            }
        }
        let title = self.title_of(None);
        let compact = self.app.settings.get().files.compact;
        let chrome = {
            let state = self.state.borrow();
            let Some(pane) = state.pane() else { return };
            let text = |t: &str| {
                let size = self.app.factory.measure(t, Font::Normal, dpi);
                size.map_or(0, |s| s.0)
            };
            let filtering = !pane.filter.is_empty() || matches!(pane.place, Place::Search { .. });
            Chrome::new(&Wish {
                size,
                dpi,
                tabs: state.tabs.len(),
                tab: state.tab,
                place: &pane.place,
                place_title: title.clone(),
                filtering,
                side: self.app.side.get(),
                preview: self.app.preview.get().then(|| self.app.preview_width.get()),
                two_panes: state.panes().len() > 1,
                enabled: &|c| self.can(c),
                measure: &text,
            })
        };
        let px = |v| scale(v, dpi);
        let mut state = self.state.borrow_mut();
        let middle = chrome.middle;
        state.chrome = chrome;
        state.stale = false;
        let split = middle.left + (middle.width() as f32 * state.split) as i32;
        let two = state.panes().len() > 1;
        for (i, pane) in state.panes_mut().iter_mut().enumerate() {
            let mut area = middle;
            if two {
                if i == 0 {
                    area.right = split - px(1);
                } else {
                    area.left = split + px(1);
                }
            }
            pane.strip = Rect {
                bottom: area.top + if two { px(30) } else { 0 },
                ..area
            };
            let details = pane.view() == crate_common::files::views::View::Details;
            pane.head = Rect {
                top: pane.strip.bottom,
                bottom: pane.strip.bottom + if details { px(30) } else { 0 },
                ..area
            };
            pane.list = Rect {
                top: pane.head.bottom,
                ..area
            };
            pane.lay_out(compact, dpi);
        }
        let most = px(crate::chrome::SIDE_ROW) * state.side_rows.len() as i32 + px(16);
        let most = (most - state.chrome.side.height()).max(0);
        state.side_scroll = state.side_scroll.clamp(0, most);
        drop(state);
        window.set_title(&format!("{title} - Crate Files"));
    }

    /// What to call a place. `None` is the current one.
    pub fn title_of(&self, place: Option<&Place>) -> String {
        let place = match place {
            Some(place) => place.clone(),
            None => self.place().unwrap_or(Place::Home),
        };
        match &place {
            Place::Tag(tag) => self.app.tags.borrow().name(*tag).to_string(),
            Place::Folder(path) if path.len() == 3 => {
                let drives = self.app.drives.borrow();
                let drive = drives.iter().find(|d| d.path.as_deref() == Some(path));
                drive.map_or_else(|| place.title(), |d| d.name.clone())
            }
            _ => place.title(),
        }
    }
}

pub fn entry_tags() -> usize {
    crate_common::files::tags::COLOURS.len()
}

pub fn tag_colour(tag: usize) -> Colour {
    Colour(crate_common::files::tags::COLOURS[tag % entry_tags()], 1.0)
}

/// Where the rules of a folder would put its files: from and to.
pub fn tidy_moves(
    tidy: &crate_common::files::rules::Tidy,
    entries: &[Entry],
) -> Vec<(String, String)> {
    let mut taken = std::collections::HashSet::new();
    let mut moves = Vec::new();
    for (i, rule) in tidy.plan(entries, folders::now()) {
        let into = &tidy.rules[rule].into;
        let into = match crate_common::files::place::tidy(into) {
            Some(full) => full,
            None => entry::join(&tidy.folder, into),
        };
        let name = entry::free_name(&entries[i].name, false, |n| {
            let path = entry::join(&into, n);
            taken.contains(&path.to_lowercase()) || std::path::Path::new(&path).exists()
        });
        let to = entry::join(&into, &name);
        taken.insert(to.to_lowercase());
        moves.push((entries[i].path_in(&tidy.folder), to));
    }
    moves
}
