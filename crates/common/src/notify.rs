//! The notification list.

use std::collections::VecDeque;

const MAX_KEPT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Already formatted for display, such as "14:05".
    pub time: String,
}

#[derive(Debug, Default)]
pub struct Notifications {
    /// Newest first.
    items: VecDeque<Notification>,
    next: u64,
    pub unread: usize,
    pub do_not_disturb: bool,
}

impl Notifications {
    pub fn new(do_not_disturb: bool) -> Self {
        Self {
            do_not_disturb,
            ..Self::default()
        }
    }

    /// Record a notification. Returns it if a toast should be shown.
    pub fn push(&mut self, app: &str, title: &str, body: &str, time: &str) -> Option<Notification> {
        if title.trim().is_empty() && body.trim().is_empty() {
            return None;
        }
        self.next += 1;
        let item = Notification {
            id: self.next,
            app: app.to_string(),
            title: title.trim().to_string(),
            body: body.trim().to_string(),
            time: time.to_string(),
        };
        self.items.push_front(item.clone());
        self.items.truncate(MAX_KEPT);
        self.unread = (self.unread + 1).min(self.items.len());
        (!self.do_not_disturb).then_some(item)
    }

    /// Grouped by app. The app with the newest notification comes first.
    pub fn groups(&self) -> Vec<(&str, Vec<&Notification>)> {
        let mut groups: Vec<(&str, Vec<&Notification>)> = Vec::new();
        for item in &self.items {
            match groups.iter_mut().find(|(app, _)| *app == item.app) {
                Some((_, list)) => list.push(item),
                None => groups.push((&item.app, vec![item])),
            }
        }
        groups
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|i| i.id != id);
        self.unread = self.unread.min(self.items.len());
    }

    pub fn dismiss_app(&mut self, app: &str) {
        self.items.retain(|i| i.app != app);
        self.unread = self.unread.min(self.items.len());
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.unread = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_app_newest_first() {
        let mut n = Notifications::default();
        for (app, title) in [("Mail", "1"), ("Chat", "2"), ("Mail", "3")] {
            assert!(n.push(app, title, "", "9:00").is_some());
        }
        let groups = n.groups();
        assert_eq!(
            groups.iter().map(|g| (g.0, g.1.len())).collect::<Vec<_>>(),
            [("Mail", 2), ("Chat", 1)]
        );
        assert_eq!(groups[0].1[0].title, "3");
        n.dismiss_app("Mail");
        assert_eq!((n.groups().len(), n.unread), (1, 1));
        n.clear();
        assert!(n.is_empty() && n.unread == 0);
    }

    #[test]
    fn do_not_disturb_keeps_history_but_shows_nothing() {
        let mut n = Notifications {
            do_not_disturb: true,
            ..Default::default()
        };
        assert!(n.push("Mail", "hello", "", "9:00").is_none());
        assert_eq!(n.unread, 1);
    }

    #[test]
    fn empty_ones_are_ignored_and_history_is_capped() {
        let mut n = Notifications::default();
        assert!(n.push("a", " ", "", "").is_none());
        assert!(n.is_empty());
        for i in 0..500 {
            n.push("a", &i.to_string(), "", "");
        }
        assert_eq!(n.groups()[0].1.len(), MAX_KEPT);
        assert_eq!(n.unread, MAX_KEPT);
    }
}
