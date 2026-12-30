//! Puts windows back where they were when a set of monitors comes back, for
//! example after docking a laptop.

use std::collections::HashMap;

/// Remembers positions separately for every arrangement of monitors.
#[derive(Debug)]
pub struct Placements<W, P> {
    current: String,
    saved: HashMap<String, Vec<(W, P)>>,
}

impl<W: PartialEq + Copy, P: Clone> Placements<W, P> {
    pub fn new(arrangement: String) -> Self {
        Self {
            current: arrangement,
            saved: HashMap::new(),
        }
    }

    /// Note where a window is. Ignored if the monitors have already changed,
    /// because Windows moves everything before it tells anyone.
    pub fn record(&mut self, arrangement: &str, window: W, place: P) {
        if arrangement != self.current {
            return;
        }
        let list = self.saved.entry(self.current.clone()).or_default();
        match list.iter_mut().find(|(w, _)| *w == window) {
            Some(entry) => entry.1 = place,
            None => list.push((window, place)),
        }
    }

    pub fn forget(&mut self, alive: impl Fn(W) -> bool) {
        for list in self.saved.values_mut() {
            list.retain(|(w, _)| alive(*w));
        }
    }

    /// Switch arrangement. Returns the positions to restore, if any are known.
    pub fn switch(&mut self, arrangement: String) -> Vec<(W, P)> {
        if arrangement == self.current {
            return Vec::new();
        }
        self.current = arrangement;
        self.saved.get(&self.current).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docking_and_undocking() {
        let mut p = Placements::new("laptop+monitor".to_string());
        p.record("laptop+monitor", 1, "right");
        p.record("laptop+monitor", 1, "far right");
        p.record("laptop+monitor", 2, "left");
        // Undocking: Windows has squashed everything, which must not be saved.
        p.record("laptop", 1, "squashed");
        assert!(p.switch("laptop".into()).is_empty());
        p.record("laptop", 1, "centre");
        p.forget(|w| w == 1);
        assert_eq!(p.switch("laptop+monitor".into()), [(1, "far right")]);
        assert_eq!(p.switch("laptop".into()), [(1, "centre")]);
        assert!(p.switch("laptop".into()).is_empty());
    }
}
