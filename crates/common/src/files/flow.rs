//! Where every item of a list goes, for one column of rows or a grid of
//! pictures, with or without group titles. Nothing is stored per item, so a
//! hundred thousand files cost no more than ten.

use std::ops::Range;

use super::sort::Group;
use crate::layout::Rect;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Flow {
    pub columns: usize,
    cell: (i32, i32),
    title: i32,
    sections: Vec<Section>,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    title: String,
    first: usize,
    count: usize,
    top: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
}

impl Flow {
    /// `cell` is the smallest width and the height of an item. Columns share
    /// what is left of `width`. `title` is the height of a group title.
    pub fn new(groups: &[Group], width: i32, cell: (i32, i32), title: i32) -> Flow {
        let columns = (width / cell.0.max(1)).max(1);
        let cell = ((width / columns).max(1), cell.1.max(1));
        let mut flow = Flow {
            columns: columns as usize,
            cell,
            title,
            ..Flow::default()
        };
        let mut first = 0;
        for g in groups {
            let top = flow.height;
            let rows = g.count.div_ceil(flow.columns) as i32;
            flow.sections.push(Section {
                title: g.title.clone(),
                first,
                count: g.count,
                top,
            });
            first += g.count;
            flow.height = top + flow.head(&g.title) + rows * cell.1;
        }
        flow
    }

    fn head(&self, title: &str) -> i32 {
        if title.is_empty() {
            0
        } else {
            self.title
        }
    }

