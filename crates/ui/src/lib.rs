//! A very small toolkit for flyouts and settings. A panel is a list of
//! elements with positions. The same list is used for drawing and for finding
//! out what was clicked, so the two can never disagree.

#![forbid(unsafe_code)]
#![cfg(windows)]

pub mod form;
pub mod menu;
pub mod shell_rows;
pub mod typing;

use std::rc::Rc;

use crate_common::edit::TextField;
use crate_common::layout::{scale, Rect};
use crate_win::draw::{Align, Canvas, Colour, Font, Image};
use crate_win::theme::Theme;

#[derive(Debug, Clone)]
pub enum Widget {
    Text {
        text: String,
        font: Font,
        muted: bool,
    },
    Paragraph(String),
    Row {
        glyph: &'static str,
        title: String,
        detail: String,
        /// A symbol at the far end, such as a tick or a padlock.
        mark: &'static str,
        on: bool,
    },
    Button {
        text: String,
        strong: bool,
    },
    Symbol(&'static str),
    Slider(u32),
    /// The text is already dotted out if it is secret.
    Field {
        shown: String,
        hint: &'static str,
        caret: usize,
    },
    /// A text field with a selection.
    Edit {
        field: TextField,
        hint: &'static str,
        active: bool,
    },
    Picture(Option<Rc<Image>>),
    /// A picture as large as its place.
    Fit(Option<Rc<Image>>),
    Card,
    /// A quiet background behind several other elements.
    Box,
    /// One of several choices, side by side.
    Choice {
        text: String,
        on: bool,
    },
    Swatch {
        colour: Colour,
        on: bool,
    },
    Switch(bool),
    /// A place that can be picked on a small drawing of the screen.
    Spot(bool),
    /// A plain filled shape.
    Fill(Colour),
    /// A small heading in the middle of its place.
    Label(String),
    /// A date in a month.
    Day {
        text: String,
        today: bool,
        /// The one whose events are listed.
        on: bool,
        /// Belongs to the month before or after.
        faded: bool,
        /// One for each calendar that has something on that date.
        dots: Vec<Colour>,
    },
}

pub struct Element<A> {
    pub area: Rect,
    pub widget: Widget,
    pub action: Option<A>,
}

/// Builds a flyout from the top down, in 96-DPI units.
pub struct Stack<A> {
    pub dpi: u32,
    pub elements: Vec<Element<A>>,
    pub width: i32,
    y: i32,
}

pub const PAD: i32 = 12;

impl<A> Stack<A> {
    pub fn new(dpi: u32, width: i32) -> Self {
        Self {
            dpi,
            elements: Vec::new(),
            width,
            y: PAD,
        }
    }

    pub fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    pub fn rect(&self, left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect {
            left: self.px(left),
            top: self.px(top),
            right: self.px(left + width),
            bottom: self.px(top + height),
        }
    }

    pub fn y(&self) -> i32 {
        self.y
    }

    pub fn skip(&mut self, by: i32) {
        self.y += by;
    }

    pub fn place(&mut self, area: Rect, widget: Widget, action: Option<A>) {
        self.elements.push(Element {
            area,
            widget,
            action,
        });
    }

    /// Add something across the full width.
    pub fn add(&mut self, height: i32, widget: Widget, action: Option<A>) {
        let area = self.rect(PAD, self.y, self.width - 2 * PAD, height);
        self.y += height;
        self.place(area, widget, action);
    }

    pub fn heading(&mut self, text: &str) {
        self.add(
            28,
            Widget::Text {
                text: text.into(),
                font: Font::Strong,
                muted: false,
            },
            None,
        );
    }

    pub fn note(&mut self, height: i32, text: &str) {
        self.add(height, Widget::Paragraph(text.into()), None);
    }

    pub fn button(&mut self, text: &str, strong: bool, action: A) {
        self.skip(4);
        self.add(
            34,
            Widget::Button {
                text: text.into(),
                strong,
            },
            Some(action),
        );
        self.skip(4);
    }

