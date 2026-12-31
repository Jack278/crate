//! Crate's own menus. They look the same everywhere, and take the place of the
//! ones Windows draws.
//!
//! `show` works like `TrackPopupMenu`: it returns once something was chosen or
//! the menu was closed. Messages keep flowing meanwhile, so the caller must not
//! hold a borrow that its own window procedure needs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::layout::{scale, Rect};
use crate_win::draw::{glyph, Align, Canvas, Colour, Factory, Font, Image, Painter};
use crate_win::driver;
use crate_win::monitor::{self, Monitor};
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, Modal, OwnedWindow, Window};

pub const MENU_CLASS: &str = "Crate.Menu";
/// Asks an open menu where an item is, counted as in the window's title. The
/// answer is the middle of it: y in the upper 16 bits, x in the lower. This is
/// for testing tools.
pub const WHERE_MESSAGE: &str = "Crate.Menu.Where";

const ROW: i32 = 32;
const LINE: i32 = 9;
const HEADING: i32 = 28;
const STRIP: i32 = 56;
const STRIP_BUTTON: i32 = 64;
const PAD: i32 = 5;
const ICON: i32 = 16;
const LEAST_WIDTH: i32 = 200;
const MOST_WIDTH: i32 = 460;
/// How long the mouse rests on a row before its submenu opens, in ticks.
const OPEN_TICKS: u32 = 6;

/// `None` means that the contents are not known yet.
type Load<T> = Rc<dyn Fn() -> Option<Vec<Entry<T>>>>;

enum Then<T> {
    Choose(T),
    Open(Load<T>),
}

pub struct Item<T> {
    text: String,
    shortcut: String,
    glyph: &'static str,
    icon: Option<Rc<Image>>,
    colour: Option<Colour>,
    enabled: bool,
    danger: bool,
    then: Then<T>,
}

impl<T> Item<T> {
    fn made(text: impl Into<String>, then: Then<T>) -> Self {
        Self {
            text: text.into(),
            shortcut: String::new(),
            glyph: "",
            icon: None,
            colour: None,
            enabled: true,
            danger: false,
            then,
        }
    }

    pub fn new(text: impl Into<String>, choice: T) -> Self {
        Self::made(text, Then::Choose(choice))
    }

    /// An item that opens a menu of its own. The contents are only made when
    /// they are needed, every time the submenu opens.
    pub fn sub(text: impl Into<String>, load: impl Fn() -> Vec<Entry<T>> + 'static) -> Self {
        Self::later(text, move || Some(load()))
    }

    /// Like `sub`, for contents that take a while. The submenu says so and asks
    /// again until `load` has them, and the menu can be used meanwhile.
    pub fn later(
        text: impl Into<String>,
        load: impl Fn() -> Option<Vec<Entry<T>>> + 'static,
    ) -> Self {
        Self::made(text, Then::Open(Rc::new(load)))
    }

    pub fn glyph(mut self, glyph: &'static str) -> Self {
        self.glyph = glyph;
        self
    }

    /// A picture in place of the symbol.
    pub fn icon(mut self, icon: Option<Rc<Image>>) -> Self {
        self.icon = icon;
        self
    }

    /// Draw the symbol in this colour.
    pub fn colour(mut self, colour: Colour) -> Self {
        self.colour = Some(colour);
        self
    }

    /// The keys that do the same. Shown, not handled.
    pub fn keys(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = shortcut.into();
        self
    }

