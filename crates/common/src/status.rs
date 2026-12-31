//! The group on the taskbar with the clock, sound, network, Bluetooth,
//! batteries and tray icons: their order, which are hidden, and the dividers between them.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The arrow that opens hidden tray icons, and the icons that are shown.
    /// Hiding it only hides the arrow.
    Icons,
    /// The batteries of wireless devices.
    Battery,
    Bluetooth,
    Network,
    Volume,
    Clock,
    Divider,
}

impl Part {
    /// All but the divider, in the order that they start with.
    const ALL: [Part; 6] = [
        Part::Icons,
        Part::Battery,
        Part::Bluetooth,
        Part::Network,
        Part::Volume,
        Part::Clock,
    ];

    /// The word used in the settings file.
    fn word(self) -> &'static str {
        match self {
            Part::Icons => "icons",
            Part::Battery => "battery",
            Part::Bluetooth => "bluetooth",
            Part::Network => "network",
            Part::Volume => "volume",
            Part::Clock => "clock",
            Part::Divider => "divider",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        let mut all = Self::ALL.into_iter().chain([Part::Divider]);
        all.find(|p| p.word() == word)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub part: Part,
    pub shown: bool,
}

/// More would not fit on the settings page.
pub const MOST_DIVIDERS: usize = 3;
const MOST: usize = Part::ALL.len() + MOST_DIVIDERS;

/// Every part is in here exactly once. Has a fixed size, so that the settings
/// can be copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status([Option<Entry>; MOST]);

impl Default for Status {
    fn default() -> Self {
        Self::of(&[])
    }
}

impl Status {
    /// Leaves out repeats and adds the parts that are missing.
    fn of(entries: &[Entry]) -> Self {
        let mut list: Vec<Entry> = Vec::new();
        for entry in entries {
            let same = list.iter().filter(|e| e.part == entry.part).count();
            let most = match entry.part {
                Part::Divider => MOST_DIVIDERS,
                _ => 1,
            };
            if same < most {
                list.push(*entry);
            }
        }
        for part in Part::ALL {
            if list.iter().all(|e| e.part != part) {
                list.push(Entry { part, shown: true });
            }
        }
        let mut all = [None; MOST];
        for (slot, entry) in all.iter_mut().zip(list) {
            *slot = Some(entry);
        }
        Self(all)
    }

    pub fn list(&self) -> Vec<Entry> {
        self.0.iter().flatten().copied().collect()
    }

    pub fn shows(&self, part: Part) -> bool {
        self.0.iter().flatten().any(|e| e.part == part && e.shown)
    }

    /// Words with commas between them. Hidden parts have a minus in front.
    pub fn to_words(&self) -> String {
        let word = |e: &Entry| match e.shown {
            true => e.part.word().to_string(),
            false => format!("-{}", e.part.word()),
        };
        let words: Vec<String> = self.list().iter().map(word).collect();
        words.join(",")
    }

    /// Skips words that it does not know.
    pub fn from_words(text: &str) -> Self {
        let mut entries: Vec<Entry> = text
            .split(',')
            .filter_map(|word| {
                let word = word.trim();
                let name = word.strip_prefix('-');
                let part = Part::from_word(name.unwrap_or(word))?;
                // A hidden divider could not be told from none.
                let shown = name.is_none() || part == Part::Divider;
                Some(Entry { part, shown })
            })
            .collect();
        // Settings from before there was a battery. At the end it would be
        // after the clock.
        let find = |part| entries.iter().position(|e| e.part == part);
        if let (None, Some(at)) = (find(Part::Battery), find(Part::Bluetooth)) {
            let part = Part::Battery;
            entries.insert(at, Entry { part, shown: true });
        }
        Self::of(&entries)
    }

    /// Move the entry at `from` so that it ends up at `to`.
    pub fn moved(&self, from: usize, to: usize) -> Self {
        let mut list = self.list();
        if from < list.len() && to < list.len() {
            let entry = list.remove(from);
            list.insert(to, entry);
        }
        Self::of(&list)
    }

    /// Show the entry at `at` if it is hidden, or hide it.
    pub fn toggled(&self, at: usize) -> Self {
        let mut list = self.list();
        if let Some(e) = list.get_mut(at).filter(|e| e.part != Part::Divider) {
            e.shown = !e.shown;
        }
        Self::of(&list)
    }

    pub fn can_divide(&self) -> bool {
        let dividers = self.list().into_iter().filter(|e| e.part == Part::Divider);
        dividers.count() < MOST_DIVIDERS
    }

    /// Put a divider in front of the entry at `at`.
    pub fn divided(&self, at: usize) -> Self {
        let mut list = self.list();
        if self.can_divide() && at <= list.len() {
            let divider = Entry {
                part: Part::Divider,
                shown: true,
            };
            list.insert(at, divider);
        }
        Self::of(&list)
    }

    /// Take the divider at `at` away.
    pub fn joined(&self, at: usize) -> Self {
        let mut list = self.list();
        if list.get(at).is_some_and(|e| e.part == Part::Divider) {
            list.remove(at);
        }
        Self::of(&list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = "icons,battery,bluetooth,network,volume,clock";

    #[test]
    fn starts_in_the_usual_order() {
        assert_eq!(Status::default().to_words(), PLAIN);
        assert_eq!(Status::from_words(""), Status::default());
    }

    #[test]
    fn everything_survives_saving() {
        let words = "clock,divider,-volume,network,divider,icons,-battery,-bluetooth";
        let s = Status::from_words(words);
        assert_eq!(s.to_words(), words);
    }

    #[test]
    fn damaged_words_never_lose_a_part() {
        let s = Status::from_words("volume, nonsense,volume,-clock,,-divider");
        assert_eq!(
            s.to_words(),
            "volume,-clock,divider,icons,battery,bluetooth,network"
        );
        let many = Status::from_words(&"divider,".repeat(50));
        assert_eq!(many.list().len(), MOST);
        assert!(!many.can_divide());
    }

    #[test]
    fn older_settings_get_the_battery_next_to_bluetooth() {
        let s = Status::from_words("icons,divider,bluetooth,network,volume,clock");
        let words = "icons,divider,battery,bluetooth,network,volume,clock";
        assert_eq!(s.to_words(), words);
    }

    #[test]
    fn parts_move_hide_and_come_back() {
        let s = Status::default().moved(5, 0);
        let words = "clock,icons,battery,bluetooth,network,volume";
        assert_eq!(s.to_words(), words);
        assert_eq!(s.moved(0, 5), Status::default());
        assert_eq!(s.moved(9, 0), s);
        let hidden = Status::default().toggled(4);
        let words = "icons,battery,bluetooth,network,-volume,clock";
        assert_eq!(hidden.to_words(), words);
        assert_eq!(hidden.toggled(4), Status::default());
        assert!(hidden.shows(Part::Clock) && !hidden.shows(Part::Volume));
    }

    #[test]
    fn dividers_come_and_go_and_nothing_else_does() {
        let s = Status::default().divided(1).divided(7);
        let words = "icons,divider,battery,bluetooth,network,volume,clock,divider";
        assert_eq!(s.to_words(), words);
        assert_eq!(s.toggled(1), s);
        assert_eq!(s.joined(7).joined(1), Status::default());
        assert_eq!(s.joined(0), s);
        let full = s.divided(0);
        assert_eq!(full.divided(0), full);
    }
}
