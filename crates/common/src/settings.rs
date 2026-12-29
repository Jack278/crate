//! What the user can change in Crate Settings. Saved as `name=value` lines, so
//! that a missing, unknown or damaged line only loses that one choice.

macro_rules! choice {
    ($(#[$note:meta])* $name:ident { $first:ident = $first_text:literal, $($item:ident = $text:literal),+ $(,)? }) => {
        $(#[$note])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub enum $name {
            #[default]
            $first,
            $($item),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$name::$first, $($name::$item),+];

            /// The word used in the settings file.
            pub fn word(self) -> &'static str {
                match self {
                    $name::$first => $first_text,
                    $($name::$item => $text),+
                }
            }

            fn from_word(word: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|c| c.word() == word)
            }
        }
    };
}

choice!(
    /// The side of the screen that the taskbar sits on.
    Edge { Bottom = "bottom", Top = "top", Left = "left", Right = "right" }
);
choice!(
    /// A position along one direction: left to right, or top to bottom.
    Place { Centre = "centre", Start = "start", End = "end" }
);
choice!(Look { System = "system", Light = "light", Dark = "dark" });
choice!(Size { Normal = "normal", Small = "small", Large = "large" });
choice!(Accent {
    Orange = "orange",
    Red = "red",
    Pink = "pink",
    Purple = "purple",
    Blue = "blue",
    Teal = "teal",
    Green = "green",
    Grey = "grey",
});

impl Edge {
    /// Whether the bar runs from top to bottom.
    pub fn is_side(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub look: Look,
    pub accent: Accent,
    pub bar_edge: Edge,
    pub bar_size: Size,
    /// Where Start and the app buttons sit along the bar.
    pub bar_icons: Place,
    /// Where the Start window opens: across, then down.
    pub start: (Place, Place),
    /// Names under the icons in Start.
    pub start_names: bool,
    pub search_files: bool,
    pub search_folders: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            look: Look::System,
            accent: Accent::Orange,
            bar_edge: Edge::Bottom,
            bar_size: Size::Normal,
            bar_icons: Place::Start,
            start: (Place::Centre, Place::Centre),
            start_names: true,
            search_files: true,
            search_folders: true,
        }
    }
}

fn switch(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

impl Settings {
    pub fn from_lines(lines: &[String]) -> Self {
        fn set<T>(field: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *field = value;
            }
        }
        let on_or_off = |word: &str| match word {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        };
        let mut s = Self::default();
        for (name, value) in lines.iter().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            match name.trim() {
                "look" => set(&mut s.look, Look::from_word(value)),
                "accent" => set(&mut s.accent, Accent::from_word(value)),
                "bar-edge" => set(&mut s.bar_edge, Edge::from_word(value)),
                "bar-size" => set(&mut s.bar_size, Size::from_word(value)),
                "bar-icons" => set(&mut s.bar_icons, Place::from_word(value)),
                "start-across" => set(&mut s.start.0, Place::from_word(value)),
                "start-down" => set(&mut s.start.1, Place::from_word(value)),
                "start-names" => set(&mut s.start_names, on_or_off(value)),
                "search-files" => set(&mut s.search_files, on_or_off(value)),
                "search-folders" => set(&mut s.search_folders, on_or_off(value)),
                _ => {}
            }
        }
        s
    }

    pub fn to_lines(&self) -> Vec<String> {
        [
            ("look", self.look.word()),
            ("accent", self.accent.word()),
            ("bar-edge", self.bar_edge.word()),
            ("bar-size", self.bar_size.word()),
            ("bar-icons", self.bar_icons.word()),
            ("start-across", self.start.0.word()),
            ("start-down", self.start.1.word()),
            ("start-names", switch(self.start_names)),
            ("search-files", switch(self.search_files)),
            ("search-folders", switch(self.search_folders)),
        ]
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_survives_saving() {
        for &bar_edge in Edge::ALL {
            for &across in Place::ALL {
                for &accent in Accent::ALL {
                    let s = Settings {
                        look: Look::Dark,
                        accent,
                        bar_edge,
                        bar_size: Size::Large,
                        bar_icons: across,
                        start: (across, Place::End),
                        start_names: false,
                        search_files: false,
                        search_folders: false,
                    };
                    assert_eq!(Settings::from_lines(&s.to_lines()), s);
                }
            }
        }
    }

    #[test]
    fn damaged_lines_only_lose_themselves() {
        let lines = [
            "bar-edge=sideways",
            "nonsense",
            "future=1",
            "accent = blue",
            "=",
        ];
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        let expected = Settings {
            accent: Accent::Blue,
            ..Settings::default()
        };
        assert_eq!(Settings::from_lines(&lines), expected);
    }
}
