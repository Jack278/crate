//! The panel that opens from the Spotlight icon: the pictures of the set, and
//! what the one under the mouse shows. A click puts a picture on the desktop.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate_common::layout::{popup_rect, scale, Rect};
use crate_common::settings::Edge;
use crate_common::spotlight::Picture;
use crate_win::draw::{glyph, Align, Canvas, Factory, Font, Image, Painter};
use crate_win::monitor::Monitor;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, OwnedWindow, Window};
use crate_win::Result;

use crate::spotlight::Shown;

// In units of 96 DPI.
const PAD: i32 = 14;
const GAP: i32 = 12;
/// The shape of the pictures, 16 to 9.
const CARD: (i32, i32) = (208, 117);
const FOOT: i32 = 32;
const COLUMNS: usize = 2;
const ROWS: usize = 2;
const MOST: usize = COLUMNS * ROWS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Card(usize),
    About,
}

pub struct Picker {
    window: OnceCell<OwnedWindow>,
    painter: Painter,
    factory: Factory,
    theme: Cell<Theme>,
    dpi: Cell<u32>,
    pictures: RefCell<Vec<Picture>>,
    chosen: Cell<Option<usize>>,
    /// Under the mouse, or picked with the arrow keys.
    hover: Cell<Option<Part>>,
    /// `None` until a picture has loaded.
    samples: RefCell<HashMap<String, Option<Image>>>,
    load: Box<dyn Fn(String, u32, u32)>,
    choose: Box<dyn Fn(String)>,
    about: Box<dyn Fn(String)>,
}

fn card(i: usize, dpi: u32) -> Rect {
    let px = |v| scale(v, dpi);
    let left = px(PAD) + (i % COLUMNS) as i32 * px(CARD.0 + GAP);
    let top = px(PAD) + (i / COLUMNS) as i32 * px(CARD.1 + GAP);
    Rect {
        left,
        top,
        right: left + px(CARD.0),
        bottom: top + px(CARD.1),
    }
}

/// The size of the panel. It never changes, so that nothing jumps when a set
/// has fewer pictures.
fn size(dpi: u32) -> (i32, i32) {
    let last = card(MOST - 1, dpi);
    let px = |v| scale(v, dpi);
    (last.right + px(PAD), last.bottom + px(FOOT + PAD))
}

/// The line below the pictures.
fn foot(dpi: u32) -> Rect {
    let px = |v| scale(v, dpi);
    let (width, height) = size(dpi);
    Rect {
        left: px(PAD),
        right: width - px(PAD),
        top: height - px(FOOT + PAD / 2),
        bottom: height - px(PAD / 2),
    }
}

fn about_button(dpi: u32) -> Rect {
    let foot = foot(dpi);
    Rect {
        left: foot.right - foot.height(),
        ..foot
    }
}

/// The picture that an arrow key leads to.
fn step(from: usize, key: Key, count: usize) -> usize {
    let to = match key {
        Key::Left => from.checked_sub(1),
        Key::Right => Some(from + 1),
        Key::Up => from.checked_sub(COLUMNS),
        Key::Down => Some(from + COLUMNS),
        _ => None,
    };
    to.filter(|to| *to < count).unwrap_or(from)
}

impl Picker {
    /// `load` gets a path and the size to load it in, and should answer with
    /// `receive`. `about` opens the page about a picture.
    pub fn new(
        factory: Factory,
        load: impl Fn(String, u32, u32) + 'static,
        choose: impl Fn(String) + 'static,
        about: impl Fn(String) + 'static,
    ) -> Result<Rc<Self>> {
        let composited = factory.composited();
        let picker = Rc::new(Self {
            window: OnceCell::new(),
            painter: Painter::default(),
            factory,
            theme: Cell::new(Theme::current()),
            dpi: Cell::new(96),
            pictures: RefCell::default(),
            chosen: Cell::new(None),
            hover: Cell::new(None),
            samples: RefCell::default(),
            load: Box::new(load),
            choose: Box::new(choose),
            about: Box::new(about),
        });
        let handler = Rc::new(PickerHandler(Rc::downgrade(&picker)));
        let window = window::create(
            "Crate.Spotlight",
            Kind::Panel,
            Rect::default(),
            composited,
            handler,
        )?;
        let _ = picker.window.set(window);
        Ok(picker)
    }