    pub fn len(&self) -> usize {
        self.sections.last().map_or(0, |s| s.first + s.count)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn section(&self, item: usize) -> Option<&Section> {
        let after = self.sections.partition_point(|s| s.first <= item);
        let section = self.sections.get(after.checked_sub(1)?)?;
        (item < section.first + section.count).then_some(section)
    }

    /// Where an item is, from the top of the list.
    pub fn area(&self, item: usize) -> Option<Rect> {
        let s = self.section(item)?;
        let at = item - s.first;
        let (row, column) = ((at / self.columns) as i32, (at % self.columns) as i32);
        let top = s.top + self.head(&s.title) + row * self.cell.1;
        let left = column * self.cell.0;
        Some(Rect {
            left,
            top,
            right: left + self.cell.0,
            bottom: top + self.cell.1,
        })
    }

    /// The item at a point.
    pub fn at(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 {
            return None;
        }
        let after = self.sections.partition_point(|s| s.top <= y);
        let s = self.sections.get(after.checked_sub(1)?)?;
        let y = y - s.top - self.head(&s.title);
        let column = (x / self.cell.0) as usize;
        if y < 0 || column >= self.columns {
            return None;
        }
        let at = (y / self.cell.1) as usize * self.columns + column;
        (at < s.count).then_some(s.first + at)
    }

    /// The items that a strip of the list can show, and maybe a few more.
    pub fn visible(&self, top: i32, bottom: i32) -> Range<usize> {
        let edge = |y: i32, past: bool| {
            let after = self.sections.partition_point(|s| s.top <= y);
            let Some(s) = after.checked_sub(1).and_then(|i| self.sections.get(i)) else {
                return 0;
            };
            let y = (y - s.top - self.head(&s.title)).max(0);
            let row = (y / self.cell.1) as usize + usize::from(past);
            s.first + (row * self.columns).min(s.count)
        };
        edge(top.max(0), false)..edge(bottom.max(0), true)
    }

    /// Group titles between two heights: the text and where it is.
    pub fn titles(&self, top: i32, bottom: i32) -> impl Iterator<Item = (&str, usize, i32)> {
        self.sections
            .iter()
            .filter(move |s| !s.title.is_empty() && s.top < bottom && s.top + self.title > top)
            .map(|s| (s.title.as_str(), s.count, s.top))
    }

    /// Every item that touches a rectangle.
    pub fn within(&self, area: Rect) -> Vec<usize> {
        let touches = |i: &usize| {
            self.area(*i).is_some_and(|a| {
                a.left < area.right
                    && a.right > area.left
                    && a.top < area.bottom
                    && a.bottom > area.top
            })
        };
        self.visible(area.top, area.bottom)
            .filter(touches)
            .collect()
    }

    /// The next item for an arrow key. Stays put at the edges.
    pub fn step(&self, item: usize, step: Step) -> usize {
        let last = self.len().saturating_sub(1);
        let Some(area) = self.area(item) else {
            return 0;
        };
        match step {
            Step::Left => item.saturating_sub(1),
            Step::Right => (item + 1).min(last),
            Step::Up | Step::Down => {
                // Look one row on, across any title in between.
                let x = (area.left + area.right) / 2;
                let direction = if step == Step::Up { -1 } else { 1 };
                let y = (area.top + area.bottom) / 2 + direction * self.cell.1;
                let near = self
                    .at(x, y)
                    .or_else(|| self.at(x, y + direction * self.title));
                near.unwrap_or_else(|| self.short_row(item, step))
            }
        }
    }

    /// The row above or below is shorter than this column.
    fn short_row(&self, item: usize, step: Step) -> usize {
        let Some(s) = self.section(item) else {
            return item;
        };
        let row = (item - s.first) / self.columns;
        if step == Step::Down {
            let last_row = (s.count - 1) / self.columns;
            if row < last_row {
                return s.first + s.count - 1;
            }
            let next = s.first + s.count;
            return match self.section(next) {
                Some(n) => next + (n.count - 1).min((item - s.first) % self.columns),
                None => item,
            };
        }
        if row > 0 || s.first == 0 {
            return item;
        }
        s.first - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(counts: &[usize], width: i32, titles: bool) -> Flow {
        let groups: Vec<Group> = counts
            .iter()
            .map(|&count| Group {
                title: if titles { "t".into() } else { String::new() },
                count,
            })
            .collect();
        Flow::new(&groups, width, (100, 20), 30)
    }

    #[test]
    fn every_item_is_found_where_it_is_drawn() {
        for f in [
            flow(&[7, 1, 12], 350, true),
            flow(&[500], 90, false),
            flow(&[0], 100, false),
        ] {
            let mut bottom = 0;
            for i in 0..f.len() {
                let a = f.area(i).unwrap();
                assert_eq!(f.at(a.left, a.top), Some(i));
                assert_eq!(f.at(a.right - 1, a.bottom - 1), Some(i));
                bottom = bottom.max(a.bottom);
            }
            assert_eq!(f.height, bottom);
            assert_eq!(f.area(f.len()), None);
        }
    }

    #[test]
    fn the_visible_range_misses_nothing() {
        let f = flow(&[7, 1, 12, 40], 350, true);
        for top in 0..f.height {
            let bottom = top + 50;
            let range = f.visible(top, bottom);
            for i in 0..f.len() {
                let a = f.area(i).unwrap();
                if a.top < bottom && a.bottom > top {
                    assert!(range.contains(&i), "{i} at {top}");
                }
            }
            assert!(range.len() <= 24, "{} at {top}", range.len());
        }
        assert_eq!(flow(&[100_000], 90, false).visible(0, 100).len(), 6);
    }

    #[test]
    fn arrows_cross_titles_and_short_rows() {
        // Rows: 0 1 2 | 3 4 5 | 6, then 7, then 8 9 10 | 11.
        let f = flow(&[7, 1, 4], 300, true);
        assert_eq!(f.step(1, Step::Down), 4);
        assert_eq!(f.step(5, Step::Down), 6);
        assert_eq!(f.step(6, Step::Down), 7);
        assert_eq!(f.step(7, Step::Down), 8);
        assert_eq!(f.step(9, Step::Up), 7);
        assert_eq!(f.step(8, Step::Up), 7);
        assert_eq!(f.step(1, Step::Up), 1);
        assert_eq!(f.step(11, Step::Down), 11);
        assert_eq!((f.step(0, Step::Left), f.step(11, Step::Right)), (0, 11));
    }

    #[test]
    fn boxes_catch_what_they_touch() {
        let f = flow(&[9], 300, false);
        let area = Rect {
            left: 150,
            top: 5,
            right: 260,
            bottom: 25,
        };
        assert_eq!(f.within(area), [1, 2, 4, 5]);
    }
}