    pub fn tick(self, on: bool) -> Self {
        if on {
            self.glyph(glyph::TICK)
        } else {
            self
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Something that cannot be taken back. Turns red under the mouse.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

pub enum Entry<T> {
    Item(Item<T>),
    /// A row of buttons with a symbol above a short name.
    Strip(Vec<Item<T>>),
    Heading(String),
    Line,
}

impl<T> From<Item<T>> for Entry<T> {
    fn from(item: Item<T>) -> Self {
        Entry::Item(item)
    }
}

/// Where a menu opens.
#[derive(Debug, Clone, Copy)]
pub enum At {
    Mouse,
    /// Below this part of the screen, or above it if there is no room.
    Under(Rect),
    /// At this point on the screen.
    Point(i32, i32),
}

/// Inside this module a choice is a number, so that only the thin layer around
/// it is compiled again for every type of choice.
type Values<T> = Rc<RefCell<Vec<Option<T>>>>;

fn lower<T: 'static>(entries: Vec<Entry<T>>, values: &Values<T>) -> Vec<Entry<usize>> {
    let item = |i: Item<T>| Item {
        then: match i.then {
            Then::Choose(value) => {
                let mut values = values.borrow_mut();
                values.push(Some(value));
                Then::Choose(values.len() - 1)
            }
            Then::Open(load) => {
                let values = values.clone();
                Then::Open(Rc::new(move || Some(lower(load()?, &values))))
            }
        },
        text: i.text,
        shortcut: i.shortcut,
        glyph: i.glyph,
        icon: i.icon,
        colour: i.colour,
        enabled: i.enabled,
        danger: i.danger,
    };
    entries
        .into_iter()
        .map(|e| match e {
            Entry::Item(i) => Entry::Item(item(i)),
            Entry::Strip(items) => Entry::Strip(items.into_iter().map(item).collect()),
            Entry::Heading(text) => Entry::Heading(text),
            Entry::Line => Entry::Line,
        })
        .collect()
}

/// Remove lines that separate nothing.
fn tidy<T>(entries: Vec<Entry<T>>) -> Vec<Entry<T>> {
    let mut out: Vec<Entry<T>> = Vec::with_capacity(entries.len());
    for e in entries {
        let line = matches!(e, Entry::Line);
        if line && matches!(out.last(), None | Some(Entry::Line)) {
            continue;
        }
        out.push(e);
    }
    if matches!(out.last(), Some(Entry::Line)) {
        out.pop();
    }
    out
}

/// Show a menu and wait. `None` means it was closed without choosing.
pub fn show<T: 'static>(
    factory: &Factory,
    theme: Theme,
    owner: &Window,
    at: At,
    entries: Vec<Entry<T>>,
) -> Option<T> {
    let values: Values<T> = Rc::default();
    let entries = lower(entries, &values);
    let chosen = run(factory, theme, owner, at, entries)?;
    let value = values.borrow_mut().get_mut(chosen)?.take();
    value
}

/// Something in an open menu that can be pointed at.
struct Spot {
    /// In pixels, from the top of the menu before scrolling.
    area: Rect,
    row: usize,
    /// Which button of a strip.
    button: usize,
}

/// What a submenu needs to replace itself once its contents are known.
struct Waiting {
    load: Load<usize>,
    anchor: Rect,
    /// The keyboard goes to its first item then.
    with_keys: bool,
}

/// One open menu window. Submenus are further levels.
struct Level {
    entries: Vec<Entry<usize>>,
    spots: Vec<Spot>,
    /// The spot under the mouse, or that the arrow keys moved to.
    hot: Option<usize>,
    /// The spot whose submenu is open.
    open: Option<usize>,
    waiting: Option<Waiting>,
    scroll: i32,
    /// Everything, and as much of it as fits on the screen.
    height: i32,
    shown: i32,
    /// Last, so that everything else outlives the messages it still gets.
    window: Option<OwnedWindow>,
}

impl Level {
    fn item(&self, spot: usize) -> Option<&Item<usize>> {
        let spot = self.spots.get(spot)?;
        match self.entries.get(spot.row)? {
            Entry::Item(item) => Some(item),
            Entry::Strip(items) => items.get(spot.button),
            _ => None,
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        self.spots
            .iter()
            .position(|s| s.area.contains(x, y + self.scroll))
    }

    fn redraw(&self) {
        if let Some(window) = &self.window {
            window.redraw();
        }
    }
}

struct Session {
    owner: Window,
    factory: Factory,
    theme: Theme,
    monitor: Monitor,
    levels: RefCell<Vec<Level>>,
    chosen: Cell<Option<usize>>,
    done: Cell<bool>,
    /// How long the mouse has rested on the same spot.
    rested: Cell<u32>,
}

fn run(
    factory: &Factory,
    theme: Theme,
    owner: &Window,
    at: At,
    entries: Vec<Entry<usize>>,
) -> Option<usize> {
    let mouse = window::cursor();
    let point = match at {
        At::Mouse => mouse,
        At::Under(area) => (area.left, area.top),
        At::Point(x, y) => (x, y),
    };
    let monitors = monitor::all();
    let on = |m: &&Monitor| m.area.contains(point.0, point.1);
    let monitor = *monitors.iter().find(on).or(monitors.first())?;
    // First of all, because becoming active brings a window to the front, and a
    // taskbar would then cover a menu that is open already.
    owner.focus();
    let session = Rc::new(Session {
        owner: *owner,
        factory: factory.clone(),
        theme,
        monitor,
        levels: RefCell::default(),
        chosen: Cell::new(None),
        done: Cell::new(false),
        rested: Cell::new(0),
    });
    let anchor = match at {
        At::Under(area) => area,
        _ => Rect {
            left: point.0,
            top: point.1,
            right: point.0,
            bottom: point.1,
        },
    };
    session.push(entries, anchor, false)?;
    let ours = |w: &Window| {
        let levels = session.levels.borrow();
        levels.iter().any(|l| l.window.as_deref() == Some(w))
    };
    window::run_modal(owner, ours, |event| {
        match event {
            Modal::Left => session.done.set(true),
            Modal::Key(key) => session.key(key),
            Modal::Tick => session.tick(),
        }
        !session.done.get()
    });
    session.close_from(0);
    session.chosen.get()
}

impl Session {
    fn px(&self, v: i32) -> i32 {
        scale(v, self.monitor.dpi)
    }