    /// Open next to `icon`, which is in screen pixels.
    pub fn open(&self, shown: &Shown, icon: Rect, monitor: Monitor, theme: Theme) {
        let Some(window) = self.window.get() else {
            return;
        };
        self.theme.set(theme);
        if self.dpi.replace(monitor.dpi) != monitor.dpi {
            self.samples.take();
        }
        self.hover.set(None);
        self.update(shown);
        let size = size(monitor.dpi);
        let gap = scale(8, monitor.dpi);
        let edge = if icon.right + size.0 + gap * 2 <= monitor.work.right {
            Edge::Left
        } else {
            Edge::Right
        };
        window.show_at(popup_rect(icon, size, monitor.work, edge, gap));
        window.focus();
    }

    /// Another set, or another picture on the desktop.
    pub fn update(&self, shown: &Shown) {
        let pictures: Vec<Picture> = shown.pictures.iter().take(MOST).cloned().collect();
        self.chosen.set(shown.chosen);
        let mut samples = self.samples.borrow_mut();
        samples.retain(|path, _| pictures.iter().any(|p| p.path == *path));
        let (w, h) = (
            card(0, self.dpi.get()).width(),
            card(0, self.dpi.get()).height(),
        );
        for p in &pictures {
            if !samples.contains_key(&p.path) {
                samples.insert(p.path.clone(), None);
                (self.load)(p.path.clone(), w as u32, h as u32);
            }
        }
        drop(samples);
        self.pictures.replace(pictures);
        self.redraw();
    }

    pub fn receive(&self, path: String, image: Option<Image>) {
        if let Some(sample) = self.samples.borrow_mut().get_mut(&path) {
            *sample = image;
        }
        self.redraw();
    }

    pub fn close(&self) {
        if let Some(window) = self.window.get().filter(|w| w.is_visible()) {
            window.hide();
            self.painter.release();
        }
    }

    fn redraw(&self) {
        if let Some(window) = self.window.get().filter(|w| w.is_visible()) {
            window.redraw();
        }
    }

    /// The picture that the line at the bottom is about.
    fn described(&self) -> Option<Picture> {
        let at = match self.hover.get() {
            Some(Part::Card(i)) => Some(i),
            _ => self.chosen.get(),
        };
        self.pictures.borrow().get(at?).cloned()
    }

    fn at(&self, x: i32, y: i32) -> Option<Part> {
        let dpi = self.dpi.get();
        let count = self.pictures.borrow().len();
        if let Some(i) = (0..count).find(|&i| card(i, dpi).contains(x, y)) {
            return Some(Part::Card(i));
        }
        // On the way to the button the mouse leaves the pictures, so it is
        // always about the one on the desktop.
        let about = about_button(dpi).contains(x, y) && self.link().is_some();
        about.then_some(Part::About)
    }

    /// The page about the picture on the desktop.
    fn link(&self) -> Option<String> {
        let pictures = self.pictures.borrow();
        let link = &pictures.get(self.chosen.get()?)?.link;
        (!link.is_empty()).then(|| link.clone())
    }

    fn press(&self, part: Part) {
        match part {
            Part::Card(i) => {
                let path = self.pictures.borrow().get(i).map(|p| p.path.clone());
                if let Some(path) = path {
                    (self.choose)(path);
                }
            }
            Part::About => {
                if let Some(link) = self.link() {
                    self.close();
                    (self.about)(link);
                }
            }
        }
    }

    fn key(&self, key: Key) -> Option<isize> {
        let count = self.pictures.borrow().len();
        match key {
            Key::Escape => self.close(),
            Key::Enter | Key::Space => {
                if let Some(part) = self.hover.get() {
                    self.press(part);
                }
            }
            Key::Left | Key::Right | Key::Up | Key::Down if count > 0 => {
                let to = match self.hover.get() {
                    Some(Part::Card(i)) => step(i, key, count),
                    _ => self.chosen.get().unwrap_or(0),
                };
                self.hover.set(Some(Part::Card(to)));
                self.redraw();
            }
            _ => return None,
        }
        Some(0)
    }

