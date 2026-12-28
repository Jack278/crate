//! Colours for every Crate window, following the Windows light or dark setting.

use crate::draw::Colour;
use crate::registry::{read_u32, Hive};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub background: Colour,
    /// Flyouts and menus, one step away from the background.
    pub panel: Colour,
    /// Text fields and slider tracks.
    pub field: Colour,
    pub text: Colour,
    pub muted: Colour,
    pub hover: Colour,
    pub active: Colour,
    pub accent: Colour,
}

impl Theme {
    pub fn current() -> Self {
        match read_u32(Hive::CurrentUser, PERSONALIZE, "SystemUsesLightTheme") {
            Some(1) => Self {
                background: Colour(0xF4F1EE, 1.0),
                panel: Colour(0xFBF9F7, 1.0),
                field: Colour(0x000000, 0.08),
                text: Colour(0x1C1917, 1.0),
                muted: Colour(0x57534E, 1.0),
                hover: Colour(0x000000, 0.06),
                active: Colour(0x000000, 0.10),
                accent: Colour(0xC2410C, 1.0),
            },
            _ => Self {
                background: Colour(0x1A1614, 1.0),
                panel: Colour(0x241F1C, 1.0),
                field: Colour(0xFFFFFF, 0.10),
                text: Colour(0xF5F0EB, 1.0),
                muted: Colour(0xB5ABA3, 1.0),
                hover: Colour(0xFFFFFF, 0.07),
                active: Colour(0xFFFFFF, 0.13),
                accent: Colour(0xF97316, 1.0),
            },
        }
    }
}
