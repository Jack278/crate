//! How a folder is shown, and remembering that for each folder.

use super::sort::{words, GroupBy, SortBy};

words!(View {
    Details = "details",
    List = "list",
    Tiles = "tiles",
    Medium = "medium",
    Large = "large",
    ExtraLarge = "extra-large",
});

impl View {
    pub fn title(self) -> &'static str {
        match self {
            View::Details => "Details",
            View::List => "List",
            View::Tiles => "Tiles",
            View::Medium => "Medium icons",
            View::Large => "Large icons",
            View::ExtraLarge => "Extra large icons",
        }
    }

    /// The smallest cell and the size of its picture, at 96 DPI. Details takes
    /// the whole width.
    pub fn cell(self, compact: bool) -> ((i32, i32), i32) {
        match (self, compact) {
            (View::Details, false) => ((i32::MAX / 4, 34), 16),
            (View::Details, true) => ((i32::MAX / 4, 26), 16),
            (View::List, false) => ((240, 34), 16),
            (View::List, true) => ((220, 26), 16),
            (View::Tiles, _) => ((250, 66), 40),
            (View::Medium, _) => ((112, 112), 48),
            (View::Large, _) => ((152, 156), 96),
            (View::ExtraLarge, _) => ((272, 280), 224),
        }
    }

    /// The next larger or smaller view, for Ctrl and the mouse wheel.
    pub fn zoom(self, larger: bool) -> View {
        let at = View::ALL.iter().position(|v| *v == self).unwrap_or(0);
        let next = if larger {
            (at + 1).min(View::ALL.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        View::ALL[next]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub view: View,
    pub by: SortBy,
    pub descending: bool,
    pub group: GroupBy,
}

/// What the user chose for single folders. The most recent choice is last.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Views(Vec<(String, Shown)>);

/// Old choices are forgotten beyond this many folders.
const MOST: usize = 1_000;

impl Views {
    pub fn from_lines(lines: &[String]) -> Views {
        let read = |line: &String| {
            let mut fields = line.splitn(5, '\t');
            let view = View::from_word(fields.next()?)?;
            let by = SortBy::from_word(fields.next()?)?;
            let descending = fields.next()? == "down";
            let group = GroupBy::from_word(fields.next()?)?;
            let folder = fields.next()?.to_string();
            let shown = Shown {
                view,
                by,
                descending,
                group,
            };
            Some((folder, shown))
        };
        Views(lines.iter().filter_map(read).collect())
    }

    pub fn to_lines(&self) -> Vec<String> {
        let line = |(folder, s): &(String, Shown)| {
            let way = if s.descending { "down" } else { "up" };
            let (view, by, group) = (s.view.word(), s.by.word(), s.group.word());
            format!("{view}\t{by}\t{way}\t{group}\t{folder}")
        };
        self.0.iter().map(line).collect()
    }

    pub fn of(&self, folder: &str) -> Option<Shown> {
        let same = |(f, _): &&(String, Shown)| f.eq_ignore_ascii_case(folder);
        self.0.iter().rfind(same).map(|(_, s)| *s)
    }

    pub fn set(&mut self, folder: &str, shown: Shown) {
        self.0.retain(|(f, _)| !f.eq_ignore_ascii_case(folder));
        self.0.push((folder.to_string(), shown));
        if self.0.len() > MOST {
            self.0.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept_per_folder() {
        let mut v = Views::default();
        let mut shown = Shown {
            view: View::Large,
            by: SortBy::Size,
            descending: true,
            group: GroupBy::Type,
        };
        v.set(r"C:\a", shown);
        shown.view = View::List;
        v.set(r"c:\A", shown);
        assert_eq!(v.of(r"C:\a"), Some(shown));
        assert_eq!(Views::from_lines(&v.to_lines()), v);
        for i in 0..MOST + 5 {
            v.set(&i.to_string(), shown);
        }
        assert_eq!((v.0.len(), v.of(r"C:\a")), (MOST, None));
        assert_eq!(Views::from_lines(&["large\tsize".into()]), Views::default());
    }

    #[test]
    fn zooming_stops_at_both_ends() {
        assert_eq!(View::Details.zoom(false), View::Details);
        assert_eq!(View::ExtraLarge.zoom(true), View::ExtraLarge);
        assert_eq!(View::Tiles.zoom(true), View::Medium);
    }
}
