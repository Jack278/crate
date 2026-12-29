//! Drawing the window.

use std::rc::Rc;

use crate_common::files::entry::{size_text, thousands, Entry, Extra};
use crate_common::files::place::{is_server, leaf, parent, Place};
use crate_common::files::sort::SortBy;
use crate_common::files::views::View;
use crate_common::layout::{scale, Rect};
use crate_ui::typing;
use crate_win::draw::{glyph, Align, Canvas, Colour, Font};
use crate_win::folders;
use crate_win::theme::Theme;

use crate::app::App;
use crate::chrome::{columns, is_menu, Chrome, Hit, Part, SIDE_ROW};
use crate::command::Command;
use crate::frame::{tag_colour, Edit, Frame, Press, State, Typing};
use crate::menus::SORTS;
use crate::pane::Pane;
use crate::preview::{symbol, MediaLook};

/// The columns to show in a pane, with their widths.
pub fn wanted_columns(app: &App, pane: &Pane) -> Vec<(SortBy, i32)> {
    let extra = pane.extra_column();
    let columns = app.columns.borrow();
    let shown = columns.iter().filter(|(by, _, on)| match by {
        SortBy::Place => extra.is_some(),
        _ => *on,
    });
    shown.map(|(by, width, _)| (*by, *width)).collect()
}

/// The box to tick an item with.
pub fn check_area(area: Rect, view: View, dpi: u32) -> Rect {
    let px = |v| scale(v, dpi);
    let (left, top) = match view {
        View::Details | View::List => (area.left + px(12), area.top + (area.height() - px(16)) / 2),
        _ => (area.left + px(8), area.top + px(8)),
    };
    Rect {
        left,
        top,
        right: left + px(16),
        bottom: top + px(16),
    }
}

/// The handle of a pane's scroll bar.
pub fn thumb(pane: &Pane, dpi: u32) -> Rect {
    let px = |v| scale(v, dpi);
    let list = pane.list;
    let most = pane.most_scroll();
    let all = f64::from(most + list.height()).max(1.0);
    let tall = (f64::from(list.height()) * f64::from(list.height()) / all) as i32;
    let tall = tall.clamp(px(32).min(list.height()), list.height().max(1));
    let room = f64::from(list.height() - tall);
    let top = list.top + (room * f64::from(pane.scroll) / f64::from(most.max(1))) as i32;
    Rect {
        left: list.right - px(9),
        top,
        right: list.right - px(3),
        bottom: top + tall,
    }
}

/// Where the preview draws a file's contents.
pub fn preview_room(c: &Chrome) -> Rect {
    let px = |v| scale(v, c.dpi);
    let a = c.preview;
    let facts = px(168).min(a.height() / 2);
    Rect {
        left: a.left + px(12),
        top: a.top + px(12),
        right: a.right - px(12),
        bottom: a.bottom - facts,
    }
}

/// The card of the large preview, and where the contents go on it.
pub fn peek_room(c: &Chrome) -> (Rect, Rect) {
    let px = |v| scale(v, c.dpi);
    let (width, height) = c.size;
    let all = Rect {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let card = all.inset(px(24));
    let room = Rect {
        left: card.left + px(14),
        top: card.top + px(46),
        right: card.right - px(14),
        bottom: card.bottom - px(14),
    };
    (card, room)
}

fn middle(area: Rect, size: i32) -> Rect {
    let left = area.left + (area.width() - size) / 2;
    let top = area.top + (area.height() - size) / 2;
    Rect {
        left,
        top,
        right: left + size,
        bottom: top + size,
    }
}

/// Everything the drawing functions need.
struct Pen<'a> {
    c: &'a Canvas,
    t: Theme,
    dpi: u32,
    app: &'a App,
    state: &'a State,
}

impl Frame {
    pub fn paint(self: &Rc<Self>) {
        self.lay_out();
        let moving = self.glide();
        let theme = self.app.theme.get();
        let dpi = self.window().dpi();
        let result = {
            let state = self.state.borrow();
            let window = self.window();
            self.painter
                .paint(&self.app.factory, &window, dpi, theme.background, |c| {
                    let pen = Pen {
                        c,
                        t: theme,
                        dpi,
                        app: &self.app,
                        state: &state,
                    };
                    pen.everything(window.is_maximised());
                })
        };
        if let Err(e) = result {
            self.app.log.write(&format!("frame failed: {e}"));
        }
        self.trace();
        if moving {
            self.redraw();
        }
    }

    /// Note how long folders took to appear, without saying which.
    fn trace(&self) {
        let mut state = self.state.borrow_mut();
        for pane in state
            .panes_mut()
            .iter_mut()
            .filter(|p| p.complete && !p.loading)
        {
            if let Some(asked) = pane.asked.take() {
                let (items, took) = (pane.entries.len(), asked.elapsed());
                let took = took.as_secs_f64() * 1_000.0;
                let line = format!("trace folder items={items} ms={took:.1}");
                self.app.log.write(&line);
            }
        }
    }

