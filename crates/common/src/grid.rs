//! Where desktop icons sit. Icons fill columns from the top left, like
//! Explorer, and stay where the user puts them.

use std::collections::{HashMap, HashSet};

/// Column, then row.
pub type Cell = (u16, u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub columns: u16,
    pub rows: u16,
}

impl Grid {
    pub fn new(columns: i32, rows: i32) -> Self {
        Self {
            columns: columns.clamp(1, 500) as u16,
            rows: rows.clamp(1, 500) as u16,
        }
    }

    fn contains(&self, (c, r): Cell) -> bool {
        c < self.columns && r < self.rows
    }

    /// The first free cell. A full grid stacks icons in the last cell.
    fn first_free(&self, taken: &HashSet<Cell>) -> Cell {
        (0..self.columns)
            .flat_map(|c| (0..self.rows).map(move |r| (c, r)))
            .find(|cell| !taken.contains(cell))
            .unwrap_or((self.columns - 1, self.rows - 1))
    }

    fn nearest_free(&self, want: Cell, taken: &HashSet<Cell>) -> Cell {
        let distance = |(c, r): &Cell| {
            let (dc, dr) = (
                i32::from(*c) - i32::from(want.0),
                i32::from(*r) - i32::from(want.1),
            );
            dc * dc + dr * dr
        };
        (0..self.columns)
            .flat_map(|c| (0..self.rows).map(move |r| (c, r)))
            .filter(|cell| !taken.contains(cell))
            .min_by_key(distance)
            .unwrap_or(want)
    }

    /// Give every icon a cell. Saved positions win; the rest fill the gaps.
    pub fn arrange(&self, names: &[String], saved: &HashMap<String, Cell>) -> Vec<Cell> {
        let mut taken = HashSet::new();
        let kept: Vec<Option<Cell>> = names
            .iter()
            .map(|n| {
                saved
                    .get(n)
                    .copied()
                    .filter(|c| self.contains(*c) && taken.insert(*c))
            })
            .collect();
        kept.into_iter()
            .map(|cell| {
                cell.unwrap_or_else(|| {
                    let free = self.first_free(&taken);
                    taken.insert(free);
                    free
                })
            })
            .collect()
    }

    /// Move the selected icons by a number of cells, keeping their shape. An
    /// icon that would land on another one goes to the nearest gap.
    pub fn move_by(&self, cells: &mut [Cell], selected: &[usize], columns: i32, rows: i32) {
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
            let want = (
                (i32::from(cell.0) + columns).clamp(0, i32::from(self.columns) - 1) as u16,
                (i32::from(cell.1) + rows).clamp(0, i32::from(self.rows) - 1) as u16,
            );
            *cell = self.nearest_free(want, &taken);
            taken.insert(*cell);
        }
    }
}

/// Saved as `column,row,name`, because a file name can contain commas.
pub fn to_line(name: &str, (c, r): Cell) -> String {
    format!("{c},{r},{name}")
}

pub fn from_line(line: &str) -> Option<(String, Cell)> {
    let mut parts = line.splitn(3, ',');
    let cell = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    Some((parts.next()?.to_string(), cell))
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Grid = Grid {
        columns: 3,
        rows: 2,
    };

    fn n(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn new_icons_fill_columns_around_saved_ones() {
        let saved = HashMap::from([("b".to_string(), (0, 0)), ("z".to_string(), (9, 9))]);
        assert_eq!(
            G.arrange(&n(&["a", "b", "z"]), &saved),
            [(0, 1), (0, 0), (1, 0)]
        );
    }

    #[test]
    fn two_icons_never_share_a_saved_cell() {
        let saved = HashMap::from([("a".to_string(), (1, 1)), ("b".to_string(), (1, 1))]);
        let cells = G.arrange(&n(&["a", "b"]), &saved);
        assert_eq!(cells, [(1, 1), (0, 0)]);
    }

    #[test]
    fn a_full_grid_does_not_panic() {
        let names: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        assert_eq!(G.arrange(&names, &HashMap::new()).len(), 20);
    }

    #[test]
    fn moving_keeps_shape_and_avoids_others() {
        let mut cells = vec![(0, 0), (0, 1), (2, 0)];
        G.move_by(&mut cells, &[0, 1], 1, 0);
        assert_eq!(cells, [(1, 0), (1, 1), (2, 0)]);
        G.move_by(&mut cells, &[0], 1, 0);
        assert_ne!(cells[0], (2, 0));
        G.move_by(&mut cells, &[0, 1, 2], 99, 99);
        assert_eq!(cells.iter().collect::<HashSet<_>>().len(), 3);
        assert!(cells.iter().all(|c| G.contains(*c)));
    }

    #[test]
    fn lines_round_trip() {
        assert_eq!(
            from_line(&to_line("a, b.txt", (3, 4))),
            Some(("a, b.txt".into(), (3, 4)))
        );
        assert_eq!(from_line("nonsense"), None);
    }
}
