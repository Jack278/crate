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
/// A divider, with room for the name of its section.
const SECTION: i32 = 36;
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

    /// Where the tiles are seen. More of them scroll through it.
    pub fn pins(&self) -> Rect {
        let top = PAD + INPUT + PAD / 2 + HEADING;
        self.rect(0, top, WIDTH, Self::footer_top() - top)
    }

    /// Where the search results are seen.
    pub fn results(&self) -> Rect {
        self.rect(0, PAD + INPUT + PAD, WIDTH, ROW * MOST as i32)
    }

    /// Lay out tiles, and dividers wherever `dividers` is true, after scrolling
    /// down by `scroll` pixels.
    pub fn flow(&self, dividers: Vec<bool>, scroll: i32) -> Flow {
        let pins = self.pins();
        let width = (WIDTH - 2 * PAD) / COLUMNS as i32;
        let (mut top, mut column) = (0, 0);
        let mut areas: Vec<Rect> = dividers
            .iter()
            .map(|&divider| {
                if column > 0 && (divider || column == COLUMNS as i32) {
                    (top, column) = (top + TILE, 0);
                }
                if divider {
                    top += SECTION;
                    return self.rect(PAD, top - SECTION, WIDTH - 2 * PAD, SECTION);
                }
                column += 1;
                self.rect(PAD + (column - 1) * width, top, width, TILE)
            })
            .collect();
        let end = top + if column > 0 { TILE } else { 0 };
        let most = (self.px(end) - pins.height()).max(0);
        let scroll = scroll.clamp(0, most);
        for area in &mut areas {
            area.top += pins.top - scroll;
            area.bottom += pins.top - scroll;
        }
        Flow {
            view: *self,
            areas,
            dividers,
            scroll,
            most,
        }
    }

    /// How far a list of this many results can scroll.
    pub fn most_scroll(&self, count: usize) -> i32 {
        (self.px(ROW * count as i32) - self.results().height()).max(0)
    }

    /// The mark at the side that shows how far something has scrolled.
    pub fn thumb(&self, seen: Rect, scroll: i32, most: i32) -> Option<Rect> {
        if most <= 0 {
            return None;
        }
        let track = seen.height() - 2 * self.px(4);
        let height = (track * seen.height() / (seen.height() + most)).max(self.px(24));
        let top = seen.top + self.px(4) + (track - height) * scroll / most;
        Some(Rect {
            left: seen.right - self.px(7),
            right: seen.right - self.px(4),
            top,
            bottom: top + height,
        })
    }

    pub fn row_at(&self, x: i32, y: i32, count: usize, scroll: i32) -> Option<usize> {
        let seen = self.results().contains(x, y);
        (0..count).find(|&i| seen && self.row(i).contains(x, y + scroll))
    }
}

/// How far to scroll so that `area`, which is where it is now, is all in view.
pub fn reveal(area: Rect, seen: Rect) -> i32 {
    if area.top < seen.top {
        area.top - seen.top
    } else {
        (area.bottom - seen.bottom).max(0)
    }
}

/// The tiles and dividers of one moment, where they are on the window.
pub struct Flow {
    view: View,
    pub areas: Vec<Rect>,
    dividers: Vec<bool>,
    pub scroll: i32,
    /// How far it can scroll.
    pub most: i32,
}

impl Flow {
    pub fn at(&self, x: i32, y: i32) -> Option<usize> {
        let seen = self.view.pins().contains(x, y);
        self.areas.iter().position(|a| seen && a.contains(x, y))
    }

