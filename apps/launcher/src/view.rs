//! Where things go in the launcher window. No state and no drawing.

use crate_common::layout::{scale, Rect};

use crate::search::MOST;

pub const WIDTH: i32 = 680;
pub const COLUMNS: usize = 6;
const PAD: i32 = 12;
const INPUT: i32 = 56;
const ROW: i32 = 52;
const TILE: i32 = 100;
const HEADING: i32 = 32;
const FOOTER: i32 = 56;
const BUTTON: i32 = 40;

/// What letting go of a dragged tile would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// Put it in front of this tile. The number of tiles means "at the end".
    Gap(usize),
    /// Put it together with this tile in a folder.
    Onto(usize),
}

/// All rectangles are in pixels for one DPI.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub dpi: u32,
}

impl View {
    pub fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    /// The size never changes, so typing never has to resize the window.
    pub fn size(&self) -> (i32, i32) {
        (self.px(WIDTH), self.px(Self::footer_top() + FOOTER))
    }

    fn rect(&self, left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect {
            left: self.px(left),
            top: self.px(top),
            right: self.px(left + width),
            bottom: self.px(top + height),
        }
    }

    fn footer_top() -> i32 {
        PAD + INPUT + PAD + ROW * MOST as i32 + PAD / 2
    }

    /// The strip along the bottom, for the account and the power button.
    pub fn footer(&self) -> Rect {
        self.rect(0, Self::footer_top(), WIDTH, FOOTER)
    }

    fn footer_button(&self, left: i32, width: i32) -> Rect {
        let top = Self::footer_top() + (FOOTER - BUTTON) / 2;
        self.rect(left, top, width, BUTTON)
    }

    pub fn user(&self) -> Rect {
        self.footer_button(PAD, 240)
    }

    pub fn settings(&self) -> Rect {
        self.footer_button(WIDTH - PAD - 2 * BUTTON - 4, BUTTON)
    }

    pub fn power(&self) -> Rect {
        self.footer_button(WIDTH - PAD - BUTTON, BUTTON)
    }

    /// The row above the tiles of an open folder.
    pub fn folder_bar(&self) -> Rect {
        self.rect(PAD, PAD + INPUT + PAD / 2, WIDTH - 2 * PAD, HEADING)
    }

    pub fn back(&self) -> Rect {
        self.rect(PAD, PAD + INPUT + PAD / 2, HEADING, HEADING)
    }

    pub fn rename(&self) -> Rect {
        let left = WIDTH - PAD - HEADING;
        self.rect(left, PAD + INPUT + PAD / 2, HEADING, HEADING)
    }

    pub fn folder_name(&self) -> Rect {
        let left = PAD + HEADING + 8;
        let width = WIDTH - left - PAD - HEADING - 8;
        self.rect(left, PAD + INPUT + PAD / 2, width, HEADING)
    }

    pub fn input(&self) -> Rect {
        self.rect(PAD, PAD, WIDTH - 2 * PAD, INPUT)
    }

    pub fn row(&self, i: usize) -> Rect {
        let top = PAD + INPUT + PAD + ROW * i as i32;
        self.rect(PAD, top, WIDTH - 2 * PAD, ROW)
    }

    pub fn heading(&self) -> Rect {
        self.rect(PAD * 2, PAD + INPUT + PAD / 2, WIDTH - 4 * PAD, HEADING)
    }

    pub fn tile(&self, i: usize) -> Rect {
        let width = (WIDTH - 2 * PAD) / COLUMNS as i32;
        let (column, row) = ((i % COLUMNS) as i32, (i / COLUMNS) as i32);
        let top = PAD + INPUT + PAD / 2 + HEADING + row * TILE;
        self.rect(PAD + column * width, top, width, TILE)
    }

    /// How many pinned apps fit.
    pub fn tiles(&self) -> usize {
        let room = ROW * MOST as i32 - HEADING;
        COLUMNS * (room / TILE) as usize
    }