    /// Move lists a little closer to where they are scrolling to.
    fn glide(&self) -> bool {
        let mut state = self.state.borrow_mut();
        let mut moving = false;
        for pane in state.panes_mut() {
            let left = pane.goal - pane.scroll;
            if left == 0 {
                continue;
            }
            // Far away: jump closer first, nobody can read that fast.
            let page = pane.list.height().max(1);
            if left.abs() > 3 * page {
                pane.scroll = pane.goal - left.signum() * page;
            }
            let left = pane.goal - pane.scroll;
            let step = left / 3;
            pane.scroll += if step == 0 { left } else { step };
            moving |= pane.scroll != pane.goal;
        }
        moving
    }
}

impl Pen<'_> {
    fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    fn everything(&self, maximised: bool) {
        let (c, t, chrome) = (self.c, &self.t, &self.state.chrome);
        if chrome.size.0 == 0 {
            return;
        }
        let px = |v| self.px(v);
        // The current tab and the tools below it are one surface.
        let body = Rect {
            left: 0,
            top: chrome.title.bottom,
            right: chrome.size.0,
            bottom: chrome.size.1,
        };
        c.fill(body, 0.0, t.panel);
        for part in &chrome.parts {
            self.part(part, maximised);
        }
        let line = Rect {
            left: 0,
            top: chrome.side.top - px(1).max(1),
            right: chrome.size.0,
            bottom: chrome.side.top,
        };
        c.fill(line, 0.0, t.hover);
        if chrome.side.width() > 0 {
            c.clip(chrome.side, || self.side());
            let edge = Rect {
                left: chrome.side.right - px(1).max(1),
                ..chrome.side
            };
            c.fill(edge, 0.0, self.edge(Hit::SideEdge));
        }
        for (i, pane) in self.state.panes().iter().enumerate() {
            self.pane(i, pane);
        }
        if let [first, _] = self.state.panes() {
            let edge = Rect {
                left: first.list.right,
                top: first.strip.top,
                right: first.list.right + px(2),
                bottom: first.list.bottom,
            };
            c.fill(edge, 0.0, self.edge(Hit::Split));
        }
        if chrome.preview.width() > 0 {
            let edge = Rect {
                right: chrome.preview.left + px(1).max(1),
                ..chrome.preview
            };
            c.fill(edge, 0.0, self.edge(Hit::PreviewEdge));
            c.clip(chrome.preview, || self.preview());
        }
        self.status();
        if self.state.peek {
            self.peek();
        }
    }

    fn edge(&self, hit: Hit) -> Colour {
        if self.state.hover.as_ref() == Some(&hit) {
            self.t.accent
        } else {
            self.t.hover
        }
    }

    fn is_hot(&self, hit: &Hit) -> bool {
        let pressed = !matches!(self.state.press, None | Some(Press::Part(_)));
        self.state.hover.as_ref() == Some(hit) && !pressed
    }

    fn part(&self, part: &Part, maximised: bool) {
        let (c, t, a) = (self.c, &self.t, part.area);
        let px = |v| self.px(v);
        let radius = px(6) as f32;
        let hot = self.is_hot(&part.hit) && part.enabled;
        let drop = self.state.drop_at.as_ref() == Some(&part.hit);
        match &part.hit {
            Hit::Tab(tab) => {
                let shape = Rect {
                    // The lower corners are hidden below the edge.
                    bottom: a.bottom + px(8),
                    ..a
                };
                let near = hot || self.is_hot(&Hit::TabClose(*tab));
                c.clip(a, || {
                    if part.on {
                        c.fill(shape, px(8) as f32, t.panel);
                    } else if near || drop {
                        c.fill(shape, px(8) as f32, t.hover);
                    }
                });
                let Some(tab) = self.state.tabs.get(*tab) else {
                    return;
                };
                let icon = Rect {
                    left: a.left + px(6),
                    right: a.left + px(34),
                    ..a
                };
                let place = tab.panes.get(tab.active).map(|p| &p.place);
                let (symbol, colour) = self.place_symbol(place);
                c.text(symbol, icon, Align::Centre, Font::Icon, colour);
                let words = Rect {
                    left: a.left + px(36),
                    right: a.right - px(32),
                    ..a
                };
                let titles: Vec<String> = tab.panes.iter().map(|p| self.title(&p.place)).collect();
                let colour = if part.on { t.text } else { t.muted };
                if words.width() > px(12) {
                    c.text(
                        &titles.join(" | "),
                        words,
                        Align::Left,
                        Font::Normal,
                        colour,
                    );
                }
            }
            Hit::TabClose(tab) => {
                let shown = *tab == self.state.tab || hot || self.is_hot(&Hit::Tab(*tab));
                if shown {
                    if hot {
                        c.fill(a, px(5) as f32, t.active);
                    }
                    c.text(part.glyph, a, Align::Centre, Font::SmallIcon, t.muted);
                }
            }
            Hit::Minimise | Hit::Maximise | Hit::Close => {
                let red = hot && part.hit == Hit::Close;
                if hot {
                    let fill = if red { Colour(0xC42B1C, 1.0) } else { t.hover };
                    c.fill(a, 0.0, fill);
                }
                let glyph = match part.hit {
                    Hit::Maximise if maximised => glyph::RESTORE,
                    _ => part.glyph,
                };
                let colour = if red { Colour(0xFFFFFF, 1.0) } else { t.text };
                c.text(glyph, a, Align::Centre, Font::SmallIcon, colour);
            }
            Hit::Address => self.address(a),
            Hit::Crumb(place) => {
                let typing = |e: &Edit| e.what == Typing::Address;
                if self.state.edit.as_ref().is_some_and(typing) {
                    return;
                }
                if hot || drop {
                    c.fill(a, px(5) as f32, if drop { t.active } else { t.hover });
                }
                let colour = if part.on { t.text } else { t.muted };
                c.text(
                    &part.text,
                    a.inset(px(2)),
                    Align::Centre,
                    Font::Normal,
                    colour,
                );
                if !part.on && !matches!(place, Place::Home) {
                    let next = Rect {
                        left: a.right,
                        right: a.right + px(16),
                        ..a
                    };
                    c.text(glyph::NEXT, next, Align::Centre, Font::SmallIcon, t.muted);
                }
            }
            Hit::Search => self.search(part),
            Hit::SearchClear => {
                if hot {
                    c.fill(a.inset(px(3)), px(5) as f32, t.hover);
                }
                c.text(part.glyph, a, Align::Centre, Font::SmallIcon, t.muted);
            }
            Hit::Button(command) => {
                let on = part.on || self.is_view(command);
                if hot {
                    c.fill(a, radius, t.hover);
                } else if on {
                    c.fill(a, radius, t.active);
                }
                let fade = if part.enabled { 1.0 } else { 0.35 };
                let colour = if on { t.accent } else { t.text }.fade(fade);
                if part.text.is_empty() {
                    return c.text(part.glyph, a, Align::Centre, Font::Icon, colour);
                }
                let icon = Rect {
                    left: a.left + px(6),
                    right: a.left + px(34),
                    ..a
                };
                c.text(part.glyph, icon, Align::Centre, Font::Icon, colour);
                let words = Rect {
                    left: a.left + px(36),
                    ..a
                };
                c.text(
                    &part.text,
                    words,
                    Align::Left,
                    Font::Normal,
                    t.text.fade(fade),
                );
                if is_menu(command) {
                    let more = Rect {
                        left: a.right - px(22),
                        right: a.right - px(4),
                        ..a
                    };
                    c.text(glyph::DOWN, more, Align::Centre, Font::SmallIcon, t.muted);
                }
            }
            _ => {}
        }
    }

    fn is_view(&self, command: &Command) -> bool {
        match command {
            Command::View(view) => self.state.pane().is_some_and(|p| p.view() == *view),
            _ => false,
        }
    }

    fn title(&self, place: &Place) -> String {
        match place {
            Place::Tag(tag) => self.app.tags.borrow().name(*tag).to_string(),
            place => place.title(),
        }
    }

    fn place_symbol(&self, place: Option<&Place>) -> (&'static str, Colour) {
        let t = &self.t;
        match place {
            Some(Place::Home) | None => (glyph::HOME, t.accent),
            Some(Place::Folder(path)) if path.len() == 3 => (glyph::DRIVE, t.accent),
            Some(Place::Network) => (glyph::NETWORK, t.accent),
            Some(Place::Folder(path)) if is_server(path) => (glyph::SYSTEM, t.accent),
            Some(Place::Folder(_)) => (glyph::FOLDER, t.accent),
            Some(Place::RecycleBin) => (glyph::DELETE, t.accent),
            Some(Place::Tag(tag)) => (glyph::TAG, tag_colour(*tag)),
            Some(Place::Search { .. }) => (glyph::SEARCH, t.accent),
            Some(Place::Zip { .. }) => (glyph::ARCHIVE, t.accent),
        }
    }

    fn typing(&self, edit: &Edit, words: Rect, hint: &str) {
        edit.words.set(words);
        typing::draw(self.c, &self.t, self.dpi, words, &edit.field, hint, true);
    }

    fn address(&self, a: Rect) {
        let (c, t) = (self.c, &self.t);
        let px = |v| self.px(v);
        c.fill(a, px(6) as f32, t.field.fade(0.6));
        let icon = Rect {
            left: a.left + px(4),
            right: a.left + px(32),
            ..a
        };
        let place = self.state.pane().map(|p| &p.place);
        let (symbol, colour) = self.place_symbol(place);
        c.text(symbol, icon, Align::Centre, Font::Icon, colour);
        if let Some(edit) = &self.state.edit {
            if edit.what == Typing::Address {
                c.outline(a, px(6) as f32, px(1).max(1) as f32, t.accent);
                let words = Rect {
                    left: a.left + px(36),
                    right: a.right - px(10),
                    ..a
                };
                self.typing(edit, words, "Type a folder");
            }
        }
    }

    fn search(&self, part: &Part) {
        let (c, t, a) = (self.c, &self.t, part.area);
        let px = |v| self.px(v);
        c.fill(a, px(6) as f32, t.field.fade(0.6));
        let icon = Rect {
            left: a.left + px(4),
            right: a.left + px(32),
            ..a
        };
        c.text(part.glyph, icon, Align::Centre, Font::Icon, t.muted);
        let words = Rect {
            left: a.left + px(34),
            right: a.right - px(32),
            ..a
        };
        let hint = "Filter, or Enter to search inside";
        let typing = self
            .state
            .edit
            .as_ref()
            .filter(|e| e.what == Typing::Search);
        if let Some(edit) = typing {
            c.outline(a, px(6) as f32, px(1).max(1) as f32, t.accent);
            return self.typing(edit, words, hint);
        }
        let text = self.state.pane().map(|p| match &p.place {
            Place::Search { query, .. } if p.filter.is_empty() => query.clone(),
            _ => p.filter.clone(),
        });
        match text.filter(|t| !t.is_empty()) {
            Some(text) => c.text(&text, words, Align::Left, Font::Normal, t.text),
            None => c.text(hint, words, Align::Left, Font::Normal, t.muted),
        }
    }

    // ---- The side bar ----

    fn side(&self) {
        let (c, t, chrome) = (self.c, &self.t, &self.state.chrome);
        let px = |v| self.px(v);
        let row = px(SIDE_ROW);
        let current = self.state.pane().map(|p| &p.place);
        let mut marked = false;
        for (i, r) in self.state.side_rows.iter().enumerate() {
            let top = chrome.side.top + px(8) + row * i as i32 - self.state.side_scroll;
            if top + row < chrome.side.top || top > chrome.side.bottom {
                continue;
            }
            let a = Rect {
                left: chrome.side.left + px(6),
                top,
                right: chrome.side.right - px(7),
                bottom: top + row - px(2),
            };
            let Some(place) = &r.place else {
                let words = Rect {
                    left: a.left + px(12),
                    top: a.top + px(8),
                    ..a
                };
                c.text(&r.title, words, Align::Left, Font::Small, t.muted);
                continue;
            };
            let here = Some(place) == current && !marked;
            // A pinned drive is in the list twice, but the user is once.
            marked |= here;
            let hot = self.is_hot(&Hit::Side(i)) || self.is_hot(&Hit::SideArrow(i));
            let drop = matches!(&self.state.drop_at,
                Some(Hit::Side(at) | Hit::SideArrow(at)) if *at == i);
            if here || drop {
                c.fill(a, px(6) as f32, t.active);
            } else if hot {
                c.fill(a, px(6) as f32, t.hover);
            }
            if here {
                let mark = Rect {
                    left: a.left,
                    top: a.top + px(7),
                    right: a.left + px(3),
                    bottom: a.bottom - px(7),
                };
                c.fill(mark, px(1) as f32, t.accent);
            }
            let left = a.left + px(12 * r.depth);
            if let Some(open) = r.branches {
                let arrow = Rect {
                    left,
                    right: left + px(18),
                    ..a
                };
                let glyph = if open { glyph::DOWN } else { glyph::NEXT };
                c.text(glyph, arrow, Align::Centre, Font::SmallIcon, t.muted);
            }
            let left = left + px(16);
            let icon = Rect {
                left,
                right: left + px(24),
                ..a
            };
            let colour = r.colour.unwrap_or(if here { t.accent } else { t.muted });
            c.text(r.glyph, icon, Align::Centre, Font::Icon, colour);
            let words = Rect {
                left: icon.right + px(8),
                right: a.right - px(6),
                ..a
            };
            c.text(&r.title, words, Align::Left, Font::Normal, t.text);
            if let Some(full) = r.full {
                let track = Rect {
                    left: words.left,
                    top: a.bottom - px(4),
                    right: words.right,
                    bottom: a.bottom - px(2),
                };
                self.meter(track, full);
            }
        }
    }

    fn meter(&self, track: Rect, full: f32) {
        let radius = track.height() as f32 / 2.0;
        self.c.fill(track, radius, self.t.active);
        let used = Rect {
            right: track.left + (track.width() as f32 * full.clamp(0.0, 1.0)) as i32,
            ..track
        };
        // Nearly full is worth a warning.
        let colour = if full > 0.9 {
            self.t.danger
        } else {
            self.t.accent
        };
        self.c.fill(used, radius, colour);
    }

    // ---- Lists ----

    fn pane(&self, index: usize, pane: &Pane) {
        let (c, t) = (self.c, &self.t);
        let px = |v| self.px(v);
        let active = index == self.state.active();
        if pane.strip.height() > 0 {
            let a = pane.strip;
            let words = Rect {
                left: a.left + px(14),
                right: a.right - px(10),
                ..a
            };
            let text = match &pane.place {
                Place::Folder(path) => path.clone(),
                place => self.title(place),
            };
            if active {
                c.fill(a, 0.0, t.hover);
                let mark = Rect {
                    top: a.bottom - px(2),
                    ..a
                };
                c.fill(mark, 0.0, t.accent);
            }
            let colour = if active { t.text } else { t.muted };
            c.text(&text, words, Align::Left, Font::Small, colour);
        }
        let details = pane.view() == View::Details;
        let columns = if details {
            let wanted = wanted_columns(self.app, pane);
            columns(pane.list.width(), self.dpi, &wanted, 0)
        } else {
            Vec::new()
        };
        if details {
            self.head(index, pane, &columns);
        }
        c.clip(pane.list, || {
            if let Some(Hit::Blank(at)) = &self.state.drop_at {
                if *at == index {
                    let a = pane.list.inset(px(3));
                    c.outline(a, px(6) as f32, px(2) as f32, t.accent);
                }
            }
            if pane.ready() || !pane.shown.is_empty() {
                self.items(index, pane, active, &columns);
            }
            self.empty(pane);
            if let Some(Press::Band {
                pane: at,
                start,
                now,
                ..
            }) = &self.state.press
            {
                if *at == index && start != now {
                    let (x, y) = (pane.list.left, pane.list.top - pane.scroll);
                    let band = Rect {
                        left: x + start.0.min(now.0),
                        top: y + start.1.min(now.1),
                        right: x + start.0.max(now.0),
                        bottom: y + start.1.max(now.1),
                    };
                    c.fill(band, px(2) as f32, t.accent.fade(0.15));
                    c.outline(band, px(2) as f32, px(1).max(1) as f32, t.accent.fade(0.7));
                }
            }
            if pane.most_scroll() > 0 {
                let hot = self.is_hot(&Hit::Bar(index))
                    || matches!(self.state.press, Some(Press::Bar { pane, .. }) if pane == index);
                let a = thumb(pane, self.dpi);
                let a = if hot { a } else { a.inset(px(1)) };
                c.fill(
                    a,
                    a.width() as f32 / 2.0,
                    t.muted.fade(if hot { 0.7 } else { 0.35 }),
                );
            }
        });
    }

    /// What to say when there is nothing to show.
    fn empty(&self, pane: &Pane) {
        let text = if let Some(problem) = &pane.problem {
            problem.as_str()
        } else if !pane.shown.is_empty() && pane.ready() {
            return;
        } else if pane.loading || !pane.ready() {
            match pane.place {
                Place::Search { .. } => "Searching…",
                Place::Network => "Looking for computers…",
                _ => "Loading…",
            }
        } else if !pane.filter.is_empty() {
            "Nothing here matches the filter. Enter searches the folders inside"
        } else {
            match &pane.place {
                Place::Search { .. } => "Nothing was found",
                Place::RecycleBin => "The Recycle Bin is empty",
                Place::Tag(_) => "No file has this tag",
                Place::Network => {
                    "No computers were found. Network discovery may be turned off in Windows. \
                     You can still type a name in the address bar, such as \\\\server"
                }
                Place::Folder(path) if is_server(path) => "This computer shares no folders",
                _ => "This folder is empty",
            }
        };
        if !pane.ready() && !pane.shown.is_empty() {
            // The last list is still there, which is calmer than a flicker.
            return;
        }
        let px = |v| self.px(v);
        let a = Rect {
            left: pane.list.left + px(24),
            top: pane.list.top + pane.list.height() / 3,
            right: pane.list.right - px(24),
            bottom: pane.list.top + pane.list.height() / 3 + px(80),
        };
        self.c
            .paragraph(text, a, Align::Centre, Font::Normal, self.t.muted);
    }

    fn head(&self, index: usize, pane: &Pane, columns: &[(SortBy, i32, i32)]) {
        let (c, t, a) = (self.c, &self.t, pane.head);
        let px = |v| self.px(v);
        for (by, left, right) in columns {
            let area = Rect {
                left: a.left + left,
                right: a.left + right,
                ..a
            };
            if self.is_hot(&Hit::Column(index, *by)) {
                c.fill(area, 0.0, t.hover);
            }
            let bin = pane.place == Place::RecycleBin;
            let title = match by {
                SortBy::Modified if bin => "Deleted",
                SortBy::Place if bin => "Original folder",
                by => SORTS.iter().find(|s| s.0 == *by).map_or("", |s| s.1),
            };
            let inset = if *by == SortBy::Name {
                self.name_left(pane)
            } else {
                px(8)
            };
            let words = Rect {
                left: area.left + inset,
                right: area.right - px(8),
                ..area
            };
            let align = if *by == SortBy::Size {
                Align::Right
            } else {
                Align::Left
            };
            c.text(title, words, align, Font::Small, t.muted);
            if pane.look.by == *by {
                let glyph = if pane.look.descending {
                    glyph::SORT_DOWN
                } else {
                    glyph::SORT_UP
                };
                let mark = Rect {
                    left: area.left,
                    top: area.top,
                    right: area.right,
                    bottom: area.top + px(10),
                };
                c.text(glyph, mark, Align::Centre, Font::SmallIcon, t.muted);
            }
            if *left > 0 {
                let edge = Rect {
                    left: area.left,
                    top: a.top + px(8),
                    right: area.left + px(1).max(1),
                    bottom: a.bottom - px(8),
                };
                let hot = self.is_hot(&Hit::ColumnEdge(index, *by));
                c.fill(edge, 0.0, if hot { t.accent } else { t.active });
            }
        }
        let line = Rect {
            top: a.bottom - px(1).max(1),
            ..a
        };
        c.fill(line, 0.0, t.hover);
    }

    /// Where names begin in the details view.
    fn name_left(&self, pane: &Pane) -> i32 {
        let checks = self.app.settings.get().files.checkboxes && pane.view() == View::Details;
        self.px(if checks { 64 } else { 40 })
    }

    fn items(&self, index: usize, pane: &Pane, active: bool, columns: &[(SortBy, i32, i32)]) {
        let (c, t) = (self.c, &self.t);
        let px = |v| self.px(v);
        let (top, bottom) = (pane.scroll, pane.scroll + pane.list.height());
        for (title, count, y) in pane.flow.titles(top, bottom) {
            let a = Rect {
                left: pane.list.left + px(14),
                top: pane.list.top + y - pane.scroll,
                right: pane.list.right - px(20),
                bottom: pane.list.top + y - pane.scroll + px(38),
            };
            c.text(title, a, Align::Left, Font::Strong, t.text);
            let after = Rect {
                left: a.left + c.width(title, Font::Strong) + px(8),
                ..a
            };
            let count = thousands(count as u64);
            c.text(&count, after, Align::Left, Font::Small, t.muted);
        }
        let files = self.app.settings.get().files;
        let foreground = active;
        for at in pane.flow.visible(top, bottom) {
            let (Some(a), Some(e)) = (pane.area(at, self.dpi), pane.entry(at)) else {
                continue;
            };
            let marked = pane.is_marked(at);
            let hot = self.is_hot(&Hit::Item(index, at)) || self.is_hot(&Hit::Check(index, at));
            let drop = self.state.drop_at.as_ref() == Some(&Hit::Item(index, at)) && e.is_folder();
            let shape = Rect {
                left: a.left + px(if columns.is_empty() { 2 } else { 6 }),
                top: a.top + px(1),
                right: a.right - px(if columns.is_empty() { 2 } else { 14 }),
                bottom: a.bottom - px(1),
            };
            let radius = px(5) as f32;
            if drop {
                c.fill(shape, radius, t.accent.fade(0.35));
            } else if marked {
                let strength = if foreground { 0.22 } else { 0.12 };
                c.fill(shape, radius, t.accent.fade(strength));
                if hot {
                    c.fill(shape, radius, t.hover);
                }
            } else if hot {
                c.fill(shape, radius, t.hover);
            }
            if active && pane.focus == Some(at) && !marked {
                c.outline(shape, radius, px(1).max(1) as f32, t.muted.fade(0.6));
            }
            let path = pane.path(e);
            let faded = e.is_hidden()
                || e.is_system()
                || self.state.cut.iter().any(|f| *f == path.to_lowercase());
            let item = Drawn {
                e,
                path: &path,
                a,
                opacity: if faded { 0.5 } else { 1.0 },
                extensions: files.extensions,
                pane: pane.id,
            };
            match pane.view() {
                View::Details => self.details(&item, pane, at, columns),
                View::List => self.list(&item),
                View::Tiles => self.tile(&item),
                view => self.grid(&item, view),
            }
            if files.checkboxes && (marked || hot || pane.view() == View::Details) {
                self.check(check_area(a, pane.view(), self.dpi), marked, hot);
            }
        }
    }

    fn check(&self, a: Rect, on: bool, hot: bool) {
        let (c, t) = (self.c, &self.t);
        let px = |v| self.px(v);
        if on {
            c.fill(a, px(4) as f32, t.accent);
            c.text(glyph::TICK, a, Align::Centre, Font::SmallIcon, t.on_accent);
        } else {
            c.fill(a, px(4) as f32, t.panel);
            let colour = t.muted.fade(if hot { 1.0 } else { 0.4 });
            c.outline(a, px(4) as f32, px(1).max(1) as f32, colour);
        }
    }

    fn icon(&self, item: &Drawn<'_>, a: Rect) {
        let c = self.c;
        let image = self
            .app
            .icons
            .get(item.e, || item.path.to_string(), a.width());
        match image {
            Some(image) => {
                // Thumbnails keep their shape inside the square.
                let (w, h) = (image.width as i32, image.height as i32);
                let long = w.max(h).max(1);
                let (w, h) = (a.width() * w / long, a.height() * h / long);
                let left = a.left + (a.width() - w) / 2;
                let top = a.top + (a.height() - h) / 2;
                let place = Rect {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                };
                c.image(&image, place, item.opacity);
            }
            None if a.width() <= self.px(20) => {
                let colour = self.t.muted.fade(0.5);
                c.text(
                    symbol(item.e),
                    a.inset(-2),
                    Align::Centre,
                    Font::Icon,
                    colour,
                );
            }
            None => {}
        }
    }

    /// The name, or the field to change it in. `centre` is for grids.
    fn name(&self, item: &Drawn<'_>, a: Rect, centre: bool) {
        let (c, t) = (self.c, &self.t);
        let px = |v| self.px(v);
        if let Some(edit) = &self.state.edit {
            if let Typing::Rename { pane, path, .. } = &edit.what {
                if *pane == item.pane && path == item.path {
                    let field = Rect {
                        left: a.left - px(6),
                        right: (a.left + px(420)).min(a.right),
                        top: if centre { a.top } else { a.top + px(3) },
                        bottom: if centre {
                            a.top + px(26)
                        } else {
                            a.bottom - px(3)
                        },
                    };
                    c.fill(field, px(4) as f32, t.background);
                    c.outline(field, px(4) as f32, px(1).max(1) as f32, t.accent);
                    let words = Rect {
                        left: field.left + px(6),
                        right: field.right - px(6),
                        ..field
                    };
                    return self.typing(edit, words, "");
                }
            }
        }
        let text = item.e.label(item.extensions);
        let colour = t.text.fade(item.opacity);
        let tag = self.app.tags.borrow().of(item.path);
        let dot = |left: i32, y: i32| {
            if let Some(tag) = tag {
                let r = px(4);
                let dot = Rect {
                    left,
                    top: y - r,
                    right: left + 2 * r,
                    bottom: y + r,
                };
                c.fill(dot, r as f32, tag_colour(tag));
            }
        };
        if centre {
            c.paragraph(text, a, Align::Centre, Font::Normal, colour);
            dot(a.right - px(10), a.top - px(10));
        } else {
            let words = Rect {
                right: a.right - if tag.is_some() { px(18) } else { 0 },
                ..a
            };
            c.text(text, words, Align::Left, Font::Normal, colour);
            if tag.is_some() {
                let end = a.left + c.width(text, Font::Normal) + px(8);
                dot(end.min(a.right - px(12)), a.top + a.height() / 2);
            }
        }
    }

    fn details(&self, item: &Drawn<'_>, pane: &Pane, at: usize, columns: &[(SortBy, i32, i32)]) {
        let (c, t, a) = (self.c, &self.t, item.a);
        let px = |v| self.px(v);
        let name = a.left + self.name_left(pane);
        let icon = Rect {
            left: name - px(26),
            right: name - px(10),
            ..a
        };
        self.icon(item, middle(icon, px(16)));
        for (by, left, right) in columns {
            let area = Rect {
                left: a.left + left + px(8),
                right: a.left + right - px(8),
                ..a
            };
            if *by == SortBy::Name {
                self.name(item, Rect { left: name, ..area }, false);
                continue;
            }
            let e = item.e;
            let date = |time| {
                let (date, time) = folders::date_text(time);
                format!("{date}  {time}")
            };
            let mut align = Align::Left;
            let text = match by {
                SortBy::Modified => date(e.modified),
                SortBy::Created => date(e.created),
                SortBy::Type => self.app.kind(e).to_string(),
                SortBy::Size => {
                    align = Align::Right;
                    let known = pane.shown.get(at).is_some_and(|&i| pane.measured[i]);
                    let bin = pane.place == Place::RecycleBin;
                    if e.is_folder() && !known && !bin {
                        String::new()
                    } else {
                        size_text(e.size)
                    }
                }
                SortBy::Tag => {
                    let tags = self.app.tags.borrow();
                    let tag = tags.of(item.path);
                    tag.map_or_else(String::new, |t| tags.name(t).to_string())
                }
                SortBy::Place => match e.extra.as_deref() {
                    Some(Extra::Deleted { from }) => parent(from).unwrap_or_default(),
                    _ => parent(item.path).unwrap_or_default(),
                },
                SortBy::Name => String::new(),
            };
            let colour = t.muted.fade(item.opacity);
            c.text(&text, area, align, Font::Normal, colour);
        }
    }

    fn list(&self, item: &Drawn<'_>) {
        let a = item.a;
        let px = |v| self.px(v);
        let checks = px(if self.app.settings.get().files.checkboxes {
            22
        } else {
            0
        });
        let icon = Rect {
            left: a.left + px(10) + checks,
            right: a.left + px(26) + checks,
            ..a
        };
        self.icon(item, middle(icon, px(16)));
        let words = Rect {
            left: icon.right + px(8),
            right: a.right - px(8),
            ..a
        };
        self.name(item, words, false);
    }

    fn tile(&self, item: &Drawn<'_>) {
        let (c, t, a, e) = (self.c, &self.t, item.a, item.e);
        let px = |v| self.px(v);
        let icon = Rect {
            left: a.left + px(10),
            right: a.left + px(50),
            ..a
        };
        self.icon(item, middle(icon, px(40)));
        let middle = a.top + a.height() / 2;
        let words = Rect {
            left: a.left + px(62),
            right: a.right - px(10),
            top: middle - px(21),
            bottom: middle,
        };
        let below = Rect {
            top: middle,
            bottom: middle + px(19),
            ..words
        };
        if let Some(Extra::Drive { free, total, kind }) = e.extra.as_deref() {
            if *total > 0 {
                let words = Rect {
                    top: words.top - px(4),
                    bottom: words.bottom - px(5),
                    ..words
                };
                self.name(item, words, false);
                let track = Rect {
                    top: middle - px(1),
                    bottom: middle + px(4),
                    ..words
                };
                self.meter(track, 1.0 - *free as f32 / *total as f32);
                let below = Rect {
                    top: middle + px(6),
                    bottom: middle + px(24),
                    ..words
                };
                let text = format!("{} free of {}", size_text(*free), size_text(*total));
                c.text(&text, below, Align::Left, Font::Small, t.muted);
                return;
            }
            self.name(item, words, false);
            c.text(kind, below, Align::Left, Font::Small, t.muted);
            return;
        }
        self.name(item, words, false);
        let text = if let Some(kind) = e.network_kind() {
            kind.to_string()
        } else if e.path.is_some() {
            // On the home page and in lists from several folders.
            parent(item.path).map_or(String::new(), |p| {
                let last = leaf(&p).to_string();
                parent(&p).map_or(last.clone(), |up| format!("{} › {last}", leaf(&up)))
            })
        } else if e.is_folder() {
            self.app.kind(e).to_string()
        } else {
            format!("{}  ·  {}", self.app.kind(e), size_text(e.size))
        };
        c.text(
            &text,
            below,
            Align::Left,
            Font::Small,
            t.muted.fade(item.opacity),
        );
    }

    fn grid(&self, item: &Drawn<'_>, view: View) {
        let a = item.a;
        let px = |v| self.px(v);
        let size = px(view.cell(false).1);
        let left = a.left + (a.width() - size) / 2;
        let icon = Rect {
            left,
            top: a.top + px(10),
            right: left + size,
            bottom: a.top + px(10) + size,
        };
        self.icon(item, icon);
        let words = Rect {
            left: a.left + px(8),
            top: icon.bottom + px(6),
            right: a.right - px(8),
            bottom: a.bottom - px(4),
        };
        self.name(item, words, true);
    }

    // ---- Preview and status ----

    fn preview(&self) {
        let (c, t, chrome) = (self.c, &self.t, &self.state.chrome);
        let px = |v| self.px(v);
        let room = preview_room(chrome);
        let Some(shown) = &self.state.preview else {
            let a = Rect {
                top: room.top + room.height() / 2,
                bottom: room.bottom,
                ..room
            };
            let text = "Select a file to see what is in it";
            return c.paragraph(text, a, Align::Centre, Font::Normal, t.muted);
        };
        let path = || shown.path.clone();
        let icon = self.app.icons.get(&shown.entry, path, px(96));
        shown.draw(c, t, self.dpi, room, icon, self.media_look());
        let mut top = room.bottom + px(10);
        let line = Rect {
            top,
            bottom: top + px(22),
            ..room
        };
        c.text(&shown.entry.name, line, Align::Left, Font::Strong, t.text);
        top += px(26);
        for (name, value) in shown.facts() {
            let line = Rect {
                top,
                bottom: top + px(20),
                ..room
            };
            if line.bottom > chrome.preview.bottom {
                break;
            }
            c.text(name, line, Align::Left, Font::Small, t.muted);
            let value_area = Rect {
                left: line.left + px(84),
                ..line
            };
            c.text(&value, value_area, Align::Left, Font::Small, t.text);
            top += px(21);
        }
    }

    fn media_look(&self) -> MediaLook {
        let hot = match self.state.hover {
            Some(Hit::Media(part)) => Some(part),
            _ => None,
        };
        MediaLook {
            hot,
            muted: self.app.muted.get(),
        }
    }

    /// The large preview over the whole window.
    fn peek(&self) {
        let (c, t) = (self.c, &self.t);
        let px = |v| self.px(v);
        let (width, height) = self.state.chrome.size;
        let all = Rect {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        c.fill(all, 0.0, Colour(0x000000, 0.55));
        let (card, room) = peek_room(&self.state.chrome);
        c.fill(card, px(10) as f32, t.panel);
        c.outline(card, px(10) as f32, px(1).max(1) as f32, t.active);
        let Some(shown) = &self.state.preview else {
            return;
        };
        let title = Rect {
            left: card.left + px(18),
            top: card.top + px(8),
            right: card.right - px(18),
            bottom: card.top + px(40),
        };
        c.text(&shown.entry.name, title, Align::Left, Font::Strong, t.text);
        let facts: Vec<String> = shown.facts().into_iter().take(3).map(|f| f.1).collect();
        c.text(
            &facts.join("   "),
            title,
            Align::Right,
            Font::Small,
            t.muted,
        );
        let path = || shown.path.clone();
        let icon = self.app.icons.get(&shown.entry, path, px(96));
        shown.draw(c, t, self.dpi, room, icon, self.media_look());
    }

    fn status(&self) {
        let (c, t, a) = (self.c, &self.t, self.state.chrome.status);
        let px = |v| self.px(v);
        let line = Rect {
            bottom: a.top + px(1).max(1),
            ..a
        };
        c.fill(line, 0.0, t.hover);
        let words = Rect {
            left: a.left + px(14),
            right: a.right - px(90),
            ..a
        };
        if let Some(message) = &self.state.message {
            return c.text(message, words, Align::Left, Font::Small, t.danger);
        }
        let Some(pane) = self.state.pane() else {
            return;
        };
        let items = |n: usize| match n {
            1 => "1 item".to_string(),
            n => format!("{} items", thousands(n as u64)),
        };
        let mut parts = vec![items(pane.shown.len())];
        let left_out = pane.entries.len() - pane.shown.len();
        if left_out > 0 && pane.ready() {
            parts.push(format!("{} not shown", thousands(left_out as u64)));
        }
        let selected = pane.selected();
        if !selected.is_empty() {
            let known = selected
                .iter()
                .all(|e| !e.is_folder() || e.size > 0 || pane.place == Place::RecycleBin);
            let total: u64 = selected.iter().map(|e| e.size).sum();
            let mut text = format!("{} selected", thousands(selected.len() as u64));
            if known || total > 0 {
                text.push_str(&format!(", {}", size_text(total)));
            }
            parts.push(text);
        }
        if pane.loading {
            parts.push(
                match pane.place {
                    Place::Search { .. } => "Searching…",
                    _ => "Loading…",
                }
                .into(),
            );
        }
        match self.app.running() {
            0 => {}
            1 => parts.push("Working…".into()),
            n => parts.push(format!("{n} tasks running")),
        }
        c.text(
            &parts.join("     "),
            words,
            Align::Left,
            Font::Small,
            t.muted,
        );
    }
}

/// One item with everything its drawing needs.
struct Drawn<'a> {
    e: &'a Entry,
    path: &'a str,
    a: Rect,
    opacity: f32,
    extensions: bool,
    pane: u64,
}