    /// What dropping a tile at this point means. The middle of a tile joins
    /// it, if that is allowed; its sides are the gaps next to it.
    pub fn drop_at(&self, x: i32, y: i32, join: bool) -> Option<Drop> {
        if !self.view.pins().contains(x, y) {
            return None;
        }
        let Some(i) = self.at(x, y) else {
            // Beside the last tile of a row, or below everything.
            let before = self.areas.iter().rposition(|a| a.top <= y);
            return Some(Drop::Gap(before.map_or(0, |i| i + 1)));
        };
        let area = self.areas[i];
        if self.dividers[i] {
            let below = y >= (area.top + area.bottom) / 2;
            return Some(Drop::Gap(i + usize::from(below)));
        }
        let side = area.width() / 4;
        if join && x >= area.left + side && x < area.right - side {
            return Some(Drop::Onto(i));
        }
        let right = x >= (area.left + area.right) / 2;
        Some(Drop::Gap(i + usize::from(right)))
    }

    /// A line in the gap in front of a tile.
    pub fn gap(&self, at: usize) -> Rect {
        let px = |v| self.view.px(v);
        let tile = |i: usize| self.areas.get(i).filter(|_| !self.dividers[i]);
        let beside = |x: i32, area: &Rect| Rect {
            left: x - px(1),
            right: x + px(2),
            top: area.top + px(12),
            bottom: area.bottom - px(12),
        };
        let before = at.checked_sub(1);
        if let Some(area) = tile(at) {
            return beside(area.left, area);
        }
        if let Some(area) = before.and_then(tile) {
            return beside(area.right, area);
        }
        // Between two dividers, or at the end of an empty section.
        let top = self.view.pins().top - self.scroll;
        let y = before.map_or(top, |i| self.areas[i].bottom);
        Rect {
            left: px(2 * PAD),
            right: px(WIDTH - 2 * PAD),
            top: y - px(2),
            bottom: y + px(1),
        }
    }