    /// The total size, in pixels.
    pub fn size(&self) -> (i32, i32) {
        (self.px(self.width), self.px(self.y + PAD))
    }
}

pub fn hit<A>(elements: &[Element<A>], x: i32, y: i32) -> Option<usize> {
    // Later elements are drawn on top, so they win.
    elements
        .iter()
        .rposition(|e| e.action.is_some() && e.area.contains(x, y))
}

/// The part of a text field that the text is in.
pub fn field_words(area: Rect, dpi: u32) -> Rect {
    Rect {
        left: area.left + scale(10, dpi),
        right: area.right - scale(10, dpi),
        ..area
    }
}

/// Where along a slider the mouse is, from 0 to 100.
pub fn slider_value(area: Rect, x: i32) -> u32 {
    let at = f64::from(x - area.left) / f64::from(area.width().max(1));
    (at.clamp(0.0, 1.0) * 100.0).round() as u32
}

pub fn draw<A>(c: &Canvas, t: &Theme, dpi: u32, elements: &[Element<A>], hover: Option<usize>) {
    let px = |v| scale(v, dpi);
    let radius = px(6) as f32;
    for (i, e) in elements.iter().enumerate() {
        let a = e.area;
        let hot = hover == Some(i);
        match &e.widget {
            Widget::Text { text, font, muted } => {
                let colour = if *muted { t.muted } else { t.text };
                c.text(text, a, Align::Left, *font, colour);
            }
            Widget::Paragraph(text) => {
                c.paragraph(text, a, Align::Left, Font::Normal, t.muted);
            }
            Widget::Row {
                glyph,
                title,
                detail,
                mark,
                on,
            } => {
                if *on || hot {
                    c.fill(a, radius, if *on { t.active } else { t.hover });
                }
                let icon = Rect {
                    left: a.left + px(4),
                    right: a.left + px(36),
                    ..a
                };
                let colour = if *on { t.accent } else { t.text };
                c.text(glyph, icon, Align::Centre, Font::Icon, colour);
                let words = Rect {
                    left: a.left + px(44),
                    right: a.right - px(36),
                    ..a
                };
                if detail.is_empty() {
                    c.text(title, words, Align::Left, Font::Normal, t.text);
                } else {
                    let middle = a.top + a.height() / 2;
                    let top = Rect {
                        top: a.top + px(4),
                        bottom: middle + px(2),
                        ..words
                    };
                    let bottom = Rect {
                        top: middle,
                        bottom: a.bottom - px(4),
                        ..words
                    };
                    c.text(title, top, Align::Left, Font::Normal, t.text);
                    c.text(detail, bottom, Align::Left, Font::Small, t.muted);
                }
                let end = Rect {
                    left: a.right - px(36),
                    ..a
                };
                c.text(mark, end, Align::Centre, Font::Icon, t.muted);
            }
            Widget::Button { text, strong } => {
                let (fill, colour) = if *strong {
                    (t.accent, t.on_accent)
                } else {
                    (t.field, t.text)
                };
                c.fill(a, radius, fill.fade(if hot { 0.8 } else { 1.0 }));
                c.text(text, a, Align::Centre, Font::Normal, colour);
            }
            Widget::Symbol(glyph) => {
                if hot {
                    c.fill(a, radius, t.hover);
                }
                c.text(glyph, a, Align::Centre, Font::Icon, t.text);
            }
            Widget::Slider(value) => {
                let middle = a.top + a.height() / 2;
                let track = Rect {
                    top: middle - px(2),
                    bottom: middle + px(2),
                    ..a
                };
                let at = a.left + a.width() * (*value).min(100) as i32 / 100;
                c.fill(track, px(2) as f32, t.field);
                c.fill(Rect { right: at, ..track }, px(2) as f32, t.accent);
                let r = px(if hot { 9 } else { 8 });
                let knob = Rect {
                    left: at - r,
                    right: at + r,
                    top: middle - r,
                    bottom: middle + r,
                };
                c.fill(knob, r as f32, t.accent);
            }
            Widget::Field { shown, hint, caret } => {
                c.fill(a, radius, t.field);
                let words = Rect {
                    left: a.left + px(10),
                    right: a.right - px(10),
                    ..a
                };
                c.clip(words, || {
                    let before: String = shown.chars().take(*caret).collect();
                    let x = c.width(&before, Font::Normal);
                    let shift = (x - words.width() + px(2)).max(0);
                    let line = Rect {
                        left: words.left - shift,
                        ..words
                    };
                    if shown.is_empty() {
                        c.text(hint, line, Align::Left, Font::Normal, t.muted);
                    } else {
                        c.text(shown, line, Align::Left, Font::Normal, t.text);
                    }
                    let caret = Rect {
                        left: line.left + x,
                        right: line.left + x + px(1).max(1),
                        top: a.top + px(8),
                        bottom: a.bottom - px(8),
                    };
                    c.fill(caret, 0.0, t.accent);
                });
            }
            Widget::Edit {
                field,
                hint,
                active,
            } => {
                c.fill(a, radius, t.field);
                if *active {
                    c.outline(a, radius, px(1).max(1) as f32, t.accent);
                }
                typing::draw(c, t, dpi, field_words(a, dpi), field, hint, *active);
            }
            Widget::Picture(image) => {
                if hot {
                    c.fill(a, radius, t.hover);
                }
                let size = px(16);
                let left = a.left + (a.width() - size) / 2;
                let top = a.top + (a.height() - size) / 2;
                let area = Rect {
                    left,
                    top,
                    right: left + size,
                    bottom: top + size,
                };
                match image {
                    Some(image) => c.image(image, area, 1.0),
                    None => c.fill(area.inset(px(4)), px(4) as f32, t.muted),
                }
            }
            Widget::Fit(image) => {
                if let Some(image) = image {
                    c.image(image, a, 1.0);
                }
            }
            Widget::Card => c.fill(a, radius, if hot { t.active } else { t.hover }),
            Widget::Box => c.fill(a, px(8) as f32, t.hover),
            Widget::Choice { text, on } => {
                let (fill, colour) = match (on, hot) {
                    (true, _) => (t.accent, t.on_accent),
                    (false, true) => (t.active, t.text),
                    (false, false) => (t.field, t.text),
                };
                c.fill(a, radius, fill);
                c.text(text, a, Align::Centre, Font::Normal, colour);
            }
            Widget::Swatch { colour, on } => {
                if *on || hot {
                    let ring = if *on { t.text } else { t.muted };
                    c.outline(a, a.width() as f32 / 2.0, px(2) as f32, ring);
                }
                let dot = a.inset(px(5));
                c.fill(dot, dot.width() as f32 / 2.0, *colour);
            }
            Widget::Switch(on) => {
                let round = a.height() as f32 / 2.0;
                let knob = a.height() - px(8);
                let left = if *on {
                    a.right - px(4) - knob
                } else {
                    a.left + px(4)
                };
                let knob = Rect {
                    left,
                    right: left + knob,
                    top: a.top + px(4),
                    bottom: a.bottom - px(4),
                };
                let track = if *on { t.accent } else { t.field };
                c.fill(a, round, track.fade(if hot { 0.85 } else { 1.0 }));
                let colour = if *on { t.on_accent } else { t.muted };
                c.fill(knob, knob.width() as f32 / 2.0, colour);
            }
            Widget::Spot(on) => {
                let fill = match (on, hot) {
                    (true, _) => t.accent,
                    (false, true) => t.active,
                    (false, false) => t.field,
                };
                c.fill(a, px(4) as f32, fill);
            }
            Widget::Fill(colour) => c.fill(a, px(3) as f32, *colour),
            Widget::Label(text) => c.text(text, a, Align::Centre, Font::Small, t.muted),
            Widget::Day {
                text,
                today,
                on,
                faded,
                dots,
            } => {
                let fill = match (today, on, hot) {
                    (true, ..) => Some(t.accent),
                    (_, true, _) => Some(t.active),
                    (_, _, true) => Some(t.hover),
                    _ => None,
                };
                if let Some(fill) = fill {
                    c.fill(a, radius, fill);
                }
                if *today && *on {
                    c.outline(a.inset(-px(2)), radius, px(1).max(1) as f32, t.accent);
                }
                let colour = match (today, faded) {
                    (true, _) => t.on_accent,
                    (_, true) => t.muted.fade(0.6),
                    _ => t.text,
                };
                let words = Rect {
                    bottom: a.bottom - px(4),
                    ..a
                };
                c.text(text, words, Align::Centre, Font::Normal, colour);
                let (size, step) = (px(4), px(6));
                let count = dots.len() as i32;
                let left = a.left + (a.width() - step * count + step - size) / 2;
                for (i, dot) in dots.iter().enumerate() {
                    let left = left + step * i as i32;
                    let area = Rect {
                        left,
                        right: left + size,
                        top: a.bottom - px(7),
                        bottom: a.bottom - px(7) + size,
                    };
                    let colour = if *today { t.on_accent } else { *dot };
                    c.fill(area, size as f32 / 2.0, colour);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_find_the_element_on_top() {
        let mut s: Stack<u8> = Stack::new(144, 300);
        s.add(50, Widget::Card, Some(1));
        let inner = s.rect(20, PAD + 5, 20, 20);
        s.place(inner, Widget::Symbol(""), Some(2));
        s.heading("not clickable");
        let at = |x, y| hit(&s.elements, x, y).and_then(|i| s.elements[i].action);
        assert_eq!(at(inner.left, inner.top), Some(2));
        assert_eq!(at(s.px(100), inner.top), Some(1));
        assert_eq!(at(s.px(100), s.px(PAD + 55)), None);
        assert!(s.elements.iter().all(|e| e.area.bottom <= s.size().1));
    }

    #[test]
    fn sliders_stop_at_their_ends() {
        let area = Rect {
            left: 100,
            top: 0,
            right: 300,
            bottom: 20,
        };
        assert_eq!(
            [50, 100, 200, 300, 999].map(|x| slider_value(area, x)),
            [0, 0, 50, 100, 100]
        );
        assert_eq!(slider_value(Rect::default(), 5), 100);
    }
}
