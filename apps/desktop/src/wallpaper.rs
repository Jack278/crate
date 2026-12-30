//! Which picture to show and how it fits, from the user's own settings.

use crate_common::layout::Rect;
use crate_win::draw::Colour;
use crate_win::registry::{read_string, Hive};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Cover the screen and cut off what sticks out.
    Fill,
    /// Show the whole picture, with bars if needed.
    Contain,
    Stretch,
    Centre,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wallpaper {
    pub path: Option<String>,
    pub fit: Fit,
    pub background: Colour,
}

impl Wallpaper {
    pub fn current() -> Self {
        let read = |key: &str, name: &str| read_string(Hive::CurrentUser, key, name);
        let desktop = r"Control Panel\Desktop";
        Self {
            path: read(desktop, "WallPaper").filter(|p| !p.is_empty()),
            // Tiling and spanning are rare. They fill each screen instead.
            fit: match read(desktop, "WallpaperStyle").as_deref() {
                Some("0") => Fit::Centre,
                Some("2") => Fit::Stretch,
                Some("6") => Fit::Contain,
                _ => Fit::Fill,
            },
            background: read(r"Control Panel\Colors", "Background")
                .and_then(|c| parse_colour(&c))
                .unwrap_or(Colour(0x1A1614, 1.0)),
        }
    }
}

/// Windows stores colours as three numbers, such as `0 78 152`.
fn parse_colour(text: &str) -> Option<Colour> {
    let mut parts = text.split_whitespace().map(str::parse::<u8>);
    let (r, g, b) = (parts.next()?, parts.next()?, parts.next()?);
    Some(Colour(
        u32::from(r.ok()?) << 16 | u32::from(g.ok()?) << 8 | u32::from(b.ok()?),
        1.0,
    ))
}

/// Where a picture goes on a screen. It may stick out over the edges.
pub fn place(fit: Fit, picture: (u32, u32), screen: (i32, i32)) -> Rect {
    let (w, h) = (f64::from(screen.0), f64::from(screen.1));
    let (pw, ph) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let scale = match fit {
        Fit::Fill => (w / pw).max(h / ph),
        Fit::Contain => (w / pw).min(h / ph),
        Fit::Centre => 1.0,
        Fit::Stretch => {
            return Rect {
                left: 0,
                top: 0,
                right: screen.0,
                bottom: screen.1,
            }
        }
    };
    let (pw, ph) = ((pw * scale).round() as i32, (ph * scale).round() as i32);
    let (left, top) = ((screen.0 - pw) / 2, (screen.1 - ph) / 2);
    Rect {
        left,
        top,
        right: left + pw,
        bottom: top + ph,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_placed_like_explorer_places_them() {
        let screen = (1920, 1080);
        let fill = place(Fit::Fill, (1000, 1000), screen);
        assert_eq!((fill.left, fill.width(), fill.height()), (0, 1920, 1920));
        assert!(fill.top < 0);
        let fit = place(Fit::Contain, (1000, 1000), screen);
        assert_eq!((fit.top, fit.width(), fit.left), (0, 1080, 420));
        assert_eq!(place(Fit::Centre, (100, 100), screen).width(), 100);
        assert_eq!(place(Fit::Stretch, (0, 0), screen).right, 1920);
    }

    #[test]
    fn colours() {
        assert_eq!(parse_colour("0 78 152"), Some(Colour(0x004E98, 1.0)));
        assert_eq!(parse_colour("0 78"), None);
        assert_eq!(parse_colour("0 78 999"), None);
    }
}
