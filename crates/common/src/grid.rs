//! Where desktop icons sit. Icons fill columns from the top left, like
//! Explorer, and stay where the user puts them, on any monitor.

use std::collections::{HashMap, HashSet};

/// One place for an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    /// The number that Windows gives the monitor.
    pub screen: u16,
    pub column: u16,
    pub row: u16,
}

/// The cells of one monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub screen: u16,
    pub columns: u16,
    pub rows: u16,
}

impl Grid {
    /// As many cells as fit in `room`, for icons of `icon` by `icon`. Both are
    /// in units of 96 DPI. This is how Explorer spaces icons, so that places
    /// copied from it fit.
    pub fn fitting(screen: u16, room: (i32, i32), icon: i32) -> Self {
        let count = |room: i32, cell: i32| (room / cell).clamp(1, 500) as u16;
        Self {
            screen,
            columns: count(room.0, (icon + 16).max(75)),
            rows: count(room.1, icon + 52),
        }
    }

    fn cells(self) -> impl Iterator<Item = Cell> {
        (0..self.columns).flat_map(move |column| {
            (0..self.rows).map(move |row| Cell {
                screen: self.screen,
                column,
                row,
            })
        })
    }

    /// The cell at this column and row, or the nearest one that exists.
    pub fn clamp(&self, column: i32, row: i32) -> Cell {
        Cell {
            screen: self.screen,
            column: column.clamp(0, i32::from(self.columns) - 1) as u16,
            row: row.clamp(0, i32::from(self.rows) - 1) as u16,
        }
    }

    fn nearest_free(&self, want: Cell, taken: &HashSet<Cell>) -> Cell {
        let distance = |cell: &Cell| {
            let across = i32::from(cell.column) - i32::from(want.column);
            let down = i32::from(cell.row) - i32::from(want.row);
            across * across + down * down
        };
        self.cells()
            .filter(|cell| !taken.contains(cell))
            .min_by_key(distance)
            .unwrap_or(want)
    }
}

/// Every monitor, the main one first. Never empty when it is used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grids(pub Vec<Grid>);

impl Grids {
    fn on(&self, screen: u16) -> Option<&Grid> {
        self.0.iter().find(|g| g.screen == screen)
    }

    /// Give every icon a cell. Saved places win, then icons whose place is
    /// taken or no longer exists go as near to it as they can, and the rest
    /// fill the gaps on the main monitor.
    pub fn arrange(&self, names: &[String], saved: &HashMap<String, Cell>) -> Vec<Cell> {
        let Some(main) = self.0.first() else {
            return Vec::new();
        };
        let mut taken = HashSet::new();
        let mut cells: Vec<Option<Cell>> = names
            .iter()
            .map(|name| {
                let cell = *saved.get(name)?;
                let grid = self.on(cell.screen)?;
                let exists = cell.column < grid.columns && cell.row < grid.rows;
                (exists && taken.insert(cell)).then_some(cell)
            })
            .collect();
        for (cell, name) in cells.iter_mut().zip(names) {
            if let (None, Some(want)) = (&cell, saved.get(name)) {
                let grid = self.on(want.screen).unwrap_or(main);
                let near = grid.clamp(want.column.into(), want.row.into());
                let free = grid.nearest_free(near, &taken);
                taken.insert(free);
                *cell = Some(free);
            }
        }
        // A full monitor stacks icons in its last cell.
        let last = main.clamp(i32::MAX, i32::MAX);
        let mut gaps = main.cells();
        cells
            .into_iter()
            .map(|cell| cell.unwrap_or_else(|| gaps.find(|c| taken.insert(*c)).unwrap_or(last)))
            .collect()
    }

    /// Fill the cells of every monitor again, in `order`, which holds places in
    /// `cells`. Icons stay on the monitor they are on.
    pub fn line_up(&self, cells: &mut [Cell], order: &[usize]) {
        for grid in &self.0 {
            let last = grid.clamp(i32::MAX, i32::MAX);
            let mut free = grid.cells();
            for &i in order {
                if let Some(cell) = cells.get_mut(i).filter(|c| c.screen == grid.screen) {
                    *cell = free.next().unwrap_or(last);
                }
            }
        }
    }

    /// Move the selected icons so that `lead`, one of them, lands on `to`. The
    /// others keep their distance to it. An icon that would land on another
    /// one goes to the nearest gap.
    pub fn move_to(&self, cells: &mut [Cell], selected: &[usize], lead: usize, to: Cell) {
        let (Some(grid), Some(&from)) = (self.on(to.screen), cells.get(lead)) else {
            return;
        };
        let columns = i32::from(to.column) - i32::from(from.column);
        let rows = i32::from(to.row) - i32::from(from.row);
        let mut taken: HashSet<Cell> = cells
            .iter()
            .enumerate()
            .filter(|(i, _)| !selected.contains(i))
            .map(|(_, c)| *c)
            .collect();
        for &i in selected {
            let Some(cell) = cells.get_mut(i) else {
                continue;
            };
            let want = grid.clamp(i32::from(cell.column) + columns, i32::from(cell.row) + rows);
            *cell = grid.nearest_free(want, &taken);
            taken.insert(*cell);
        }
    }
}

