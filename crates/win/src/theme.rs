//! Colours for every Crate window. They follow the Windows light or dark
//! setting unless Crate Settings says otherwise.

use crate_common::settings::{Accent, Look, Settings};

use crate::draw::Colour;
use crate::registry::{read_u32, Hive};
use crate::session;

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub background: Colour,
    /// Flyouts and menus, one step away from the background.
    pub panel: Colour,
    /// Menus, which lie on top of everything else.
    pub menu: Colour,
    /// Things that cannot be undone.
    pub danger: Colour,
    /// Text fields and slider tracks.
    pub field: Colour,
    pub text: Colour,
    pub muted: Colour,
    pub hover: Colour,
    pub active: Colour,
    pub accent: Colour,
    /// Text on top of the accent colour.
    pub on_accent: Colour,
}

/// Bright enough to read on a dark window, or dark enough on a light one.
pub fn accent(choice: Accent, dark: bool) -> Colour {
    let (on_dark, on_light) = match choice {
        Accent::Orange => (0xF97316, 0xC2410C),
        Accent::Red => (0xF87171, 0xB91C1C),
        Accent::Pink => (0xF472B6, 0xBE185D),
        Accent::Purple => (0xA78BFA, 0x6D28D9),
        Accent::Blue => (0x60A5FA, 0x1D4ED8),
        Accent::Teal => (0x2DD4BF, 0x0F766E),
        Accent::Green => (0x4ADE80, 0x15803D),
        Accent::Grey => (0xA8A29E, 0x57534E),
    };
    Colour(if dark { on_dark } else { on_light }, 1.0)
}

/// What marks the events of a linked calendar, by its place in the list.
pub fn calendar_colour(at: usize, dark: bool) -> Colour {
    const ORDER: [Accent; 7] = [
        Accent::Blue,
        Accent::Green,
        Accent::Purple,
        Accent::Pink,
        Accent::Teal,
        Accent::Red,
        Accent::Orange,
    ];
    accent(ORDER[at % ORDER.len()], dark)
}

impl Theme {
    pub fn current() -> Self {
        Self::of(&session::settings())
    }

    pub fn of(settings: &Settings) -> Self {
        let dark = match settings.look {
            Look::Dark => true,
            Look::Light => false,
            Look::System => {
                read_u32(Hive::CurrentUser, PERSONALIZE, "SystemUsesLightTheme") != Some(1)
            }
        };
        let accent = accent(settings.accent, dark);
        if dark {
            Self {
                dark,
                background: Colour(0x1A1614, 1.0),
                panel: Colour(0x241F1C, 1.0),
                menu: Colour(0x2C2623, 1.0),
                danger: Colour(0xF87171, 1.0),
                field: Colour(0xFFFFFF, 0.10),
                text: Colour(0xF5F0EB, 1.0),
                muted: Colour(0xB5ABA3, 1.0),
                hover: Colour(0xFFFFFF, 0.07),
                active: Colour(0xFFFFFF, 0.13),
                accent,
                on_accent: Colour(0x1A1614, 1.0),
            }
        } else {
            Self {
                dark,
                background: Colour(0xF4F1EE, 1.0),
                panel: Colour(0xFBF9F7, 1.0),
                menu: Colour(0xFFFFFF, 1.0),
                danger: Colour(0xB91C1C, 1.0),
                field: Colour(0x000000, 0.08),
                text: Colour(0x1C1917, 1.0),
                muted: Colour(0x57534E, 1.0),
                hover: Colour(0x000000, 0.06),
                active: Colour(0x000000, 0.10),
                accent,
                on_accent: Colour(0xFFFFFF, 1.0),
            }
        }
    }
}