    pub fn row_at(&self, x: i32, y: i32, count: usize) -> Option<usize> {
        (0..count).find(|&i| self.row(i).contains(x, y))
    }

    pub fn tile_at(&self, x: i32, y: i32, count: usize) -> Option<usize> {
        (0..count).find(|&i| self.tile(i).contains(x, y))
    }

    /// What dropping a tile at this point means. The middle of a tile joins
    /// it, if that is allowed; its sides are the gaps next to it.
    pub fn drop_at(&self, x: i32, y: i32, count: usize, join: bool) -> Option<Drop> {
        if let Some(i) = self.tile_at(x, y, count) {
            let tile = self.tile(i);
            let side = tile.width() / 4;
            if join && x >= tile.left + side && x < tile.right - side {
                return Some(Drop::Onto(i));
            }
            let right = x >= (tile.left + tile.right) / 2;
            return Some(Drop::Gap(i + usize::from(right)));
        }
        let below = y >= self.tile(0).top && y < self.footer().top;
        below.then_some(Drop::Gap(count))
    }

    /// A line in the gap in front of a tile.
    pub fn gap(&self, at: usize, count: usize) -> Rect {
        let (tile, x) = if at < count || at == 0 {
            (self.tile(at), self.tile(at).left)
        } else {
            (self.tile(at - 1), self.tile(at - 1).right)
        };
        Rect {
            left: x - self.px(1),
            right: x + self.px(2),
            top: tile.top + self.px(12),
            bottom: tile.bottom - self.px(12),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_at_every_scale() {
        for dpi in [96, 120, 144, 192, 288] {
            let v = View { dpi };
            let (w, h) = v.size();
            let last_row = v.row(MOST - 1);
            let last_tile = v.tile(v.tiles() - 1);
            let footer = [v.footer(), v.user(), v.settings(), v.power()];
            let folder = [v.folder_bar(), v.back(), v.folder_name(), v.rename()];
            let rest = [v.input(), v.heading(), last_row, last_tile];
            for r in rest.into_iter().chain(footer).chain(folder) {
                assert!(r.left >= 0 && r.right <= w && r.bottom <= h, "{dpi} {r:?}");
            }
            assert!(last_row.bottom <= v.footer().top && last_tile.bottom <= v.footer().top);
            assert!(v.user().right < v.settings().left && v.settings().right < v.power().left);
            assert!(v.input().bottom <= v.row(0).top && v.heading().bottom <= v.tile(0).top);
        }
    }

    #[test]
    fn the_middle_of_a_tile_joins_and_its_sides_are_gaps() {
        let v = View { dpi: 96 };
        let t = v.tile(1);
        let (middle, y) = ((t.left + t.right) / 2, t.top + 20);
        let at = |x, join| v.drop_at(x, y, 3, join);
        assert_eq!(at(middle, true), Some(Drop::Onto(1)));
        assert_eq!(at(middle - 1, false), Some(Drop::Gap(1)));
        assert_eq!(at(t.left + 2, true), Some(Drop::Gap(1)));
        assert_eq!(at(t.right - 2, true), Some(Drop::Gap(2)));
        assert_eq!(at(v.tile(4).left + 5, true), Some(Drop::Gap(3)));
        assert_eq!(v.drop_at(middle, v.input().top, 3, true), None);
        assert_eq!(v.drop_at(middle, v.power().top, 3, true), None);
        assert!(v.gap(3, 3).left > v.tile(2).left && v.gap(0, 0).left >= 0);
    }

    #[test]
    fn hits_match_the_layout() {
        let v = View { dpi: 144 };
        let t = v.tile(8);
        assert_eq!(v.tile_at(t.left + 5, t.top + 5, 12), Some(8));
        assert_eq!(v.tile_at(t.left + 5, t.top + 5, 8), None);
        assert_eq!(v.row_at(v.row(2).left, v.row(2).top, 8), Some(2));
    }
}