    /// Open one more menu next to `anchor`.
    fn push(self: &Rc<Self>, entries: Vec<Entry<usize>>, anchor: Rect, beside: bool) -> Option<()> {
        let entries = tidy(entries);
        if entries.is_empty() {
            return None;
        }
        let px = |v| self.px(v);
        let measure = |text: &str| {
            let size = self.factory.measure(text, Font::Normal, self.monitor.dpi);
            size.map_or(0, |s| s.0)
        };
        let mut width = px(LEAST_WIDTH);
        for entry in &entries {
            width = width.max(match entry {
                Entry::Item(i) => {
                    let keys = match i.shortcut.is_empty() {
                        true => 0,
                        false => measure(&i.shortcut) + px(28),
                    };
                    px(2 * PAD + 76) + measure(&i.text) + keys
                }
                Entry::Strip(items) => px(2 * PAD + STRIP_BUTTON * items.len() as i32),
                _ => 0,
            });
        }
        let width = width.min(px(MOST_WIDTH));

        let mut spots = Vec::new();
        let mut y = px(PAD);
        for (row, entry) in entries.iter().enumerate() {
            let height = px(match entry {
                Entry::Item(_) => ROW,
                Entry::Strip(_) => STRIP,
                Entry::Heading(_) => HEADING,
                Entry::Line => LINE,
            });
            let area = Rect {
                left: px(PAD),
                top: y,
                right: width - px(PAD),
                bottom: y + height,
            };
            match entry {
                Entry::Item(_) => spots.push(Spot {
                    area,
                    row,
                    button: 0,
                }),
                Entry::Strip(items) => {
                    let each = area.width() / items.len().max(1) as i32;
                    spots.extend((0..items.len()).map(|button| {
                        let left = area.left + each * button as i32;
                        Spot {
                            area: Rect {
                                left,
                                right: left + each,
                                ..area
                            },
                            row,
                            button,
                        }
                    }));
                }
                _ => {}
            }
            y += height;
        }
        let height = y + px(PAD);

        let screen = self.monitor.area;
        let shown = height.min(screen.height() - px(16));
        let edge = px(4);
        let (left, top) = if beside {
            let right = anchor.right - px(3);
            let left = if right + width > screen.right - edge {
                anchor.left - width + px(3)
            } else {
                right
            };
            (left, anchor.top - px(PAD))
        } else {
            let below = anchor.bottom;
            let top = if below + shown > screen.bottom - edge {
                anchor.top - shown
            } else {
                below
            };
            (anchor.left, top)
        };
        let left = left
            .min(screen.right - edge - width)
            .max(screen.left + edge);
        let top = top.min(screen.bottom - edge - shown).max(screen.top + edge);
        let area = Rect {
            left,
            top,
            right: left + width,
            bottom: top + shown,
        };

        let depth = self.levels.borrow().len();
        // Testing tools and screen readers can read this.
        let title = title(&entries);
        self.levels.borrow_mut().push(Level {
            entries,
            spots,
            hot: None,
            open: None,
            waiting: None,
            scroll: 0,
            height,
            shown,
            window: None,
        });
        let handler = Rc::new(LevelHandler {
            session: self.clone(),
            depth,
            painter: Painter::default(),
            where_message: window::registered_message(WHERE_MESSAGE),
        });
        let composited = self.factory.composited();
        let window = window::create(MENU_CLASS, Kind::Toast, area, composited, handler);
        let Ok(window) = window else {
            self.levels.borrow_mut().pop();
            return None;
        };
        window.set_title(&title);
        // Windows keeps a window in front of its owner, whatever happens to
        // the order of the two.
        window.set_owner(&self.owner);
        window.show_at(area);
        if let Some(level) = self.levels.borrow_mut().get_mut(depth) {
            level.window = Some(window);
        }
        Some(())
    }

