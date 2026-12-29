//! Text fields: what the keys do and how they look.

use crate_common::edit::{Move, TextField};
use crate_common::layout::{scale, Rect};
use crate_win::clipboard;
use crate_win::draw::{Align, Canvas, Factory, Font};
use crate_win::theme::Theme;
use crate_win::window::{Key, Window};

/// What a key did to a text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// The key means nothing here.
    Nothing,
    Moved,
    Changed,
}

/// Nobody types a whole document into a single line.
const MOST: usize = 2_000;

pub fn key(window: &Window, field: &mut TextField, key: Key, ctrl: bool, shift: bool) -> Typed {
    match key {
        Key::Left | Key::Right | Key::Home | Key::End => {
            let to = match (key, ctrl) {
                (Key::Left, true) => Move::WordLeft,
                (Key::Left, false) => Move::Left,
                (Key::Right, true) => Move::WordRight,
                (Key::Right, false) => Move::Right,
                (Key::Home, _) => Move::Home,
                _ => Move::End,
            };
            field.go(to, shift);
            Typed::Moved
        }
        Key::Backspace => {
            field.backspace(ctrl);
            Typed::Changed
        }
        Key::Delete => {
            field.delete(ctrl);
            Typed::Changed
        }
        Key::Letter('A') if ctrl => {
            field.select_all();
            Typed::Moved
        }
        Key::Letter(c @ ('C' | 'X')) if ctrl => {
            let selected = field.selected();
            if selected.is_empty() || clipboard::write(window, &selected).is_err() || c == 'C' {
                return Typed::Moved;
            }
            field.insert("");
            Typed::Changed
        }
        Key::Letter('V') if ctrl => match clipboard::read(window) {
            Some(text) => {
                let text: String = text.chars().take(MOST).collect();
                field.insert(&text);
                Typed::Changed
            }
            None => Typed::Moved,
        },
        _ => Typed::Nothing,
    }
}

/// How far the text is pushed to the left to keep the cursor in sight.
fn shift(cursor: i32, width: i32, dpi: u32) -> i32 {
    (cursor - width + scale(2, dpi)).max(0)
}

/// The place in the text for a click at `x`. `words` is where the text is.
pub fn place_at(factory: &Factory, field: &TextField, words: Rect, x: i32, dpi: u32) -> usize {
    let width = |text: &str| factory.measure(text, Font::Normal, dpi).map_or(0, |s| s.0);
    let cursor = width(&field.before(field.cursor()));
    let x = x - words.left + shift(cursor, words.width(), dpi);
    field.nearest(x, width)
}

/// Draw the text with its selection and, if `active`, the cursor.
pub fn draw(
    c: &Canvas,
    t: &Theme,
    dpi: u32,
    words: Rect,
    field: &TextField,
    hint: &str,
    active: bool,
) {
    let px = |v| scale(v, dpi);
    let width = |at: usize| c.width(&field.before(at), Font::Normal);
    let cursor = width(field.cursor());
    let push = if active {
        shift(cursor, words.width(), dpi)
    } else {
        0
    };
    let line = Rect {
        left: words.left - push,
        ..words
    };
    let middle = words.top + words.height() / 2;
    let tall = |left, right| Rect {
        left,
        right,
        top: (middle - px(9)).max(words.top),
        bottom: (middle + px(9)).min(words.bottom),
    };
    c.clip(words, || {
        if field.is_empty() {
            c.text(hint, line, Align::Left, Font::Normal, t.muted);
        } else {
            let selected = field.selection();
            if active && !selected.is_empty() {
                let (from, to) = (width(selected.start), width(selected.end));
                let area = tall(line.left + from, line.left + to);
                c.fill(area, 0.0, t.accent.fade(0.4));
            }
            // Room for all of it: what sticks out is cut off, not dotted.
            let line = Rect {
                right: line.right + 100_000,
                ..line
            };
            c.text(&field.text(), line, Align::Left, Font::Normal, t.text);
        }
        if active {
            let left = line.left + cursor;
            c.fill(tall(left, left + px(1).max(1)), 0.0, t.accent);
        }
    });
}
