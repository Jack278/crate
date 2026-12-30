//! What is pinned in Start: apps, named folders of apps, and the dividers that
//! separate one section from the next.

/// Marks a folder in the saved list. App ids never start like this.
const FOLDER: &str = "folder: ";
/// Marks an app that belongs to the folder above it.
const INSIDE: &str = "  ";
/// Marks a divider. What follows it, up to the next one, is a section.
const SECTION: &str = "section: ";
const MOST_NAME: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tile {
    App(String),
    Folder {
        name: String,
        apps: Vec<String>,
    },
    /// A divider with the name of the section below it, which can be empty.
    Section(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tiles(Vec<Tile>);

/// Move an item to the gap before `gap`, counting gaps before it is lifted out.
fn shift<T>(list: &mut Vec<T>, from: usize, gap: usize) {
    if from < list.len() && gap <= list.len() {
        let item = list.remove(from);
        list.insert(if gap > from { gap - 1 } else { gap }, item);
    }
}

impl Tiles {
    /// A plain list of app ids, as saved by older versions, also works.
    pub fn from_lines(lines: &[String]) -> Self {
        let mut tiles = Vec::new();
        for line in lines {
            if let Some(name) = line.strip_prefix(FOLDER) {
                tiles.push(Tile::Folder {
                    name: name.to_string(),
                    apps: Vec::new(),
                });
            } else if let Some(name) = line.strip_prefix(SECTION) {
                tiles.push(Tile::Section(name.to_string()));
            } else if let Some(app) = line.strip_prefix(INSIDE) {
                match tiles.last_mut() {
                    Some(Tile::Folder { apps, .. }) => apps.push(app.to_string()),
                    _ => tiles.push(Tile::App(app.to_string())),
                }
            } else {
                tiles.push(Tile::App(line.clone()));
            }
        }
        Self(tiles)
    }

    pub fn to_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for tile in &self.0 {
            match tile {
                Tile::App(id) => lines.push(id.clone()),
                Tile::Folder { name, apps } => {
                    lines.push(format!("{FOLDER}{name}"));
                    lines.extend(apps.iter().map(|a| format!("{INSIDE}{a}")));
                }
                Tile::Section(name) => lines.push(format!("{SECTION}{name}")),
            }
        }
        lines
    }

    pub fn list(&self) -> &[Tile] {
        &self.0
    }

    pub fn folder(&self, at: usize) -> Option<(&str, &[String])> {
        match self.0.get(at)? {
            Tile::Folder { name, apps } => Some((name, apps)),
            Tile::App(_) | Tile::Section(_) => None,
        }
    }

    /// The name of a folder or a section.
    pub fn name(&self, at: usize) -> Option<&str> {
        match self.0.get(at)? {
            Tile::Folder { name, .. } | Tile::Section(name) => Some(name),
            Tile::App(_) => None,
        }
    }

    /// Start a new section with the tile at `at`.
    pub fn divide(&mut self, at: usize) {
        if at <= self.0.len() {
            self.0.insert(at, Tile::Section("New section".into()));
        }
    }

    /// Take a divider away. Its tiles join the section above.
    pub fn join_sections(&mut self, at: usize) {
        if let Some(Tile::Section(_)) = self.0.get(at) {
            self.0.remove(at);
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.0.iter().any(|t| match t {
            Tile::App(app) => app == id,
            Tile::Folder { apps, .. } => apps.iter().any(|a| a == id),
            Tile::Section(_) => false,
        })
    }

    pub fn pin(&mut self, id: &str) {
        if !self.contains(id) {
            self.0.push(Tile::App(id.to_string()));
        }
    }

    /// Remove an app wherever it is. A folder left empty goes too.
    pub fn unpin(&mut self, id: &str) {
        self.0.retain_mut(|t| match t {
            Tile::App(app) => app != id,
            Tile::Folder { apps, .. } => {
                let had = apps.len();
                apps.retain(|a| a != id);
                !apps.is_empty() || had == 0
            }
            Tile::Section(_) => true,
        });
    }

    pub fn shift(&mut self, from: usize, gap: usize) {
        shift(&mut self.0, from, gap);
    }

    pub fn shift_inside(&mut self, folder: usize, from: usize, gap: usize) {
        if let Some(Tile::Folder { apps, .. }) = self.0.get_mut(folder) {
            shift(apps, from, gap);
        }
    }

    /// Drop the app at `from` onto another tile. Two apps make a new folder.
    /// Returns where the folder is, and whether it is new.
    pub fn combine(&mut self, from: usize, onto: usize) -> Option<(usize, bool)> {
        let Some(Tile::App(id)) = self.0.get(from).cloned() else {
            return None;
        };
        if from == onto {
            return None;
        }
        let new = match self.0.get_mut(onto)? {
            Tile::Section(_) => return None,
            Tile::Folder { apps, .. } => {
                apps.push(id);
                false
            }
            tile @ Tile::App(_) => {
                let Tile::App(first) = tile.clone() else {
                    return None;
                };
                *tile = Tile::Folder {
                    name: "New folder".into(),
                    apps: vec![first, id],
                };
                true
            }
        };
        self.0.remove(from);
        Some((if from < onto { onto - 1 } else { onto }, new))
    }

    /// Turn a single app into a folder of its own.
    pub fn wrap(&mut self, at: usize) {
        if let Some(tile) = self.0.get_mut(at) {
            if let Tile::App(id) = tile.clone() {
                *tile = Tile::Folder {
                    name: "New folder".into(),
                    apps: vec![id],
                };
            }
        }
    }

    /// Move an app out, to just after its folder. False if the folder has gone
    /// because that was the last one.
    pub fn take_out(&mut self, folder: usize, at: usize) -> bool {
        let Some(Tile::Folder { apps, .. }) = self.0.get_mut(folder) else {
            return false;
        };
        if at >= apps.len() {
            return true;
        }
        let id = apps.remove(at);
        let empty = apps.is_empty();
        self.0.insert(folder + 1, Tile::App(id));
        if empty {
            self.0.remove(folder);
        }
        !empty
    }

    /// A blank name is ignored for a folder, because it would leave nothing to
    /// read. A section without one is a plain line.
    pub fn rename(&mut self, at: usize, to: &str) {
        let to: String = to.trim().chars().take(MOST_NAME).collect();
        match self.0.get_mut(at) {
            Some(Tile::Folder { name, .. }) if !to.is_empty() => *name = to,
            Some(Tile::Section(name)) => *name = to,
            _ => {}
        }
    }

    /// Put a folder's apps back in its place.
    pub fn ungroup(&mut self, folder: usize) {
        if let Some(Tile::Folder { apps, .. }) = self.0.get(folder).cloned() {
            self.0
                .splice(folder..=folder, apps.into_iter().map(Tile::App));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiles(lines: &[&str]) -> Tiles {
        Tiles::from_lines(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn folders_round_trip_and_old_lists_still_load() {
        let lines = ["a", "folder: Work & play", "  b", "  c", "d"];
        let t = tiles(&lines);
        assert_eq!(t.to_lines(), lines);
        let (name, apps) = t.folder(1).unwrap();
        assert_eq!((name, apps.len()), ("Work & play", 2));
        assert_eq!(tiles(&["a", "b"]).list().len(), 2);
        assert_eq!(tiles(&["  stray"]).to_lines(), ["stray"]);
    }

    #[test]
    fn dropping_on_an_app_makes_a_folder_and_on_a_folder_joins_it() {
        let mut t = tiles(&["a", "b", "c"]);
        assert_eq!(t.combine(0, 2), Some((1, true)));
        assert_eq!(t.to_lines(), ["b", "folder: New folder", "  c", "  a"]);
        assert_eq!(t.combine(0, 1), Some((0, false)));
        assert_eq!(t.folder(0).unwrap().1, ["c", "a", "b"]);
        assert_eq!(t.combine(0, 0), None);
        assert_eq!(t.combine(9, 0), None);
    }

    #[test]
    fn folders_do_not_go_inside_folders() {
        let mut t = tiles(&["folder: A", "  a", "folder: B", "  b"]);
        let before = t.clone();
        assert_eq!(t.combine(0, 1), None);
        assert_eq!(t, before);
    }

    #[test]
    fn gaps_are_counted_before_lifting() {
        let mut t = tiles(&["a", "b", "c"]);
        t.shift(0, 3);
        assert_eq!(t.to_lines(), ["b", "c", "a"]);
        t.shift(2, 0);
        assert_eq!(t.to_lines(), ["a", "b", "c"]);
        t.shift(1, 1);
        t.shift(1, 2);
        t.shift(7, 0);
        t.shift(0, 9);
        assert_eq!(t.to_lines(), ["a", "b", "c"]);
    }

    #[test]
    fn apps_leave_folders_and_empty_folders_go() {
        let mut t = tiles(&["folder: F", "  a", "  b", "c"]);
        assert!(t.take_out(0, 0));
        assert_eq!(t.to_lines(), ["folder: F", "  b", "a", "c"]);
        assert!(!t.take_out(0, 0));
        assert_eq!(t.to_lines(), ["b", "a", "c"]);
        t.wrap(1);
        t.rename(1, "  ");
        t.rename(1, " Mine ");
        assert_eq!(t.folder(1).unwrap().0, "Mine");
        t.unpin("a");
        assert_eq!(t.to_lines(), ["b", "c"]);
    }

    #[test]
    fn dividers_make_sections_and_nothing_goes_into_them() {
        let mut t = tiles(&["a", "folder: F", "  b", "c"]);
        t.divide(1);
        t.rename(1, " Work ");
        let lines = ["a", "section: Work", "folder: F", "  b", "c"];
        assert_eq!(t.to_lines(), lines);
        assert_eq!(tiles(&lines), t);
        assert_eq!((t.name(1), t.name(2)), (Some("Work"), Some("F")));
        assert_eq!(t.folder(1), None);
        assert_eq!(t.combine(0, 1), None);
        assert!(!t.contains("Work"));
        // A plain line has no name.
        t.rename(1, " ");
        assert_eq!(Tiles::from_lines(&t.to_lines()), t);
        t.unpin("a");
        t.join_sections(1);
        assert_eq!(t.to_lines(), ["section: ", "folder: F", "  b", "c"]);
        t.join_sections(0);
        assert_eq!(t.to_lines(), ["folder: F", "  b", "c"]);
    }

    #[test]
    fn ungrouping_keeps_the_place() {
        let mut t = tiles(&["x", "folder: F", "  a", "  b", "y"]);
        t.ungroup(1);
        assert_eq!(t.to_lines(), ["x", "a", "b", "y"]);
    }
}
