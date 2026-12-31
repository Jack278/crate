//! What the user can change in Crate Settings. Saved as `name=value` lines, so
//! that a missing, unknown or damaged line only loses that one choice.

use crate::files::views::View;
use crate::status::Status;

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

/// One of the monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    /// For the taskbar, the main monitor of Windows. For everything else, the
    /// one with the main taskbar.
    #[default]
    Main,
    /// The one that the mouse is on.
    Mouse,
    /// The one with this number in Windows, or the main one if it is away.
    Number(u16),
}

impl Screen {
    fn word(self) -> String {
        match self {
            Screen::Main => "main".into(),
            Screen::Mouse => "mouse".into(),
            Screen::Number(n) => n.to_string(),
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        match word {
            "main" => Some(Screen::Main),
            "mouse" => Some(Screen::Mouse),
            number => number.parse().ok().map(Screen::Number),
        }
    }
}

/// The size of desktop icons, in units of 96 DPI.
pub const ICON_SIZES: std::ops::RangeInclusive<u16> = 24..=256;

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
    /// Where the group with the clock and the tray sits along the bar. It is
    /// next to the apps if both have the same place.
    pub bar_status_place: Place,
    /// What is in that group.
    pub bar_status: Status,
    /// Show the batteries of wireless devices as a number too.
    pub battery_percent: bool,
    /// The monitor whose taskbar has the tray, sound and network.
    pub bar_main: Screen,
    /// The clock and calendar below the notifications.
    pub calendar: bool,
    /// Where the Start window opens: across, then down.
    pub start: (Place, Place),
    /// The monitor that the Windows key opens Start on.
    pub start_screen: Screen,
    /// Names under the icons in Start.
    pub start_names: bool,
    pub search_files: bool,
    pub search_folders: bool,
    /// Find windows that are open.
    pub search_windows: bool,
    /// Work out sums and units that are typed into the search.
    pub search_sums: bool,
    pub desktop_icon: u16,
    /// Show anything on the desktop besides the wallpaper.
    pub desktop_icons: bool,
    pub desktop_names: bool,
    pub desktop_bin: bool,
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
            bar_status_place: Place::End,
            bar_status: Status::default(),
            battery_percent: true,
            bar_main: Screen::Main,
            calendar: true,
            start: (Place::Centre, Place::Centre),
            start_screen: Screen::Mouse,
            start_names: true,
            search_files: true,
            search_folders: true,
            search_windows: true,
            search_sums: true,
            desktop_icon: 48,
            desktop_icons: true,
            desktop_names: true,
            desktop_bin: true,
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

/// The sizes that Ctrl and the mouse wheel go through.
const ICON_STEPS: [u16; 10] = [24, 32, 48, 64, 80, 96, 128, 160, 192, 256];

/// The next larger or smaller size for desktop icons.
pub fn next_icon_size(now: u16, larger: bool) -> u16 {
    let mut steps = ICON_STEPS.iter().copied();
    let next = if larger {
        steps.find(|s| *s > now)
    } else {
        steps.rfind(|s| *s < now)
    };
    next.unwrap_or(now)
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
                "bar-status-place" => set(&mut s.bar_status_place, Place::from_word(value)),
                "bar-status" => s.bar_status = Status::from_words(value),
                "battery-percent" => set(&mut s.battery_percent, on_or_off(value)),
                "bar-main" => set(&mut s.bar_main, Screen::from_word(value)),
                "calendar" => set(&mut s.calendar, on_or_off(value)),
                "start-screen" => set(&mut s.start_screen, Screen::from_word(value)),
                "start-across" => set(&mut s.start.0, Place::from_word(value)),
                "start-down" => set(&mut s.start.1, Place::from_word(value)),
                "start-names" => set(&mut s.start_names, on_or_off(value)),
                "search-files" => set(&mut s.search_files, on_or_off(value)),
                "search-folders" => set(&mut s.search_folders, on_or_off(value)),
                "search-windows" => set(&mut s.search_windows, on_or_off(value)),
                "desktop-icons" => set(&mut s.desktop_icons, on_or_off(value)),
                "desktop-names" => set(&mut s.desktop_names, on_or_off(value)),
                "desktop-bin" => set(&mut s.desktop_bin, on_or_off(value)),
                "search-sums" => set(&mut s.search_sums, on_or_off(value)),
                "desktop-icon-size" => {
                    let size = value.parse().ok();
                    set(&mut s.desktop_icon, size.filter(|n| ICON_SIZES.contains(n)));
                }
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
        let (bar_main, start_screen) = (self.bar_main.word(), self.start_screen.word());
        let desktop_icon = self.desktop_icon.to_string();
        let bar_status = self.bar_status.to_words();
        [
            ("look", self.look.word()),
            ("accent", self.accent.word()),
            ("bar-edge", self.bar_edge.word()),
            ("bar-size", self.bar_size.word()),
            ("bar-icons", self.bar_icons.word()),
            ("bar-status-place", self.bar_status_place.word()),
            ("bar-status", &bar_status),
            ("battery-percent", switch(self.battery_percent)),
            ("bar-main", &bar_main),
            ("calendar", switch(self.calendar)),
            ("start-across", self.start.0.word()),
            ("start-down", self.start.1.word()),
            ("start-screen", &start_screen),
            ("start-names", switch(self.start_names)),
            ("search-files", switch(self.search_files)),
            ("search-folders", switch(self.search_folders)),
            ("search-windows", switch(self.search_windows)),
            ("search-sums", switch(self.search_sums)),
            ("desktop-icon-size", &desktop_icon),
            ("desktop-icons", switch(self.desktop_icons)),
            ("desktop-names", switch(self.desktop_names)),
            ("desktop-bin", switch(self.desktop_bin)),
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
                        bar_status_place: across,
                        bar_status: Status::default().moved(4, 0).toggled(2).divided(1),
                        battery_percent: false,
                        start: (across, Place::End),
                        start_names: false,
                        search_files: false,
                        search_folders: false,
                        search_windows: false,
                        search_sums: false,
                        bar_main: Screen::Number(2),
                        calendar: false,
                        start_screen: Screen::Main,
                        desktop_icon: 59,
                        desktop_icons: false,
                        desktop_names: false,
                        desktop_bin: false,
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
    fn icon_sizes_step_from_anywhere_and_stop_at_the_ends() {
        assert_eq!(next_icon_size(48, true), 64);
        // A size copied from Explorer lies between two steps.
        assert_eq!(
            (next_icon_size(59, true), next_icon_size(59, false)),
            (64, 48)
        );
        assert_eq!(next_icon_size(256, true), 256);
        assert_eq!(next_icon_size(24, false), 24);
        assert!(ICON_STEPS.iter().all(|s| ICON_SIZES.contains(s)));
    }

    #[test]
    fn damaged_lines_only_lose_themselves() {
        let lines = [
            "bar-edge=sideways",
            "nonsense",
            "future=1",
            "accent = blue",
            "bar-main=left",
            "desktop-icon-size=9000",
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