    /// Close the menu at this depth and everything it opened.
    fn close_from(&self, depth: usize) {
        while self.levels.borrow().len() > depth {
            // Destroying a window sends it messages, so let go of the list first.
            let level = self.levels.borrow_mut().pop();
            drop(level);
        }
        let mut levels = self.levels.borrow_mut();
        if let Some(parent) = levels.last_mut() {
            parent.open = None;
            parent.redraw();
        }
    }

    fn point_at(&self, depth: usize, spot: Option<usize>) {
        let mut levels = self.levels.borrow_mut();
        if let Some(level) = levels.get_mut(depth) {
            if level.hot != spot {
                level.hot = spot;
                self.rested.set(0);
                level.redraw();
            }
        }
    }

    /// Choose something, or open the submenu behind it.
    fn activate(self: &Rc<Self>, depth: usize, spot: usize, with_keys: bool) {
        let already = {
            let levels = self.levels.borrow();
            let Some(level) = levels.get(depth) else {
                return;
            };
            let Some(item) = level.item(spot).filter(|i| i.enabled) else {
                return;
            };
            if let Then::Choose(value) = item.then {
                self.chosen.set(Some(value));
                self.done.set(true);
                return;
            }
            level.open == Some(spot)
        };
        if !already {
            self.open(depth, spot);
        }
        if with_keys {
            self.step_in(depth + 1);
        }
    }

    fn open(self: &Rc<Self>, depth: usize, spot: usize) {
        self.close_from(depth + 1);
        let found = {
            let mut levels = self.levels.borrow_mut();
            levels.get_mut(depth).and_then(|level| {
                let load = match &level.item(spot)?.then {
                    Then::Open(load) => load.clone(),
                    Then::Choose(_) => return None,
                };
                let area = level.spots.get(spot)?.area;
                let row = Rect {
                    left: 0,
                    top: area.top - level.scroll,
                    right: area.right + self.px(PAD),
                    bottom: area.bottom - level.scroll,
                };
                let anchor = level.window.as_ref()?.rect_to_screen(row);
                level.open = Some(spot);
                Some((load, anchor))
            })
        };
        // Loading may show windows of its own, so nothing is borrowed here.
        let Some((load, anchor)) = found else {
            return;
        };
        let loaded = load();
        let waits = loaded.is_none();
        let entries = loaded.unwrap_or_else(|| {
            let soon = Item::new("Loading…", usize::MAX).enabled(false);
            vec![soon.into()]
        });
        if self.push(entries, anchor, true).is_none() {
            self.close_from(depth + 1);
        } else if waits {
            if let Some(level) = self.levels.borrow_mut().last_mut() {
                level.waiting = Some(Waiting {
                    load,
                    anchor,
                    with_keys: false,
                });
            }
        }
    }

