//! Mouse and keyboard.

use std::rc::Rc;
use std::time::Instant;

use crate_common::files::flow::Step;
use crate_common::files::place::{is_server, Place};
use crate_common::files::views::View;
use crate_common::layout::{scale, Rect};
use crate_ui::typing::{self, Typed};
use crate_win::dragdrop;
use crate_win::window::{self, Handler, Key, Message, Pointer, Window, Zone};

use crate::chrome::{columns, Hit, MediaPart, SIDE_ROW};
use crate::command::Command;
use crate::frame::*;
use crate::paint;

/// How far the mouse moves before a press becomes a drag.
const DRAG: i32 = 5;
const WM_SIZE: u32 = 0x0005;

impl Frame {
    /// What is at a point.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let state = self.state.borrow();
        let dpi = state.chrome.dpi;
        let px = |v| scale(v, dpi);
        let c = &state.chrome;
        if let Some(part) = c.part(x, y) {
            return Some(part.hit.clone());
        }
        let near = |edge: i32| (x - edge).abs() <= px(3) && y >= c.side.top && y < c.side.bottom;
        if c.side.width() > 0 && near(c.side.right) {
            return Some(Hit::SideEdge);
        }
        if c.preview.width() > 0 && near(c.preview.left) {
            return Some(Hit::PreviewEdge);
        }
        if c.side.contains(x, y) {
            let row = (y - c.side.top - px(8) + state.side_scroll) / px(SIDE_ROW);
            let found = state.side_rows.get(row.max(0) as usize);
            return Some(match found {
                Some(r) if r.place.is_some() && y >= c.side.top + px(8) - state.side_scroll => {
                    let arrow = c.side.left + px(6 + 12 * r.depth);
                    if r.branches.is_some() && x < arrow + px(20) {
                        Hit::SideArrow(row as usize)
                    } else {
                        Hit::Side(row as usize)
                    }
                }
                _ => Hit::SideBlank,
            });
        }
        if c.preview.contains(x, y) {
            drop(state);
            return Some(self.media_at(x, y).map_or(Hit::Preview, Hit::Media));
        }
        let panes = state.panes();
        if panes.len() > 1 && near(panes[1].list.left - px(1)) {
            return Some(Hit::Split);
        }
        for (i, pane) in panes.iter().enumerate() {
            if pane.strip.contains(x, y) {
                return Some(Hit::Strip(i));
            }
            if pane.head.contains(x, y) {
                let wanted = paint::wanted_columns(&self.app, pane);
                let all = columns(pane.head.width(), dpi, &wanted, 0);
                let at = x - pane.head.left;
                // The left edge of a column makes it wider or narrower.
                if let Some(c) = all.iter().skip(1).find(|c| (at - c.1).abs() <= px(4)) {
                    return Some(Hit::ColumnEdge(i, c.0));
                }
                let column = all.iter().find(|c| (c.1..c.2).contains(&at));
                return Some(column.map_or(Hit::Blank(i), |c| Hit::Column(i, c.0)));
            }
            if pane.list.contains(x, y) {
                if x > pane.list.right - px(14) && pane.most_scroll() > 0 {
                    return Some(Hit::Bar(i));
                }
                let Some(at) = pane.at(x, y, dpi) else {
                    return Some(Hit::Blank(i));
                };
                let Some(area) = pane.area(at, dpi) else {
                    return Some(Hit::Blank(i));
                };
                if self.app.settings.get().files.checkboxes {
                    let check = paint::check_area(area, pane.view(), dpi);
                    if check.inset(-px(5)).contains(x, y) {
                        return Some(Hit::Check(i, at));
                    }
                }
                return Some(Hit::Item(i, at));
            }
        }
        None
    }

    fn pointer_for(&self, hit: &Option<Hit>) -> Pointer {
        let typing = self.state.borrow().edit.is_some();
        match hit {
            Some(Hit::SideEdge | Hit::PreviewEdge | Hit::Split | Hit::ColumnEdge(..)) => {
                Pointer::Resize
            }
            Some(Hit::Search) => Pointer::Text,
            Some(Hit::Address) if typing => Pointer::Text,
            _ => Pointer::Arrow,
        }
    }

    // ---- Mouse ----

    fn moved(self: &Rc<Self>, x: i32, y: i32) {
        let press = self.state.borrow().press.clone();
        if let Some(press) = press {
            return self.dragged(press, x, y);
        }
        let selecting = {
            let state = self.state.borrow();
            state
                .edit
                .as_ref()
                .filter(|e| e.selecting)
                .map(|e| e.words.get())
        };
        if let Some(words) = selecting {
            return self.place_cursor(words, x, true);
        }
        let peek = self.state.borrow().peek;
        let hit = if peek {
            self.media_at(x, y).map(Hit::Media)
        } else {
            self.hit(x, y)
        };
        window::set_pointer(self.pointer_for(&hit));
        let changed = {
            let mut state = self.state.borrow_mut();
            let changed = state.hover != hit;
            state.hover = hit;
            changed
        };
        if changed {
            self.redraw();
        }
    }

    fn place_cursor(&self, words: Rect, x: i32, select: bool) {
        let dpi = self.window().dpi();
        if let Some(edit) = &mut self.state.borrow_mut().edit {
            let at = typing::place_at(&self.app.factory, &edit.field, words, x, dpi);
            edit.field.place(at, select);
        }
        self.redraw();
    }

    fn press(&self, press: Press) {
        self.state.borrow_mut().press = Some(press);
        self.window().capture_mouse();
        self.redraw();
    }

    fn media_down(&self, part: MediaPart, x: i32) {
        self.use_media(part, x);
        if part == MediaPart::Track {
            self.press(Press::Seek);
        }
    }

    fn left_down(self: &Rc<Self>, x: i32, y: i32, double: bool) {
        if self.state.borrow().peek {
            return match self.media_at(x, y) {
                Some(part) => self.media_down(part, x),
                None => self.toggle_peek(),
            };
        }
        let words = {
            let state = self.state.borrow();
            state.edit.as_ref().map(|e| e.words.get())
        };
        if let Some(words) = words {
            if words.inset(-4).contains(x, y) {
                if let Some(edit) = &mut self.state.borrow_mut().edit {
                    edit.selecting = true;
                    if double {
                        edit.field.select_all();
                    }
                }
                self.window().capture_mouse();
                if !double {
                    self.place_cursor(words, x, false);
                }
                return;
            }
            self.end_typing(true);
        }
        let (ctrl, shift) = (window::ctrl_held(), window::shift_held());
        let Some(hit) = self.hit(x, y) else { return };
        match hit {
            Hit::Tab(tab) => {
                self.show_tab(tab);
                self.press(Press::Tab {
                    tab,
                    start: (x, y),
                    moved: false,
                });
            }
            Hit::Address => self.edit_address(),
            Hit::Search => {
                self.edit_search();
                let words = self.state.borrow().edit.as_ref().map(|e| e.words.get());
                if let Some(words) = words.filter(|w| w.width() > 0) {
                    self.place_cursor(words, x, false);
                }
            }
            Hit::SideArrow(row) => self.unfold(row),
            Hit::Side(row) => self.press(Press::Side { row, start: (x, y) }),
            Hit::Media(part) => self.media_down(part, x),
            Hit::SideEdge => self.press(Press::SideEdge),
            Hit::PreviewEdge => self.press(Press::PreviewEdge),
            Hit::Split => self.press(Press::Split),
            Hit::ColumnEdge(pane, by) => {
                let right = {
                    let state = self.state.borrow();
                    let Some(p) = state.panes().get(pane) else {
                        return;
                    };
                    let wanted = paint::wanted_columns(&self.app, p);
                    let all = columns(p.head.width(), state.chrome.dpi, &wanted, 0);
                    let column = all.iter().find(|c| c.0 == by);
                    column.map_or(0, |c| c.2 + p.head.left)
                };
                self.press(Press::Column { by, right });
            }
            Hit::Strip(pane) => self.activate(pane),
            Hit::Bar(pane) => {
                let grab = {
                    let state = self.state.borrow();
                    let Some(p) = state.panes().get(pane) else {
                        return;
                    };
                    let thumb = paint::thumb(p, state.chrome.dpi);
                    if thumb.contains(thumb.left, y) {
                        y - thumb.top
                    } else {
                        thumb.height() / 2
                    }
                };
                self.press(Press::Bar { pane, grab });
                self.drag_bar(pane, grab, y);
            }
            Hit::Check(pane, at) => {
                self.activate(pane);
                self.select(|p| p.toggle(at));
            }
            Hit::Item(pane, at) => {
                self.activate(pane);
                if double && !ctrl && !shift {
                    self.select(|p| p.select(at));
                    self.open_selected();
                    return;
                }
                let marked = {
                    let state = self.state.borrow();
                    state.pane().is_some_and(|p| p.is_marked(at))
                };
                match (ctrl, shift) {
                    (true, false) => self.select(|p| p.toggle(at)),
                    (add, true) => self.select(|p| p.select_to(at, add)),
                    _ if !marked => self.select(|p| p.select(at)),
                    _ => {}
                }
                let single = self.app.settings.get().files.single_click;
                self.press(Press::Item {
                    start: (x, y),
                    only: (marked && !ctrl && !shift).then_some(at),
                    open: single && !ctrl && !shift,
                });
            }
            Hit::Blank(pane) => {
                self.activate(pane);
                if !ctrl && !shift {
                    self.select(|p| p.select_none());
                }
                let state = self.state.borrow();
                let Some(p) = state.panes().get(pane) else {
                    return;
                };
                let at = (x - p.list.left, y - p.list.top + p.scroll);
                let before = p.marks();
                drop(state);
                self.press(Press::Band {
                    pane,
                    start: at,
                    now: at,
                    before,
                });
            }
            hit => self.press(Press::Part(hit)),
        }
    }

    fn dragged(self: &Rc<Self>, press: Press, x: i32, y: i32) {
        let dpi = self.window().dpi();
        let px = |v| scale(v, dpi);
        let far =
            |start: (i32, i32)| (x - start.0).abs() > px(DRAG) || (y - start.1).abs() > px(DRAG);
        let logical = |v: i32| v * 96 / dpi as i32;
        match press {
            Press::Tab { tab, start, moved } => self.drag_tab(tab, start, moved, x, y),
            Press::Item { start, .. } if far(start) => {
                let place = self.place();
                let files = match place {
                    // What is in an archive is not a file yet, and what is in
                    // the bin has a name nobody would recognise.
                    Some(Place::Zip { .. } | Place::RecycleBin) | None => Vec::new(),
                    _ => self.selected_paths(),
                };
                self.release();
                if !files.is_empty() {
                    self.report(dragdrop::drag_out(&files));
                    self.state.borrow_mut().drop_at = None;
                    self.redraw();
                }
            }
            Press::Side { row, start } if far(start) => {
                let path = {
                    let state = self.state.borrow();
                    let place = state.side_rows.get(row).and_then(|r| r.place.clone());
                    place.and_then(|p| p.folder().map(str::to_string))
                };
                self.release();
                if let Some(path) = path {
                    self.report(dragdrop::drag_out(&[path]));
                    self.state.borrow_mut().drop_at = None;
                    self.redraw();
                }
            }
            Press::Band { .. } => {
                self.window().start_timer(TIMER_BAND, 16, 0);
                self.drag_band(x, y);
            }
            Press::Bar { pane, grab } => self.drag_bar(pane, grab, y),
            Press::SideEdge => {
                let wide = logical(x);
                // Pulled nearly shut means shut.
                self.app
                    .side
                    .set(if wide < 110 { 0 } else { wide.min(600) });
                self.changed();
            }
            Press::PreviewEdge => {
                let wide = logical(self.window().client_size().0 - x);
                self.app.preview_width.set(wide.clamp(160, 1200));
                self.changed();
            }
            Press::Seek => self.seek_to(x),
            Press::Split => {
                let mut state = self.state.borrow_mut();
                let middle = state.chrome.middle;
                let share = (x - middle.left) as f32 / middle.width().max(1) as f32;
                state.split = share.clamp(0.2, 0.8);
                drop(state);
                self.changed();
            }
            Press::Column { by, right } => {
                let wide = logical(right - x).clamp(50, 800);
                for column in self.app.columns.borrow_mut().iter_mut() {
                    if column.0 == by {
                        column.1 = wide;
                    }
                }
                self.redraw();
            }
            _ => {}
        }
    }

    fn drag_tab(self: &Rc<Self>, tab: usize, start: (i32, i32), moved: bool, x: i32, y: i32) {
        let dpi = self.window().dpi();
        let px = |v| scale(v, dpi);
        let (count, areas) = {
            let state = self.state.borrow();
            let areas: Vec<Rect> = state
                .chrome
                .parts
                .iter()
                .filter(|p| matches!(p.hit, Hit::Tab(_)))
                .map(|p| p.area)
                .collect();
            (state.tabs.len(), areas)
        };
        let away = y < -px(24) || y > px(crate::chrome::TITLE + 24);
        let far = (x - start.0).abs() > px(DRAG) || (y - start.1).abs() > px(DRAG);
        if count == 1 && far {
            // The only tab: move the whole window instead.
            self.release();
            self.window().drag_with_mouse();
            return self.dropped_window();
        }
        if away {
            return self.tear_off(tab, start, x);
        }
        // Change places with a neighbour once half way across it.
        let over = areas.iter().position(|a| x >= a.left && x < a.right);
        if let Some(over) = over.filter(|o| *o != tab && (moved || far)) {
            {
                let mut state = self.state.borrow_mut();
                let taken = state.tabs.remove(tab);
                state.tabs.insert(over, taken);
                state.tab = over;
                state.press = Some(Press::Tab {
                    tab: over,
                    start,
                    moved: true,
                });
            }
            self.changed();
        }
    }

    /// Pull a tab out into a window of its own, which then follows the mouse.
    fn tear_off(self: &Rc<Self>, tab: usize, start: (i32, i32), _x: i32) {
        self.release();
        let area = self.window().normal_area();
        let mouse = window::cursor();
        let dpi = self.window().dpi();
        let left = mouse.0 - scale(60, dpi).min(start.0.max(1));
        let top = mouse.1 - scale(20, dpi);
        let place = Rect {
            left,
            top,
            right: left + area.width(),
            bottom: top + area.height(),
        };
        let Some(taken) = self.take_tab(tab) else {
            return;
        };
        self.preview_changed();
        self.changed();
        match self.app.open_window(Vec::new(), Some(place)) {
            Some(new) => {
                new.adopt(taken, 0);
                new.lay_out();
                new.window().drag_with_mouse();
                new.dropped_window();
            }
            None => self.adopt(taken, tab),
        }
    }

    /// A window with one tab was let go. Over the tabs of another window it
    /// becomes a tab there.
    fn dropped_window(self: &Rc<Self>) {
        let (x, y) = window::cursor();
        let others = self.app.frames.borrow().clone();
        for other in others.iter().filter(|f| !Rc::ptr_eq(f, self)) {
            let window = other.window();
            let (x, y) = window.to_client(x, y);
            let title = other.state.borrow().chrome.title;
            if !title.contains(x, y) || !window.is_visible() {
                continue;
            }
            let at = {
                let state = other.state.borrow();
                let tabs = state.chrome.parts.iter();
                let before = |p: &&crate::chrome::Part| {
                    matches!(p.hit, Hit::Tab(_)) && (p.area.left + p.area.right) / 2 < x
                };
                tabs.filter(before).count()
            };
            if let Some(tab) = self.take_tab(0) {
                other.adopt(tab, at);
                self.vanish();
                window.bring_forward();
            }
            return;
        }
        self.changed();
    }

    fn drag_bar(&self, pane: usize, grab: i32, y: i32) {
        {
            let mut state = self.state.borrow_mut();
            let dpi = state.chrome.dpi;
            let Some(p) = state.panes_mut().get_mut(pane) else {
                return;
            };
            let thumb = paint::thumb(p, dpi);
            let room = (p.list.height() - thumb.height()).max(1);
            let at = (y - grab - p.list.top).clamp(0, room);
            let goal = i64::from(at) * i64::from(p.most_scroll()) / i64::from(room);
            p.goal = goal as i32;
            p.scroll = p.goal;
        }
        self.redraw();
    }

    fn drag_band(&self, x: i32, y: i32) {
        {
            let mut guard = self.state.borrow_mut();
            let state = &mut *guard;
            let dpi = state.chrome.dpi;
            let Some(Press::Band {
                pane,
                start,
                now,
                before,
            }) = &mut state.press
            else {
                return;
            };
            let tab = state.tab;
            let Some(p) = state.tabs.get_mut(tab).and_then(|t| t.panes.get_mut(*pane)) else {
                return;
            };
            // Beyond the edge the list scrolls, faster the further out.
            let over = (y - p.list.bottom).max(0) + (y - p.list.top).min(0);
            if over != 0 {
                p.goal = (p.goal + over / 3).clamp(0, p.most_scroll());
                p.scroll = p.goal;
            }
            let y = y.clamp(p.list.top, p.list.bottom);
            *now = (x - p.list.left, y - p.list.top + p.scroll);
            let margin = p.margin(dpi);
            let band = Rect {
                left: start.0.min(now.0) - margin,
                top: start.1.min(now.1),
                right: start.0.max(now.0) - margin,
                bottom: start.1.max(now.1),
            };
            let items = p.flow.within(band);
            p.select_band(before, &items);
        }
        self.redraw();
    }

    fn release(&self) -> Option<Press> {
        let press = self.state.borrow_mut().press.take();
        self.window().stop_timer(TIMER_BAND);
        if press.is_some() {
            self.window().release_mouse();
        }
        press
    }

    fn left_up(self: &Rc<Self>, x: i32, y: i32) {
        if let Some(edit) = &mut self.state.borrow_mut().edit {
            if std::mem::take(&mut edit.selecting) {
                self.window().release_mouse();
                return;
            }
        }
        match self.release() {
            Some(Press::Part(hit)) if self.hit(x, y).as_ref() == Some(&hit) => self.click(hit),
            Some(Press::Side { row, .. }) => {
                let place = {
                    let state = self.state.borrow();
                    state.side_rows.get(row).and_then(|r| r.place.clone())
                };
                if let Some(place) = place {
                    if window::ctrl_held() {
                        self.open_tab(place, false);
                    } else {
                        self.go(place);
                    }
                }
            }
            Some(Press::Item { only, open, .. }) => {
                if let Some(at) = only {
                    self.select(|p| p.select(at));
                }
                if open {
                    self.open_selected();
                }
            }
            Some(Press::Band { .. }) => self.selection_changed(),
            _ => {}
        }
        self.redraw();
    }

    fn click(self: &Rc<Self>, hit: Hit) {
        match hit {
            Hit::TabClose(tab) => self.close_tab(tab),
            Hit::Minimise => self.window().minimise(),
            Hit::Maximise => self.window().toggle_maximised(),
            Hit::Close => self.close(),
            Hit::Button(command) if self.can(&command) => self.act(command),
            Hit::Crumb(place) => {
                if window::ctrl_held() {
                    self.open_tab(place, false);
                } else if self.place().as_ref() == Some(&place) {
                    // The last step is where we are. A click means to edit.
                    self.edit_address();
                } else {
                    self.go(place);
                }
            }
            Hit::SearchClear => self.clear_search(),
            Hit::Column(pane, by) => {
                self.activate(pane);
                self.act(Command::Sort(by));
            }
            _ => {}
        }
    }

    pub fn clear_search(&self) {
        self.end_typing(false);
        let up = match self.place() {
            Some(place @ Place::Search { .. }) => place.up(),
            _ => None,
        };
        if let Some(up) = up {
            return self.go(up);
        }
        self.filter_by("");
    }

    fn filter_by(&self, text: &str) {
        let id = {
            let mut state = self.state.borrow_mut();
            let Some(pane) = state.pane_mut() else { return };
            pane.filter = text.to_string();
            pane.goal = 0;
            pane.scroll = 0;
            pane.id
        };
        self.arrange(id);
    }

    fn middle_click(self: &Rc<Self>, x: i32, y: i32) {
        match self.hit(x, y) {
            Some(Hit::Tab(tab) | Hit::TabClose(tab)) => self.close_tab(tab),
            Some(Hit::Side(row)) => {
                let place = {
                    let state = self.state.borrow();
                    state.side_rows.get(row).and_then(|r| r.place.clone())
                };
                if let Some(place) = place {
                    self.open_tab(place, false);
                }
            }
            Some(Hit::Crumb(place)) => self.open_tab(place, false),
            Some(Hit::Item(pane, at)) => {
                self.activate(pane);
                self.select(|p| p.select(at));
                self.act(Command::OpenInTab);
            }
            _ => {}
        }
    }

    fn right_click(self: &Rc<Self>, x: i32, y: i32) {
        self.end_typing(true);
        if self.state.borrow().peek {
            return;
        }
        match self.hit(x, y) {
            Some(Hit::Tab(tab) | Hit::TabClose(tab)) => self.tab_menu(tab),
            Some(Hit::Side(row) | Hit::SideArrow(row)) => self.side_menu(row),
            Some(Hit::Column(..) | Hit::ColumnEdge(..)) => self.column_menu(),
            Some(Hit::Address | Hit::Crumb(_)) => self.address_menu(),
            Some(Hit::Item(pane, at) | Hit::Check(pane, at)) => {
                self.activate(pane);
                let marked = {
                    let state = self.state.borrow();
                    state.pane().is_some_and(|p| p.is_marked(at))
                };
                if !marked {
                    self.select(|p| p.select(at));
                }
                self.lay_out();
                self.item_menu(None);
            }
            Some(Hit::Blank(pane)) => {
                self.activate(pane);
                self.select(|p| p.select_none());
                self.lay_out();
                self.blank_menu();
            }
            _ => {}
        }
    }

    fn wheel(&self, delta: i32, x: i32, y: i32) {
        let dpi = self.window().dpi();
        let px = |v| scale(v, dpi);
        let hit = self.hit(x, y);
        let by = -delta * px(96) / 120;
        {
            let mut state = self.state.borrow_mut();
            if state.peek || matches!(hit, Some(Hit::Preview | Hit::Media(_))) {
                let room = if state.peek {
                    state.chrome.size.1 - px(120)
                } else {
                    paint::preview_room(&state.chrome).height()
                };
                if let Some(shown) = &state.preview {
                    shown.scroll_by(by, room);
                }
                drop(state);
                return self.redraw();
            }
            if state.chrome.side.contains(x, y) {
                state.side_scroll += by;
                state.stale = true;
                drop(state);
                return self.redraw();
            }
        }
        if window::ctrl_held() {
            return self.look(|look| look.view = look.view.zoom(delta > 0));
        }
        let mut state = self.state.borrow_mut();
        let over = state
            .panes()
            .iter()
            .position(|p| p.list.contains(x, y) || p.head.contains(x, y));
        let pane = over.unwrap_or(state.active());
        if let Some(p) = state.panes_mut().get_mut(pane) {
            p.scroll_by(by);
        }
        drop(state);
        self.redraw();
    }

    // ---- Keyboard ----

    fn typing_key(self: &Rc<Self>, key: Key, ctrl: bool, shift: bool) -> Option<isize> {
        let what = self.state.borrow().edit.as_ref().map(|e| e.what.clone())?;
        match key {
            Key::Escape => {
                if what == Typing::Search {
                    self.clear_search();
                }
                self.end_typing(false);
                return Some(0);
            }
            Key::Enter => {
                self.finish_typing(what);
                return Some(0);
            }
            Key::Tab => {
                self.end_typing(true);
                if matches!(what, Typing::Rename { .. }) {
                    // On to the next name, as in Explorer.
                    let next = {
                        let state = self.state.borrow();
                        state.pane().and_then(|p| {
                            let at = p.focus?;
                            let next = if shift { at.checked_sub(1)? } else { at + 1 };
                            (next < p.shown.len()).then_some(next)
                        })
                    };
                    if let Some(next) = next {
                        self.select(|p| p.select(next));
                        self.rename();
                    }
                }
                return Some(0);
            }
            Key::Down if what == Typing::Search => {
                // Into the results.
                self.end_typing(true);
                self.select(|p| {
                    if !p.shown.is_empty() {
                        p.select(0);
                    }
                });
                return Some(0);
            }
            _ => {}
        }
        let window = self.window();
        // The clipboard may send messages here, so no borrow meanwhile.
        let mut field = self.state.borrow().edit.as_ref()?.field.clone();
        let typed = typing::key(&window, &mut field, key, ctrl, shift);
        if typed == Typed::Nothing {
            return None;
        }
        if let Some(edit) = &mut self.state.borrow_mut().edit {
            edit.field = field;
        }
        if typed == Typed::Changed {
            self.typed_text();
        }
        self.redraw();
        Some(0)
    }

    /// The text in the current field changed.
    fn typed_text(&self) {
        let text = {
            let state = self.state.borrow();
            match &state.edit {
                Some(e) if e.what == Typing::Search => Some(e.field.text()),
                _ => None,
            }
        };
        let search = matches!(self.place(), Some(Place::Search { .. }));
        if let Some(text) = text.filter(|_| !search) {
            self.filter_by(&text);
        }
    }

    fn finish_typing(self: &Rc<Self>, what: Typing) {
        let text = {
            let state = self.state.borrow();
            state
                .edit
                .as_ref()
                .map(|e| e.field.text())
                .unwrap_or_default()
        };
        match what {
            Typing::Rename { .. } => self.end_typing(true),
            Typing::Address => {
                self.end_typing(false);
                self.go_to_text(&text);
            }
            Typing::Search => {
                self.end_typing(false);
                let root = match self.place() {
                    Some(Place::Folder(path)) => path,
                    Some(Place::Search { root, .. }) => root,
                    // Everything of this person is a good place to look.
                    _ => match std::env::var("USERPROFILE") {
                        Ok(home) => home,
                        Err(_) => return,
                    },
                };
                let query = text.trim().to_string();
                if !query.is_empty() {
                    self.filter_by("");
                    self.go(Place::Search { root, query });
                }
            }
        }
    }

    /// Go to an address that somebody typed. Programs work too, as in Explorer.
    fn go_to_text(self: &Rc<Self>, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let text = expand(text);
        match Place::from_line(&text) {
            Some(Place::Folder(path))
                if !is_server(&path) && std::path::Path::new(&path).is_file() =>
            {
                self.app.open_file(&path);
            }
            Some(place) => self.go(place),
            None => {
                let inside = self.folder().map(|f| std::path::Path::new(&f).join(&text));
                match inside.filter(|p| p.is_dir()) {
                    Some(path) => {
                        let place = Place::from_line(&path.to_string_lossy());
                        if let Some(place) = place {
                            self.go(place);
                        }
                    }
                    None => self.app.open_file(&text),
                }
            }
        }
    }

    fn arrow(&self, key: Key, ctrl: bool, shift: bool) {
        self.select(|p| {
            let count = p.shown.len();
            if count == 0 {
                return;
            }
            let row = p.flow.area(0).map_or(1, |a| a.height().max(1));
            let page = (p.list.height() / row - 1).max(1) as usize * p.flow.columns;
            let now = p.focus;
            let from = now.unwrap_or(0);
            let details = p.view() == View::Details;
            let to = match key {
                _ if now.is_none() && key != Key::End => 0,
                Key::Left if !details => p.flow.step(from, Step::Left),
                Key::Right if !details => p.flow.step(from, Step::Right),
                Key::Up => p.flow.step(from, Step::Up),
                Key::Down => p.flow.step(from, Step::Down),
                Key::Home => 0,
                Key::End => count - 1,
                Key::PageUp => from.saturating_sub(page),
                Key::PageDown => (from + page).min(count - 1),
                _ => from,
            };
            match (ctrl, shift) {
                (_, true) => p.select_to(to, ctrl),
                (true, false) => p.focus = Some(to),
                _ => p.select(to),
            }
            p.reveal(to);
        });
    }

    fn key(self: &Rc<Self>, key: Key, ctrl: bool, shift: bool) -> Option<isize> {
        let alt = window::alt_held();
        if self.state.borrow().peek {
            match key {
                Key::Enter if self.can_play() => self.play_or_pause(),
                Key::Space | Key::Escape | Key::Enter => self.toggle_peek(),
                Key::Left | Key::Right | Key::Up | Key::Down => self.arrow(key, false, false),
                _ => return None,
            }
            return Some(0);
        }
        if self.state.borrow().edit.is_some() && !alt {
            let answer = self.typing_key(key, ctrl, shift);
            if answer.is_some() || !ctrl {
                return answer;
            }
        }
        let digit = |c: char| c.to_digit(10);
        let command = match key {
            Key::F4 if alt => return None,
            Key::Left if alt => Command::Back,
            Key::Right if alt => Command::Forward,
            Key::Up if alt => Command::Up,
            Key::Enter if alt => Command::Properties,
            Key::Letter('D') if alt => Command::EditAddress,
            Key::Letter('P') if alt => Command::PreviewPane,
            _ if alt && !ctrl => return None,
            Key::Letter(c) if ctrl => match (c, shift) {
                ('T', false) => Command::NewTab,
                ('T', true) => Command::ReopenTab,
                ('W', false) => Command::CloseTab(self.state.borrow().tab),
                ('W', true) => Command::CloseWindow,
                ('N', false) => Command::Window(self.place().unwrap_or(Place::Home)),
                ('N', true) => Command::NewFolder,
                ('L', _) => Command::EditAddress,
                ('F' | 'E', _) => Command::Find,
                ('A', true) => Command::SelectNone,
                ('A', false) => Command::SelectAll,
                ('I', true) => Command::Invert,
                ('C', true) => Command::CopyPath,
                ('X', _) => Command::Cut,
                ('C', false) => Command::Copy,
                ('V', _) => Command::Paste,
                ('Z', true) | ('Y', _) => Command::Redo,
                ('Z', false) => Command::Undo,
                ('D', _) => Command::Delete,
                ('R', _) => Command::Refresh,
                ('H', _) => Command::Switch(crate::command::Switch::Hidden),
                (c, true) if digit(c).is_some_and(|d| (1..=6).contains(&d)) => {
                    // The same order as in Explorer.
                    const VIEWS: [View; 6] = [
                        View::ExtraLarge,
                        View::Large,
                        View::Medium,
                        View::List,
                        View::Tiles,
                        View::Details,
                    ];
                    Command::View(VIEWS[digit(c).unwrap_or(1) as usize - 1])
                }
                (c, false) if digit(c).is_some_and(|d| d > 0) => {
                    let count = self.state.borrow().tabs.len();
                    let tab = digit(c).unwrap_or(1) as usize - 1;
                    // Nine is the last one, as in browsers.
                    self.show_tab(if tab == 8 {
                        count - 1
                    } else {
                        tab.min(count - 1)
                    });
                    return Some(0);
                }
                _ => return None,
            },
            Key::Tab if ctrl => Command::NextTab(shift),
            Key::Tab | Key::F6 => Command::OtherPane,
            Key::F4 if ctrl => Command::CloseTab(self.state.borrow().tab),
            Key::F4 => Command::EditAddress,
            Key::F2 => Command::Rename,
            Key::F3 => Command::Find,
            Key::F5 => {
                // Measure folders again too: that is what F5 is for.
                self.app.sizes.clear();
                Command::Refresh
            }
            Key::F11 => {
                self.window().toggle_maximised();
                return Some(0);
            }
            Key::Plus | Key::Minus if ctrl => {
                let larger = key == Key::Plus;
                self.look(|look| look.view = look.view.zoom(larger));
                return Some(0);
            }
            Key::Enter if ctrl => Command::OpenInTab,
            Key::Enter => Command::Open,
            Key::Backspace => Command::Back,
            Key::Delete if shift => Command::Erase,
            Key::Delete => Command::Delete,
            Key::Space if ctrl => {
                self.select(|p| {
                    if let Some(at) = p.focus {
                        p.toggle(at);
                    }
                });
                return Some(0);
            }
            Key::Space if self.name_so_far().is_none() => Command::Peek,
            Key::Escape => {
                let filtered = {
                    let state = self.state.borrow();
                    state.pane().is_some_and(|p| !p.filter.is_empty())
                };
                if filtered {
                    self.clear_search();
                    return Some(0);
                }
                Command::SelectNone
            }
            Key::Menu => {
                self.menu_by_key();
                return Some(0);
            }
            Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown => {
                self.arrow(key, ctrl, shift);
                return Some(0);
            }
            _ => return None,
        };
        self.act(command);
        Some(0)
    }

    /// The letters typed a moment ago, if a name is still being typed.
    fn name_so_far(&self) -> Option<String> {
        let state = self.state.borrow();
        let (text, when) = state.typed.as_ref()?;
        (when.elapsed().as_millis() < 900).then(|| text.clone())
    }

    fn letter(self: &Rc<Self>, c: char) {
        let field = {
            let mut state = self.state.borrow_mut();
            match &mut state.edit {
                Some(edit) => {
                    edit.field.insert(c.encode_utf8(&mut [0; 4]));
                    true
                }
                None => false,
            }
        };
        if field {
            self.typed_text();
            return self.redraw();
        }
        if window::ctrl_held() || self.state.borrow().peek {
            return;
        }
        let before = self.name_so_far();
        if c == ' ' && before.is_none() {
            return;
        }
        let mut text = before.unwrap_or_default();
        // The same letter again goes on to the next name with it.
        if !text.chars().all(|t| t == c) || text.is_empty() {
            text.push(c);
        }
        let extensions = self.app.settings.get().files.extensions;
        self.state.borrow_mut().typed = Some((text.clone(), Instant::now()));
        self.select(|p| {
            if let Some(at) = p.starting_with(&text, extensions) {
                p.select(at);
                p.reveal(at);
            }
        });
    }
}

