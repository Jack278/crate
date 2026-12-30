//! Taskbar geometry. All input is in 96-DPI units and all output in pixels.

use crate::settings::{Edge, Place, Settings, Size};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn inset(&self, by: i32) -> Rect {
        Rect {
            left: self.left + by,
            top: self.top + by,
            right: self.right - by,
            bottom: self.bottom - by,
        }
    }
}

/// Every button on the bar is this long, unless there are too many to fit.
const SLOT: i32 = 48;
const SLOT_MIN: i32 = 28;
const TRAY_SLOT: i32 = 32;
const CLOCK_WIDTH: i32 = 88;
/// The strip at the very end of the bar that shows the desktop.
const DESKTOP_SLOT: i32 = 12;
/// On a bar at the side the clock is as wide as the bar.
const CLOCK_HEIGHT: i32 = 52;

pub fn scale(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

/// The strip along one edge of a monitor that the bar occupies.
pub fn bar_rect(area: Rect, dpi: u32, s: &Settings) -> Rect {
    let thickness = match s.bar_size {
        Size::Small => 40,
        Size::Normal => 48,
        Size::Large => 56,
    };
    // A bar at the side needs room for the date.
    let side = if s.bar_edge.is_side() { 24 } else { 0 };
    let by = scale(thickness + side, dpi);
    match s.bar_edge {
        Edge::Bottom => Rect {
            top: area.bottom - by,
            ..area
        },
        Edge::Top => Rect {
            bottom: area.top + by,
            ..area
        },
        Edge::Left => Rect {
            right: area.left + by,
            ..area
        },
        Edge::Right => Rect {
            left: area.right - by,
            ..area
        },
    }
}

/// What is left of `area` next to the bar.
pub fn beside_bar(area: Rect, bar: Rect, edge: Edge) -> Rect {
    match edge {
        Edge::Bottom => Rect {
            bottom: bar.top,
            ..area
        },
        Edge::Top => Rect {
            top: bar.bottom,
            ..area
        },
        Edge::Left => Rect {
            left: bar.right,
            ..area
        },
        Edge::Right => Rect {
            right: bar.left,
            ..area
        },
    }
}

/// A panel next to the button that opened it, kept inside `area`.
pub fn popup_rect(anchor: Rect, size: (i32, i32), area: Rect, edge: Edge, gap: i32) -> Rect {
    let (width, height) = size;
    let across = ((anchor.left + anchor.right - width) / 2)
        .min(area.right - width - gap)
        .max(area.left + gap);
    let down = ((anchor.top + anchor.bottom - height) / 2)
        .min(area.bottom - height - gap)
        .max(area.top + gap);
    let (left, top) = match edge {
        Edge::Bottom => (across, anchor.top - gap - height),
        Edge::Top => (across, anchor.bottom + gap),
        Edge::Left => (anchor.right + gap, down),
        Edge::Right => (anchor.left - gap - width, down),
    };
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// A window at one of nine places in `area`.
pub fn placed(area: Rect, (width, height): (i32, i32), at: (Place, Place), gap: i32) -> Rect {
    let along = |place, from: i32, to: i32, size: i32| {
        let wanted = match place {
            Place::Start => from + gap,
            Place::Centre => from + (to - from - size) / 2,
            Place::End => to - size - gap,
        };
        // The top left corner matters most if it does not fit.
        wanted.min(to - size).max(from)
    };
    let left = along(at.0, area.left, area.right, width);
    let top = along(at.1, area.top, area.bottom, height);
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Start,
    App(usize),
    Overflow,
    Tray(usize),
    Bluetooth,
    Wifi,
    Volume,
    Clock,
    Desktop,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarLayout {
    pub start: Rect,
    pub apps: Vec<Rect>,
    /// The arrow that opens hidden tray icons.
    pub overflow: Rect,
    pub tray: Vec<Rect>,
    /// Empty on computers without Bluetooth.
    pub bluetooth: Rect,
    pub wifi: Rect,
    pub volume: Rect,
    pub clock: Rect,
    /// Shows the desktop. It touches the end of the screen, so that the mouse
    /// cannot miss it.
    pub desktop: Rect,
    /// The bar runs from top to bottom.
    pub vertical: bool,
}

impl BarLayout {
    /// Lay out a bar of `width` by `height` pixels. App buttons shrink to fit;
    /// those that still do not fit are left out. `tray` is `None` on monitors
    /// that only show apps and the clock.
    pub fn new(
        (width, height): (i32, i32),
        dpi: u32,
        settings: &Settings,
        apps: usize,
        tray: Option<usize>,
        has_bluetooth: bool,
    ) -> Self {
        let vertical = settings.bar_edge.is_side();
        let length = if vertical { height } else { width };
        let slot = |from: i32, by: i32| {
            if vertical {
                Rect {
                    left: 0,
                    top: from,
                    right: width,
                    bottom: from + by,
                }
            } else {
                Rect {
                    left: from,
                    top: 0,
                    right: from + by,
                    bottom: height,
                }
            }
        };
        let mut end = length;
        let mut take = |by: i32| {
            end -= scale(by, dpi);
            slot(end, scale(by, dpi))
        };
        let desktop = take(DESKTOP_SLOT);
        let clock = take(if vertical { CLOCK_HEIGHT } else { CLOCK_WIDTH });
        let (mut wifi, mut volume, mut overflow) = Default::default();
        let mut bluetooth = Rect::default();
        let mut icons = Vec::new();
        if let Some(count) = tray {
            volume = take(TRAY_SLOT);
            wifi = take(TRAY_SLOT);
            if has_bluetooth {
                bluetooth = take(TRAY_SLOT);
            }
            icons = (0..count).map(|_| take(TRAY_SLOT)).collect();
            icons.reverse();
            overflow = take(TRAY_SLOT);
        }

        let button = scale(SLOT, dpi);
        let room = (end - button).max(0);
        let shown = apps.min((room / scale(SLOT_MIN, dpi)) as usize);
        let each = match shown {
            0 => 0,
            n => (room / n as i32).min(button),
        };
        // Start and the apps move as one block.
        let block = button + each * shown as i32;
        let from = match settings.bar_icons {
            Place::Start => 0,
            // The middle of the screen, unless the tray is in the way.
            Place::Centre => ((length - block) / 2).min(end - block),
            Place::End => end - block,
        }
        .max(0);
        Self {
            apps: (0..shown)
                .map(|i| slot(from + button + each * i as i32, each))
                .collect(),
            start: slot(from, button),
            overflow,
            tray: icons,
            bluetooth,
            wifi,
            volume,
            clock,
            desktop,
            vertical,
        }
    }

    /// How far along the bar a point is.
    pub fn along(&self, x: i32, y: i32) -> i32 {
        if self.vertical {
            y
        } else {
            x
        }
    }

    /// Where a button starts and ends along the bar.
    pub fn span(&self, slot: &Rect) -> (i32, i32) {
        if self.vertical {
            (slot.top, slot.bottom)
        } else {
            (slot.left, slot.right)
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        for (rect, hit) in [
            (&self.start, Hit::Start),
            (&self.overflow, Hit::Overflow),
            (&self.bluetooth, Hit::Bluetooth),
            (&self.wifi, Hit::Wifi),
            (&self.volume, Hit::Volume),
            (&self.clock, Hit::Clock),
            (&self.desktop, Hit::Desktop),
        ] {
            if rect.contains(x, y) {
                return Some(hit);
            }
        }
        let find = |list: &[Rect]| list.iter().position(|r| r.contains(x, y));
        find(&self.apps)
            .map(Hit::App)
            .or_else(|| find(&self.tray).map(Hit::Tray))
    }

    /// Where an app button dragged to this point belongs: the button under it.
    pub fn app_position(&self, x: i32, y: i32) -> usize {
        let at = self.along(x, y);
        let before = self.apps.iter().filter(|r| self.span(r).1 <= at).count();
        before.min(self.apps.len().saturating_sub(1))
    }

    /// Which tray icon something dropped here goes in front of. The number of
    /// icons means "after the last one".
    pub fn tray_position(&self, x: i32, y: i32) -> usize {
        let at = self.along(x, y);
        let middle = |r: &Rect| {
            let (from, to) = self.span(r);
            (from + to) / 2
        };
        self.tray.iter().filter(|r| middle(r) <= at).count()
    }

    /// A line `thick` pixels wide in the gap in front of a tray icon.
    pub fn tray_gap(&self, before: usize, thick: i32) -> Rect {
        let after = match self.bluetooth == Rect::default() {
            true => &self.wifi,
            false => &self.bluetooth,
        };
        let at = self.span(self.tray.get(before).unwrap_or(after)).0;
        let from = at - thick / 2;
        if self.vertical {
            Rect {
                top: from,
                bottom: from + thick,
                ..self.wifi
            }
        } else {
            Rect {
                left: from,
                right: from + thick,
                ..self.wifi
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (i32, i32) = (1920, 48);

    fn screen() -> Rect {
        Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        }
    }

    fn with(bar_edge: Edge, bar_icons: Place) -> Settings {
        Settings {
            bar_edge,
            bar_icons,
            ..Settings::default()
        }
    }

    fn plain(apps: usize, tray: Option<usize>) -> BarLayout {
        BarLayout::new(WIDE, 96, &Settings::default(), apps, tray, true)
    }

    #[test]
    fn the_bar_and_the_rest_fill_the_screen_on_every_edge() {
        for &edge in Edge::ALL {
            for dpi in [96, 144] {
                let bar = bar_rect(screen(), dpi, &with(edge, Place::Start));
                let rest = beside_bar(screen(), bar, edge);
                let size = |r: Rect| r.width() * r.height();
                assert_eq!(size(bar) + size(rest), size(screen()), "{edge:?}");
            }
        }
        let s = Settings::default();
        assert_eq!(bar_rect(screen(), 96, &s).top, 1080 - 48);
        assert_eq!(bar_rect(screen(), 144, &s).top, 1080 - 72);
    }

    #[test]
    fn popups_stay_on_the_screen_and_off_the_bar() {
        for &edge in Edge::ALL {
            let bar = bar_rect(screen(), 96, &with(edge, Place::Start));
            let rest = beside_bar(screen(), bar, edge);
            // Buttons at both ends of the bar.
            for (x, y) in [(bar.left, bar.top), (bar.right - 32, bar.bottom - 32)] {
                let anchor = if edge.is_side() {
                    Rect {
                        top: y,
                        bottom: y + 32,
                        ..bar
                    }
                } else {
                    Rect {
                        left: x,
                        right: x + 32,
                        ..bar
                    }
                };
                let p = popup_rect(anchor, (340, 200), screen(), edge, 8);
                assert!(p.left >= rest.left && p.right <= rest.right, "{edge:?}");
                assert!(p.top >= rest.top && p.bottom <= rest.bottom, "{edge:?}");
            }
        }
    }

    #[test]
    fn start_opens_at_nine_different_places() {
        let mut seen = Vec::new();
        for &across in Place::ALL {
            for &down in Place::ALL {
                let r = placed(screen(), (680, 500), (across, down), 12);
                assert!(r.left >= -1920 && r.right <= 0 && r.top >= 0 && r.bottom <= 1080);
                assert!(!seen.contains(&r));
                seen.push(r);
            }
        }
        // Too big for the screen: the corner stays reachable.
        let r = placed(screen(), (4000, 4000), (Place::End, Place::End), 12);
        assert_eq!((r.left, r.top), (-1920, 0));
    }

    #[test]
    fn nothing_overlaps_for_any_app_count() {
        for &edge in Edge::ALL {
            for &icons in Place::ALL {
                for dpi in [96, 120, 192] {
                    for count in 0..80 {
                        let s = with(edge, icons);
                        let bar = bar_rect(screen(), dpi, &s);
                        let size = (bar.width(), bar.height());
                        let l = BarLayout::new(size, dpi, &s, count, Some(3), true);
                        let mut all = vec![l.start];
                        all.extend(&l.apps);
                        all.push(l.overflow);
                        all.extend(&l.tray);
                        all.extend([l.bluetooth, l.wifi, l.volume, l.clock, l.desktop]);
                        for pair in all.windows(2) {
                            let (a, b) = (l.span(&pair[0]), l.span(&pair[1]));
                            assert!(a.1 <= b.0, "{edge:?} {icons:?} {dpi} {count}");
                        }
                        assert!(l.span(&l.start).0 >= 0);
                        let length = if l.vertical { size.1 } else { size.0 };
                        assert_eq!(l.span(&l.desktop).1, length);
                    }
                }
            }
        }
    }

    #[test]
    fn icons_can_sit_in_the_middle_or_at_the_end() {
        let at = |icons| {
            let s = with(Edge::Bottom, icons);
            BarLayout::new(WIDE, 96, &s, 3, Some(0), false)
        };
        assert_eq!(at(Place::Start).start.left, 0);
        let l = at(Place::Centre);
        assert_eq!(l.start.left, 1920 - l.apps[2].right);
        let l = at(Place::End);
        assert_eq!(l.apps[2].right, l.overflow.left);
    }

    #[test]
    fn buttons_shrink_then_drop_off() {
        assert_eq!(plain(3, None).apps[0].width(), 48);
        let many = plain(500, None);
        assert!(many.apps.len() < 500 && many.apps[0].width() >= 28);
    }

    #[test]
    fn hit_testing_matches_the_layout() {
        let l = plain(2, Some(1));
        assert_eq!(l.hit(5, 5), Some(Hit::Start));
        assert_eq!(l.hit(l.apps[1].left, 10), Some(Hit::App(1)));
        assert_eq!(l.hit(l.tray[0].left, 10), Some(Hit::Tray(0)));
        assert_eq!(l.hit(l.overflow.left, 10), Some(Hit::Overflow));
        assert_eq!(l.hit(l.bluetooth.left, 10), Some(Hit::Bluetooth));
        assert_eq!(l.hit(l.clock.right - 1, 10), Some(Hit::Clock));
        assert_eq!(l.hit(1919, 47), Some(Hit::Desktop));
        assert_eq!(l.hit(l.apps[1].right + 5, 10), None);
        assert_eq!(l.hit(5, 48), None);
    }

    #[test]
    fn other_monitors_have_no_tray() {
        let l = plain(1, None);
        assert_eq!(l.hit(l.clock.left - 5, 10), None);
        assert_eq!(l.hit(0, 0), Some(Hit::Start));
    }

    #[test]
    fn dragging_finds_the_button_under_the_mouse() {
        let l = plain(3, None);
        assert_eq!(l.app_position(0, 5), 0);
        assert_eq!(l.app_position(l.apps[1].right - 2, 5), 1);
        assert_eq!(l.app_position(l.apps[1].right, 5), 2);
        assert_eq!(l.app_position(9_999, 5), 2);
        assert_eq!(BarLayout::default().app_position(5, 5), 0);
        let side = BarLayout::new(
            (72, 1080),
            96,
            &with(Edge::Left, Place::Start),
            3,
            None,
            true,
        );
        assert_eq!(side.app_position(5, side.apps[1].top), 1);
    }

    #[test]
    fn tray_gaps_are_in_front_of_and_after_icons() {
        let l = plain(0, Some(2));
        assert_eq!(l.tray_position(l.tray[0].left, 5), 0);
        assert_eq!(l.tray_position(l.tray[0].right - 1, 5), 1);
        assert_eq!(l.tray_position(9_999, 5), 2);
        assert_eq!(l.tray_gap(1, 2).left, l.tray[1].left - 1);
        assert_eq!(l.tray_gap(2, 2).left, l.tray[1].right - 1);
    }

    #[test]
    fn a_tiny_monitor_does_not_panic() {
        let l = BarLayout::new((50, 48), 96, &Settings::default(), 5, Some(5), true);
        assert!(l.apps.is_empty());
    }
}