    /// The nearest tile in the next row up or down.
    pub fn vertical(&self, from: usize, down: bool) -> Option<usize> {
        let here = self.areas.get(from)?;
        let middle = |a: &Rect| (a.left + a.right) / 2;
        // A divider is as wide as the row. Its name is on the left.
        let from = if self.dividers[from] {
            here.left
        } else {
            middle(here)
        };
        let away = |a: &Rect| {
            if down {
                a.top - here.top
            } else {
                here.top - a.top
            }
        };
        let rows = self.areas.iter().map(away).filter(|d| *d > 0);
        let next = rows.min()?;
        (0..self.areas.len())
            .filter(|&i| away(&self.areas[i]) == next)
            .min_by_key(|&i| (middle(&self.areas[i]) - from).abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiles(v: View, count: usize) -> Flow {
        v.flow(vec![false; count], 0)
    }

    #[test]
    fn everything_fits_at_every_scale() {
        for dpi in [96, 120, 144, 192, 288] {
            let v = View { dpi };
            let (w, h) = v.size();
            let last_row = v.row(MOST - 1);
            let footer = [v.footer(), v.user(), v.settings(), v.power()];
            let folder = [v.folder_bar(), v.back(), v.folder_name(), v.rename()];
            let rest = [v.input(), v.heading(), last_row, v.pins(), v.results()];
            for r in rest.into_iter().chain(footer).chain(folder) {
                assert!(r.left >= 0 && r.right <= w && r.bottom <= h, "{dpi} {r:?}");
            }
            assert!(last_row.bottom <= v.footer().top && v.pins().bottom <= v.footer().top);
            assert!(v.user().right < v.settings().left && v.settings().right < v.power().left);
            assert!(v.input().bottom <= v.row(0).top && v.heading().bottom <= v.pins().top);
        }
    }

    #[test]
    fn the_middle_of_a_tile_joins_and_its_sides_are_gaps() {
        let v = View { dpi: 96 };
        let f = tiles(v, 3);
        let t = f.areas[1];
        let (middle, y) = ((t.left + t.right) / 2, t.top + 20);
        let at = |x, join| f.drop_at(x, y, join);
        assert_eq!(at(middle, true), Some(Drop::Onto(1)));
        assert_eq!(at(middle - 1, false), Some(Drop::Gap(1)));
        assert_eq!(at(t.left + 2, true), Some(Drop::Gap(1)));
        assert_eq!(at(t.right - 2, true), Some(Drop::Gap(2)));
        assert_eq!(at(f.areas[2].right + 150, true), Some(Drop::Gap(3)));
        assert_eq!(f.drop_at(middle, v.input().top, true), None);
        assert_eq!(f.drop_at(middle, v.power().top, true), None);
        assert!(f.gap(3).left > f.areas[2].left && f.gap(0).left >= 0);
        assert!(tiles(v, 0).gap(0).left >= 0);
    }

    #[test]
    fn a_divider_starts_a_new_row() {
        // Two tiles, a divider, seven tiles, and a section with nothing in it.
        let mut dividers = vec![false; 11];
        (dividers[2], dividers[10]) = (true, true);
        let f = View { dpi: 96 }.flow(dividers, 0);
        let a = &f.areas;
        assert_eq!((a[2].top, a[3].top), (a[0].bottom, a[2].bottom));
        assert_eq!((a[3].left, a[9].left), (a[0].left, a[0].left));
        assert_eq!((a[8].top, a[9].top), (a[3].top, a[3].bottom));
        // Empty room beside a short row belongs to the section of that row.
        let y = a[1].top + 10;
        assert_eq!(f.drop_at(a[1].right + 50, y, true), Some(Drop::Gap(2)));
        assert_eq!(f.drop_at(a[2].left, a[2].top + 1, true), Some(Drop::Gap(2)));
        let below = a[2].bottom - 1;
        assert_eq!(f.drop_at(a[2].left, below, true), Some(Drop::Gap(3)));
        assert_eq!(f.gap(2).top, a[1].top + 12);
        assert!(f.gap(11).top > a[10].top);
        // The arrow keys visit the dividers on their way.
        assert_eq!(
            (f.vertical(1, true), f.vertical(2, true)),
            (Some(2), Some(3))
        );
        assert_eq!(
            (f.vertical(8, true), f.vertical(3, false)),
            (Some(9), Some(2))
        );
        assert_eq!((f.vertical(0, false), f.vertical(10, true)), (None, None));
    }

    #[test]
    fn more_than_fits_scrolls_and_stops_at_the_end() {
        for dpi in [96, 144] {
            let v = View { dpi };
            assert_eq!(tiles(v, 18).most, 0);
            let end = v.flow(vec![false; 60], 1_000_000);
            assert_eq!(end.scroll, end.most);
            assert_eq!(end.areas[59].bottom, v.pins().bottom);
            // What has scrolled out of view cannot be clicked.
            let hidden = end.areas[0];
            assert_eq!(end.at(hidden.left + 5, hidden.top + 5), None);
            assert_eq!(v.flow(vec![false; 60], -5).scroll, 0);
            let seen = v.pins();
            assert_eq!(reveal(end.areas[59], seen), 0);
            assert_eq!(reveal(hidden, seen), hidden.top - seen.top);
            assert_eq!(v.thumb(seen, 0, 0), None);
            let thumb = v.thumb(seen, end.most, end.most).unwrap();
            assert!(thumb.bottom <= seen.bottom && thumb.top > seen.top);
        }
    }

    #[test]
    fn hits_match_the_layout() {
        let v = View { dpi: 144 };
        let t = tiles(v, 12).areas[8];
        assert_eq!(tiles(v, 12).at(t.left + 5, t.top + 5), Some(8));
        assert_eq!(tiles(v, 8).at(t.left + 5, t.top + 5), None);
        let row = v.row(2);
        assert_eq!(v.row_at(row.left, row.top, 8, 0), Some(2));
        assert_eq!(v.row_at(row.left, row.top, 20, v.row(1).height()), Some(3));
        assert_eq!(v.most_scroll(MOST), 0);
        assert_eq!(v.row(19).bottom - v.most_scroll(20), v.results().bottom);
    }
}
