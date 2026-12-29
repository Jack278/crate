//! What the user can change in Crate Settings. Saved as `name=value` lines, so
//! that a missing, unknown or damaged line only loses that one choice.

use crate::files::views::View;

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

choice!(
    /// What a new file manager window shows.
    Opening { Home = "home", Downloads = "downloads", Documents = "documents", LastTabs = "last-tabs" }
);

macro_rules! switches {
    ($($(#[$note:meta])* $name:ident = $word:literal, $first:literal;)+) => {
        /// How the file manager shows files and what it does with them.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Files {
            /// The view for folders without a choice of their own.
            pub view: View,
            pub opening: Opening,
            $($(#[$note])* pub $name: bool,)+
        }

        impl Default for Files {
            fn default() -> Self {
                Self { view: View::Details, opening: Opening::Home, $($name: $first,)+ }
            }
        }

        impl Files {
            fn set(&mut self, name: &str, on: bool) {
                match name {
                    $($word => self.$name = on,)+
                    _ => {}
                }
            }

            fn switches(&self) -> Vec<(&'static str, bool)> {
                vec![$(($word, self.$name)),+]
            }
        }
    };
}

switches! {
    /// Show the ending of file names, such as `.txt`.
    extensions = "file-extensions", true;
    /// Renaming can change the ending too.
    edit_extensions = "file-edit-extensions", true;
    hidden = "file-hidden", false;
    system = "file-system", false;
    checkboxes = "file-checkboxes", false;
    compact = "file-compact", false;
    /// Add up what is inside every folder on this computer's own drives.
    folder_sizes = "file-folder-sizes", true;
    folders_first = "file-folders-first", true;
    single_click = "file-single-click", false;
    confirm_delete = "file-confirm-delete", false;
    /// Folders opened by other programs become a tab, not a window.
    in_tabs = "file-in-tabs", true;
    /// Remember the view and order of each folder.
    remember_views = "file-remember-views", true;
    /// Keep files that were opened recently on the home page.
    recent = "file-recent", true;
    /// Open the folders that other programs show in Explorer.
    take_folders = "file-take-folders", true;
}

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
    pub files: Files,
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
            files: Files::default(),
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
                "file-view" => set(&mut s.files.view, View::from_word(value)),
                "file-opening" => set(&mut s.files.opening, Opening::from_word(value)),
                name => {
                    if let Some(on) = on_or_off(value) {
                        s.files.set(name, on);
                    }
                }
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
            ("file-view", self.files.view.word()),
            ("file-opening", self.files.opening.word()),
        ]
        .into_iter()
        .chain(
            self.files
                .switches()
                .into_iter()
                .map(|(n, on)| (n, switch(on))),
        )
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
                        files: Files {
                            view: View::Tiles,
                            opening: Opening::LastTabs,
                            extensions: false,
                            hidden: true,
                            compact: true,
                            ..Files::default()
                        },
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