    /// Fill the last submenu if its contents have arrived.
    fn fill_waiting(self: &Rc<Self>) {
        let load = {
            let levels = self.levels.borrow();
            let waiting = levels.last().and_then(|l| l.waiting.as_ref());
            waiting.map(|w| w.load.clone())
        };
        let Some(entries) = load.and_then(|load| load()) else {
            return;
        };
        // Only submenus wait, so there is always a menu above.
        let (waiting, depth, parent) = {
            let mut levels = self.levels.borrow_mut();
            let depth = levels.len().saturating_sub(1);
            let waiting = levels.last_mut().and_then(|l| l.waiting.take());
            let Some(waiting) = waiting.filter(|_| depth > 0) else {
                return;
            };
            (waiting, depth, levels[depth - 1].open)
        };
        self.close_from(depth);
        if self.push(entries, waiting.anchor, true).is_none() {
            return;
        }
        // The row above stays marked, as it was.
        if let Some(above) = self.levels.borrow_mut().get_mut(depth - 1) {
            above.open = parent;
        }
        if waiting.with_keys {
            self.step_in(depth);
        }
    }

    /// Move the keyboard into a submenu that has just opened.
    fn step_in(&self, depth: usize) {
        if let Some(level) = self.levels.borrow_mut().get_mut(depth) {
            if let Some(waiting) = &mut level.waiting {
                waiting.with_keys = true;
                return;
            }
        }
        let first =
            self.levels.borrow().get(depth).and_then(|l| {
                (0..l.spots.len()).find(|&i| l.item(i).is_some_and(|item| item.enabled))
            });
        self.point_at(depth, first);
    }

    fn tick(self: &Rc<Self>) {
        self.fill_waiting();
        self.rested.set(self.rested.get() + 1);
        if self.rested.get() != OPEN_TICKS {
            return;
        }
        // The mouse has come to rest. Open what it is on, or close a submenu
        // that it has left.
        let (x, y) = window::cursor();
        let under = {
            let levels = self.levels.borrow();
            levels.iter().enumerate().rev().find_map(|(depth, l)| {
                let window = l.window.as_deref()?;
                let (x, y) = window
                    .area()
                    .contains(x, y)
                    .then(|| window.to_client(x, y))?;
                let spot = l.at(x, y)?;
                let opens = matches!(l.item(spot)?.then, Then::Open(_));
                Some((depth, spot, opens && l.item(spot)?.enabled, l.open))
            })
        };
        match under {
            Some((depth, spot, true, open)) if open != Some(spot) => self.open(depth, spot),
            Some((depth, _, false, Some(_))) => self.close_from(depth + 1),
            _ => {}
        }
    }

    fn key(self: &Rc<Self>, key: Key) {
        let depth = self.levels.borrow().len().saturating_sub(1);
        let hot = self.levels.borrow().get(depth).and_then(|l| l.hot);
        match key {
            Key::Escape if depth == 0 => self.done.set(true),
            Key::Escape => self.close_from(depth),
            Key::Left if depth > 0 && !self.in_strip(depth, hot) => self.close_from(depth),
            Key::Left => self.sideways(depth, hot, -1),
            Key::Right if self.in_strip(depth, hot) => self.sideways(depth, hot, 1),
            Key::Right | Key::Enter | Key::Space => {
                if let Some(hot) = hot {
                    let opens = {
                        let levels = self.levels.borrow();
                        let item = levels.get(depth).and_then(|l| l.item(hot));
                        item.is_some_and(|i| matches!(i.then, Then::Open(_)))
                    };
                    if opens || key != Key::Right {
                        self.activate(depth, hot, true);
                    }
                }
            }
            Key::Down => self.step(depth, hot, 1),
            Key::Up => self.step(depth, hot, -1),
            Key::Home => self.step(depth, None, 1),
            Key::End => self.step(depth, None, -1),
            Key::Letter(letter) => self.jump(depth, hot, letter),
            _ => {}
        }
    }