/// Fill in `%NAME%` parts and `~`.
fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut parts = text.split('%');
    out.push_str(parts.next().unwrap_or_default());
    let rest: Vec<&str> = parts.collect();
    let mut i = 0;
    while i < rest.len() {
        // Parts with an odd number are between two signs.
        match std::env::var(rest[i]) {
            Ok(value) if i + 1 < rest.len() && !rest[i].is_empty() => {
                out.push_str(&value);
                out.push_str(rest[i + 1]);
                i += 2;
            }
            _ => {
                out.push('%');
                out.push_str(rest[i]);
                i += 1;
            }
        }
    }
    if out == "~" || out.starts_with("~\\") || out.starts_with("~/") {
        if let Ok(home) = std::env::var("USERPROFILE") {
            out.replace_range(..1, &home);
        }
    }
    out
}

impl Handler for Frame {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        // Gone only while the window is being destroyed.
        let me = self.me.upgrade()?;
        match message {
            Message::Paint => me.paint(),
            Message::MouseMove { x, y } => me.moved(x, y),
            Message::MouseLeave => {
                window::set_pointer(Pointer::Arrow);
                let was = me.state.borrow_mut().hover.take();
                if was.is_some() {
                    me.redraw();
                }
            }
            Message::LeftDown { x, y } => me.left_down(x, y, false),
            Message::DoubleClick { x, y } => me.left_down(x, y, true),
            Message::LeftUp { x, y } => me.left_up(x, y),
            Message::RightUp { x, y } => me.right_click(x, y),
            Message::MiddleUp { x, y } => me.middle_click(x, y),
            Message::SideUp { back } => me.retrace(back),
            Message::Wheel { delta, x, y } => me.wheel(delta, x, y),
            Message::CaptureLost => {
                me.state.borrow_mut().press = None;
                window.stop_timer(TIMER_BAND);
                me.redraw();
            }
            Message::KeyDown { key, ctrl, shift } => return me.key(key, ctrl, shift),
            Message::Char(c) => me.letter(c),
            Message::Active(active) => {
                if active {
                    // Another program may have copied something.
                    me.clipboard_changed();
                }
                me.redraw();
                return None;
            }
            Message::Timer(id) => me.timer(id),
            Message::DpiChange => {
                me.painter.release();
                me.changed();
            }
            Message::Zone { x, y } => {
                let hit = {
                    let state = me.state.borrow();
                    if state.peek {
                        return None;
                    }
                    let title = state.chrome.title.contains(x, y);
                    title.then(|| state.chrome.part(x, y).map(|p| p.hit.clone()))
                };
                return match hit {
                    Some(None) => Some(Zone::Caption as isize),
                    Some(Some(Hit::Maximise)) => Some(Zone::Maximise as isize),
                    _ => None,
                };
            }
            Message::Other { id: WM_SIZE, .. } => {
                me.redraw();
                return None;
            }
            Message::Close => me.close(),
            _ => return None,
        }
        Some(0)
    }
}

impl Frame {
    fn timer(self: &Rc<Self>, id: usize) {
        match id {
            TIMER_BAND => {
                let (x, y) = window::cursor();
                let (x, y) = self.window().to_client(x, y);
                self.drag_band(x, y);
                return;
            }
            TIMER_PREVIEW => return self.load_preview(),
            TIMER_MEDIA => return self.media_tick(),
            TIMER_SPRING => {
                self.window().stop_timer(id);
                return self.spring();
            }
            TIMER_MESSAGE => self.state.borrow_mut().message = None,
            _ => {}
        }
        self.window().stop_timer(id);
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_names_from_the_environment() {
        std::env::set_var("CRATE_TEST", r"C:\t");
        assert_eq!(expand(r"%CRATE_TEST%\a"), r"C:\t\a");
        assert_eq!(expand(r"a\100% done"), r"a\100% done");
        assert_eq!(expand("%CRATE_NOT_THERE%"), "%CRATE_NOT_THERE%");
        assert_eq!(expand("plain"), "plain");
    }
}