/// Saved as `screen,column,row,name`. The name is last, because it can contain
/// commas.
pub fn to_line(name: &str, c: Cell) -> String {
    format!("{},{},{},{name}", c.screen, c.column, c.row)
}

pub fn from_line(line: &str) -> Option<(String, Cell)> {
    let mut parts = line.splitn(4, ',');
    let mut number = || parts.next()?.parse().ok();
    let cell = Cell {
        screen: number()?,
        column: number()?,
        row: number()?,
    };
    Some((parts.next()?.to_string(), cell))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grids() -> Grids {
        let grid = |screen, columns, rows| Grid {
            screen,
            columns,
            rows,
        };
        Grids(vec![grid(2, 3, 2), grid(1, 4, 4)])
    }

    fn at(screen: u16, column: u16, row: u16) -> Cell {
        Cell {
            screen,
            column,
            row,
        }
    }

    fn n(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn saved(places: &[(&str, Cell)]) -> HashMap<String, Cell> {
        places.iter().map(|(n, c)| (n.to_string(), *c)).collect()
    }

    #[test]
    fn cells_are_as_large_as_in_explorer() {
        // Measured on Windows 11: a 2560 x 1392 work area with icons of 59.
        let grid = Grid::fitting(1, (2560, 1392), 59);
        assert_eq!((grid.columns, grid.rows), (34, 12));
        let tiny = Grid::fitting(1, (10, 10), 48);
        assert_eq!((tiny.columns, tiny.rows), (1, 1));
    }

    #[test]
    fn new_icons_fill_columns_around_saved_ones() {
        let saved = saved(&[("b", at(2, 0, 0)), ("c", at(1, 3, 3))]);
        assert_eq!(
            grids().arrange(&n(&["a", "b", "c", "d"]), &saved),
            [at(2, 0, 1), at(2, 0, 0), at(1, 3, 3), at(2, 1, 0)]
        );
    }

    #[test]
    fn places_that_are_gone_or_taken_turn_into_near_ones() {
        // Off the edge, on a monitor that was unplugged, and used twice.
        let saved = saved(&[
            ("edge", at(2, 9, 0)),
            ("gone", at(7, 0, 1)),
            ("a", at(1, 1, 1)),
            ("b", at(1, 1, 1)),
        ]);
        let cells = grids().arrange(&n(&["edge", "gone", "a", "b"]), &saved);
        assert_eq!(cells[..3], [at(2, 2, 0), at(2, 0, 1), at(1, 1, 1)]);
        assert_eq!(cells[3].screen, 1);
        assert_ne!(cells[3], cells[2]);
    }

    #[test]
    fn a_full_grid_or_none_does_not_panic() {
        let names: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        assert_eq!(grids().arrange(&names, &HashMap::new()).len(), 20);
        let nothing = Grids::default();
        assert!(nothing.arrange(&names, &HashMap::new()).is_empty());
        nothing.move_to(&mut [at(1, 0, 0)], &[0], 0, at(1, 1, 1));
    }

    #[test]
    fn moving_keeps_shape_and_avoids_others() {
        let g = grids();
        let mut cells = vec![at(2, 0, 0), at(2, 0, 1), at(2, 2, 0)];
        g.move_to(&mut cells, &[0, 1], 1, at(2, 1, 1));
        assert_eq!(cells, [at(2, 1, 0), at(2, 1, 1), at(2, 2, 0)]);
        g.move_to(&mut cells, &[0], 0, at(2, 2, 0));
        assert_ne!(cells[0], cells[2]);
        // To the other monitor, in the same shape.
        let mut cells = vec![at(2, 0, 0), at(2, 1, 1), at(2, 2, 0)];
        g.move_to(&mut cells, &[0, 1], 0, at(1, 2, 2));
        assert_eq!(cells, [at(1, 2, 2), at(1, 3, 3), at(2, 2, 0)]);
        // Not even the edge puts two in one cell.
        g.move_to(&mut cells, &[0, 1, 2], 0, at(1, 3, 3));
        assert_eq!(cells.iter().collect::<HashSet<_>>().len(), 3);
    }

    #[test]
    fn sorting_lines_icons_up_on_their_own_monitor() {
        let mut cells = vec![at(2, 2, 1), at(1, 3, 3), at(2, 1, 1), at(2, 0, 1)];
        grids().line_up(&mut cells, &[3, 1, 0, 2]);
        assert_eq!(cells, [at(2, 0, 1), at(1, 0, 0), at(2, 1, 0), at(2, 0, 0)]);
        // More than fit, and a place that does not exist.
        let mut cells = vec![at(2, 0, 0); 8];
        grids().line_up(&mut cells, &[0, 1, 2, 3, 4, 5, 6, 7, 99]);
        assert_eq!((cells[5], cells[7]), (at(2, 2, 1), at(2, 2, 1)));
    }

    #[test]
    fn lines_round_trip() {
        assert_eq!(
            from_line(&to_line("a, b.txt", at(2, 3, 4))),
            Some(("a, b.txt".into(), at(2, 3, 4)))
        );
        for bad in ["nonsense", "1,2,name", "1,2,x,name", "1,2,3"] {
            assert_eq!(from_line(bad), None, "{bad}");
        }
    }
}