    fn in_strip(&self, depth: usize, hot: Option<usize>) -> bool {
        let levels = self.levels.borrow();
        let level = levels.get(depth);
        level
            .zip(hot)
            .and_then(|(l, hot)| l.entries.get(l.spots.get(hot)?.row))
            .is_some_and(|e| matches!(e, Entry::Strip(_)))
    }

    /// Move along a strip.
    fn sideways(&self, depth: usize, hot: Option<usize>, by: i32) {
        let next = {
            let levels = self.levels.borrow();
            let Some((level, hot)) = levels.get(depth).zip(hot) else {
                return;
            };
            let row = level.spots[hot].row;
            let mut at = hot as i32 + by;
            loop {
                let Some(spot) = usize::try_from(at).ok().filter(|&i| i < level.spots.len()) else {
                    return;
                };
                if level.spots[spot].row != row {
                    return;
                }
                if level.item(spot).is_some_and(|i| i.enabled) {
                    break spot;
                }
                at += by;
            }
        };
        self.point_at(depth, Some(next));
    }

    /// Move up or down by a row, going round at the ends.
    fn step(&self, depth: usize, hot: Option<usize>, by: i32) {
        let next = {
            let levels = self.levels.borrow();
            let Some(level) = levels.get(depth) else {
                return;
            };
            let count = level.spots.len() as i32;
            let row = hot.map(|h| level.spots[h].row);
            let start = match (hot, by > 0) {
                (Some(hot), _) => hot as i32,
                (None, true) => -1,
                (None, false) => count,
            };
            (1..=count)
                .map(|n| (start + by * n).rem_euclid(count) as usize)
                .find(|&i| {
                    Some(level.spots[i].row) != row && level.item(i).is_some_and(|i| i.enabled)
                })
        };
        if next.is_some() {
            self.point_at(depth, next);
            self.reveal(depth);
        }
    }

    /// Go to the next item that starts with a letter. The only one is chosen.
    fn jump(self: &Rc<Self>, depth: usize, hot: Option<usize>, letter: char) {
        let matching: Vec<usize> = {
            let levels = self.levels.borrow();
            let Some(level) = levels.get(depth) else {
                return;
            };
            (0..level.spots.len())
                .filter(|&i| {
                    level.item(i).is_some_and(|item| {
                        let first = item.text.chars().next();
                        item.enabled && first.is_some_and(|c| c.eq_ignore_ascii_case(&letter))
                    })
                })
                .collect()
        };
        match matching[..] {
            [] => {}
            [only] => self.activate(depth, only, true),
            _ => {
                let next = matching.iter().find(|&&i| Some(i) > hot);
                self.point_at(depth, next.or(matching.first()).copied());
                self.reveal(depth);
            }
        }
    }

    /// Scroll until the current item can be seen.
    fn reveal(&self, depth: usize) {
        let mut levels = self.levels.borrow_mut();
        let Some(level) = levels.get_mut(depth) else {
            return;
        };
        let Some(area) = level.hot.and_then(|h| level.spots.get(h)).map(|s| s.area) else {
            return;
        };
        let pad = scale(PAD, self.monitor.dpi);
        level.scroll = level
            .scroll
            .min(area.top - pad)
            .max(area.bottom + pad - level.shown);
        level.redraw();
    }

