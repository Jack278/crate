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
        let height = PAD + INPUT + PAD + ROW * MOST as i32 + PAD;
        (self.px(WIDTH), self.px(height))
    }

    fn rect(&self, left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect {
            left: self.px(left),
            top: self.px(top),
            right: self.px(left + width),
            bottom: self.px(top + height),
        }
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
            for r in [v.input(), v.heading(), last_row, last_tile] {
                assert!(r.left >= 0 && r.right <= w && r.bottom <= h, "{dpi} {r:?}");
            }
            assert!(v.input().bottom <= v.row(0).top && v.heading().bottom <= v.tile(0).top);
        }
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