    fn draw(&self, c: &Canvas) {
        let (theme, dpi) = (self.theme.get(), self.dpi.get());
        let px = |v| scale(v, dpi);
        let pictures = self.pictures.borrow();
        let samples = self.samples.borrow();
        if pictures.is_empty() {
            let (width, height) = size(dpi);
            let all = Rect {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            let text = "New pictures arrive once you are online";
            c.text(text, all, Align::Centre, Font::Normal, theme.muted);
            return;
        }
        for (i, p) in pictures.iter().enumerate() {
            let area = card(i, dpi);
            match samples.get(&p.path) {
                Some(Some(image)) => {
                    c.image(image, area, 1.0);
                    // Rounds the corners of the picture.
                    let ring = area.inset(-px(3));
                    c.outline(ring, px(8) as f32, px(3) as f32, theme.panel);
                }
                _ => c.fill(area, px(6) as f32, theme.field),
            }
            let ring = area.inset(-px(4));
            if self.chosen.get() == Some(i) {
                c.outline(ring, px(9) as f32, px(2) as f32, theme.accent);
            } else if self.hover.get() == Some(Part::Card(i)) {
                c.outline(ring, px(9) as f32, px(2) as f32, theme.muted);
            }
        }
        let about = about_button(dpi);
        if self.link().is_some() {
            let hot = self.hover.get() == Some(Part::About);
            if hot {
                c.fill(about, px(6) as f32, theme.hover);
            }
            let colour = if hot { theme.text } else { theme.muted };
            c.text(glyph::INFO, about, Align::Centre, Font::Icon, colour);
        }
        let words = Rect {
            right: about.left - px(8),
            ..foot(dpi)
        };
        let text = match (self.hover.get(), self.described()) {
            (Some(Part::About), _) => "About this picture".to_string(),
            (_, Some(p)) => p.title,
            _ => String::new(),
        };
        c.text(&text, words, Align::Left, Font::Normal, theme.text);
    }
}

struct PickerHandler(Weak<Picker>);

impl Handler for PickerHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let p = self.0.upgrade()?;
        match message {
            Message::Paint => {
                let (theme, dpi) = (p.theme.get(), p.dpi.get());
                // A lost graphics device comes back with the next frame.
                let _ = p
                    .painter
                    .paint(&p.factory, window, dpi, theme.panel, |c| p.draw(c));
            }
            Message::MouseMove { x, y } => {
                let part = p.at(x, y);
                if p.hover.replace(part) != part {
                    window.redraw();
                }
            }
            Message::MouseLeave => {
                p.hover.set(None);
                window.redraw();
            }
            Message::LeftUp { x, y } => {
                if let Some(part) = p.at(x, y) {
                    p.press(part);
                }
            }
            Message::KeyDown { key, .. } => return p.key(key),
            Message::Active(false) => p.close(),
            Message::Close => p.close(),
            _ => return None,
        }
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_and_nothing_overlaps() {
        for dpi in [96, 120, 144, 192] {
            let (width, height) = size(dpi);
            let foot = foot(dpi);
            for i in 0..MOST {
                let a = card(i, dpi);
                assert!(a.left > 0 && a.right < width && a.bottom < foot.top);
                for b in (0..i).map(|j| card(j, dpi)) {
                    assert!(b.right < a.left || b.left > a.right || b.bottom < a.top);
                }
            }
            assert!(foot.bottom < height && about_button(dpi).left > foot.left);
        }
    }

    #[test]
    fn arrow_keys_stay_on_the_pictures() {
        assert_eq!(step(0, Key::Right, 4), 1);
        assert_eq!(step(1, Key::Down, 4), 3);
        assert_eq!(step(1, Key::Up, 4), 1);
        assert_eq!(step(0, Key::Left, 4), 0);
        assert_eq!(step(1, Key::Down, 3), 1);
    }
}