    fn draw(&self, c: &Canvas, depth: usize) {
        let levels = self.levels.borrow();
        let Some(level) = levels.get(depth) else {
            return;
        };
        let t = &self.theme;
        let px = |v| self.px(v);
        let right = level.spots.iter().map(|s| s.area.right).max().unwrap_or(0);
        let mut y = px(PAD) - level.scroll;
        for entry in &level.entries {
            let height = px(match entry {
                Entry::Line => LINE,
                Entry::Heading(_) => HEADING,
                Entry::Strip(_) => STRIP,
                Entry::Item(_) => ROW,
            });
            let area = Rect {
                left: px(PAD),
                top: y,
                right,
                bottom: y + height,
            };
            match entry {
                Entry::Line => {
                    let middle = y + height / 2;
                    let line = Rect {
                        left: px(PAD + 6),
                        right: right - px(6),
                        top: middle,
                        bottom: middle + px(1).max(1),
                    };
                    c.fill(line, 0.0, t.field);
                }
                Entry::Heading(text) => {
                    let words = Rect {
                        left: area.left + px(12),
                        ..area
                    };
                    c.text(text, words, Align::Left, Font::Small, t.muted);
                }
                _ => {}
            }
            y += height;
        }
        for (i, spot) in level.spots.iter().enumerate() {
            let Some(item) = level.item(i) else { continue };
            let area = Rect {
                top: spot.area.top - level.scroll,
                bottom: spot.area.bottom - level.scroll,
                ..spot.area
            };
            let strip = matches!(level.entries[spot.row], Entry::Strip(_));
            self.draw_item(
                c,
                item,
                area,
                strip,
                level.hot == Some(i),
                level.open == Some(i),
            );
        }
    }

