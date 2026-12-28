//! Taskbar buttons: pinned apps, running apps and the order they appear in.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group<W> {
    /// The app's identity: its AppUserModelID or its program path.
    pub key: String,
    pub pinned: bool,
    pub windows: Vec<W>,
}

/// Remembers pins and the order the user has dragged buttons into.
#[derive(Debug, Default)]
pub struct Order {
    /// Every known key, in display order.
    keys: Vec<String>,
    pinned: Vec<String>,
}

pub fn same_app(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn position(list: &[String], key: &str) -> Option<usize> {
    list.iter().position(|k| same_app(k, key))
}

impl Order {
    pub fn new(pins: Vec<String>) -> Self {
        Self {
            keys: pins.clone(),
            pinned: pins,
        }
    }

    /// Pins in display order, ready to save.
    pub fn pins(&self) -> Vec<String> {
        self.keys
            .iter()
            .filter(|k| self.is_pinned(k))
            .cloned()
            .collect()
    }

    pub fn is_pinned(&self, key: &str) -> bool {
        position(&self.pinned, key).is_some()
    }

    pub fn set_pinned(&mut self, key: &str, pin: bool) {
        match (pin, position(&self.pinned, key)) {
            (true, None) => {
                self.pinned.push(key.to_string());
                if position(&self.keys, key).is_none() {
                    self.keys.push(key.to_string());
                }
            }
            (false, Some(i)) => {
                self.pinned.remove(i);
            }
            _ => {}
        }
    }

    /// Group windows by app. Apps keep their place while they run or are pinned.
    pub fn group<W: Copy>(&mut self, windows: &[(W, String)]) -> Vec<Group<W>> {
        self.keys.retain(|k| {
            position(&self.pinned, k).is_some() || windows.iter().any(|(_, w)| same_app(w, k))
        });
        for (_, key) in windows {
            if position(&self.keys, key).is_none() {
                self.keys.push(key.clone());
            }
        }
        self.keys
            .iter()
            .map(|key| Group {
                key: key.clone(),
                pinned: self.is_pinned(key),
                windows: windows
                    .iter()
                    .filter(|(_, k)| same_app(k, key))
                    .map(|(w, _)| *w)
                    .collect(),
            })
            .collect()
    }

    /// Move the button at `from` so that it ends up at `to`.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from < self.keys.len() && to < self.keys.len() {
            let key = self.keys.remove(from);
            self.keys.insert(to, key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(groups: &[Group<i32>]) -> Vec<(&str, usize)> {
        groups
            .iter()
            .map(|g| (g.key.as_str(), g.windows.len()))
            .collect()
    }

    fn w(list: &[(i32, &str)]) -> Vec<(i32, String)> {
        list.iter().map(|(a, b)| (*a, b.to_string())).collect()
    }

    #[test]
    fn pins_come_first_and_windows_are_grouped() {
        let mut o = Order::new(vec!["Files".into(), "Mail".into()]);
        let g = o.group(&w(&[(1, "code"), (2, "MAIL"), (3, "code")]));
        assert_eq!(names(&g), [("Files", 0), ("Mail", 1), ("code", 2)]);
        assert!(g[1].pinned && !g[2].pinned);
    }

    #[test]
    fn dragging_survives_windows_opening_and_closing() {
        let mut o = Order::default();
        o.group(&w(&[(1, "a"), (2, "b"), (3, "c")]));
        o.reorder(2, 0);
        assert_eq!(
            names(&o.group(&w(&[(1, "a"), (3, "c"), (4, "d")]))),
            [("c", 1), ("a", 1), ("d", 1)]
        );
        o.reorder(9, 0);
    }

    #[test]
    fn pinned_order_is_saved_as_shown() {
        let mut o = Order::new(vec!["a".into(), "b".into()]);
        o.group(&w(&[(1, "c")]));
        o.set_pinned("C", true);
        o.reorder(2, 0);
        assert_eq!(o.pins(), ["c", "a", "b"]);
        o.set_pinned("a", false);
        assert_eq!(names(&o.group(&[])), [("c", 0), ("b", 0)]);
    }
}