    fn draw_item(
        &self,
        c: &Canvas,
        item: &Item<usize>,
        area: Rect,
        strip: bool,
        hot: bool,
        open: bool,
    ) {
        let t = &self.theme;
        let px = |v| self.px(v);
        let mut colour = t.text;
        if !item.enabled {
            colour = t.muted.fade(0.5);
        } else if hot || open {
            let fill = if item.danger {
                t.danger.fade(0.16)
            } else {
                t.hover
            };
            c.fill(area.inset(px(1)), px(5) as f32, fill);
            if item.danger {
                colour = t.danger;
            }
        }
        let size = px(ICON);
        if strip {
            let picture = Rect {
                top: area.top + px(7),
                bottom: area.top + px(31),
                ..area
            };
            c.text(item.glyph, picture, Align::Centre, Font::Icon, colour);
            let words = Rect {
                top: area.top + px(32),
                bottom: area.bottom - px(5),
                ..area
            };
            let quiet = if hot && item.enabled { colour } else { t.muted };
            let quiet = if item.enabled { quiet } else { colour };
            c.text(&item.text, words, Align::Centre, Font::Small, quiet);
            return;
        }
        let picture = Rect {
            left: area.left + px(9),
            right: area.left + px(9) + size,
            top: area.top + (area.height() - size) / 2,
            bottom: area.top + (area.height() + size) / 2,
        };
        match &item.icon {
            Some(image) => c.image(image, picture, if item.enabled { 1.0 } else { 0.4 }),
            None => {
                let roomy = picture.inset(-px(4));
                let colour = match item.colour {
                    Some(own) if item.enabled => own,
                    _ => colour,
                };
                c.text(item.glyph, roomy, Align::Centre, Font::Icon, colour);
            }
        }
        let words = Rect {
            left: area.left + px(36),
            right: area.right - px(12),
            ..area
        };
        let keys = match item.shortcut.is_empty() {
            true => 0,
            false => c.width(&item.shortcut, Font::Small) + px(12),
        };
        let opens = matches!(item.then, Then::Open(_));
        let name = Rect {
            right: words.right - if opens { px(16) } else { keys },
            ..words
        };
        c.text(&item.text, name, Align::Left, Font::Normal, colour);
        if opens {
            c.text(glyph::NEXT, words, Align::Right, Font::SmallIcon, t.muted);
        } else if keys > 0 {
            c.text(&item.shortcut, words, Align::Right, Font::Small, t.muted);
        }
    }
}

/// What a menu says, with bars between the items.
fn title(entries: &[Entry<usize>]) -> String {
    let words = |e: &Entry<usize>| match e {
        Entry::Item(item) => item.text.clone(),
        Entry::Strip(items) => {
            let names: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
            names.join(" | ")
        }
        _ => String::new(),
    };
    let all: Vec<String> = entries
        .iter()
        .map(words)
        .filter(|w| !w.is_empty())
        .collect();
    all.join(" | ")
}

/// Click an item of an open menu by its name, for tests. False if the menu has
/// no such item. The menu may belong to another process.
pub fn click_item(menu: &Window, name: &str) -> bool {
    let at = driver::title(menu).split(" | ").position(|t| t == name);
    let message = window::registered_message(WHERE_MESSAGE);
    let Some(spot) = at.and_then(|at| driver::ask(menu, message, at, 0)) else {
        return false;
    };
    let (x, y) = ((spot & 0xffff) as i32, (spot >> 16) as i32);
    driver::click(menu, x, y, false);
    true
}

struct LevelHandler {
    session: Rc<Session>,
    depth: usize,
    painter: Painter,
    where_message: u32,
}

impl Handler for LevelHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let s = &self.session;
        let at = |x, y| {
            let levels = s.levels.borrow();
            levels.get(self.depth).and_then(|l| l.at(x, y))
        };
        match message {
            Message::Paint => {
                let (dpi, back) = (s.monitor.dpi, s.theme.menu);
                let _ = self
                    .painter
                    .paint(&s.factory, window, dpi, back, |c| s.draw(c, self.depth));
            }
            Message::MouseMove { x, y } => {
                window::set_pointer(window::Pointer::Arrow);
                let spot = at(x, y);
                s.point_at(self.depth, spot);
            }
            Message::MouseLeave => {
                // The row of an open submenu stays marked by itself.
                s.point_at(self.depth, None);
            }
            // The right button works too, as in every Windows menu.
            Message::LeftUp { x, y } | Message::RightUp { x, y } => {
                if let Some(spot) = at(x, y) {
                    s.activate(self.depth, spot, false);
                }
            }
            Message::Wheel { delta, .. } => {
                let mut levels = s.levels.borrow_mut();
                let level = levels.get_mut(self.depth)?;
                let by = delta * s.px(ROW) * 2 / 120;
                let most = (level.height - level.shown).max(0);
                level.scroll = (level.scroll - by).clamp(0, most);
                level.redraw();
            }
            Message::Other { id, wparam, .. } if id == self.where_message => {
                let levels = s.levels.borrow();
                let level = levels.get(self.depth)?;
                let area = level.spots.get(wparam)?.area;
                let x = (area.left + area.right) / 2;
                let y = (area.top + area.bottom) / 2 - level.scroll;
                return Some(((y as isize) << 16) | x as isize);
            }
            _ => return None,
        }
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_only_stay_between_items() {
        let item = |n| Entry::Item(Item::new("x", n));
        let menu = vec![
            Entry::Line,
            item(1),
            Entry::Line,
            Entry::Line,
            item(2),
            Entry::Line,
        ];
        let shape: Vec<bool> = tidy(menu)
            .iter()
            .map(|e| matches!(e, Entry::Line))
            .collect();
        assert_eq!(shape, [false, true, false]);
    }

    #[test]
    fn choices_survive_becoming_numbers() {
        let values: Values<&str> = Rc::default();
        let menu = vec![
            Entry::Strip(vec![Item::new("Cut", "cut"), Item::new("Copy", "copy")]),
            Item::sub("More", || vec![Item::new("Deep", "deep").into()]).into(),
        ];
        let menu = lower(menu, &values);
        assert_eq!(title(&menu), "Cut | Copy | More");
        let Entry::Item(Item {
            then: Then::Open(load),
            ..
        }) = &menu[1]
        else {
            panic!("the submenu is gone");
        };
        let Entry::Item(Item {
            then: Then::Choose(n),
            ..
        }) = &load().unwrap()[0]
        else {
            panic!("the item in the submenu is gone");
        };
        assert_eq!(values.borrow()[*n], Some("deep"));
    }
}
