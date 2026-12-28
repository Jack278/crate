//! Taskbar geometry. All input is in 96-DPI units and all output in pixels.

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

pub const BAR_HEIGHT: i32 = 48;
/// Every button on the bar is this wide, unless there are too many to fit.
const SLOT: i32 = 48;
const SLOT_MIN: i32 = 28;
const TRAY_SLOT: i32 = 32;
const CLOCK_WIDTH: i32 = 88;

pub fn scale(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

/// The strip along the bottom of a monitor that the bar occupies.
pub fn bar_rect(area: Rect, dpi: u32) -> Rect {
    Rect {
        top: area.bottom - scale(BAR_HEIGHT, dpi),
        ..area
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Start,
    App(usize),
    Overflow,
    Tray(usize),
    Wifi,
    Volume,
    Clock,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarLayout {
    pub start: Rect,
    pub apps: Vec<Rect>,
    /// The arrow that opens hidden tray icons.
    pub overflow: Rect,
    pub tray: Vec<Rect>,
    pub wifi: Rect,
    pub volume: Rect,
    pub clock: Rect,
}

impl BarLayout {
    /// Lay out a bar of `width` by `height` pixels. App buttons shrink to fit;
    /// those that still do not fit are left out. `tray` is `None` on monitors
    /// that only show apps and the clock.
    pub fn new(width: i32, height: i32, dpi: u32, apps: usize, tray: Option<usize>) -> Self {
        let slot = |left: i32, w: i32| Rect {
            left,
            top: 0,
            right: left + w,
            bottom: height,
        };
        let mut right = width;
        let mut take = |w: i32| {
            right -= scale(w, dpi);
            slot(right, scale(w, dpi))
        };
        let clock = take(CLOCK_WIDTH);
        let (mut wifi, mut volume, mut overflow) = Default::default();
        let mut icons = Vec::new();
        if let Some(count) = tray {
            volume = take(TRAY_SLOT);
            wifi = take(TRAY_SLOT);
            icons = (0..count).map(|_| take(TRAY_SLOT)).collect();
            icons.reverse();
            overflow = take(TRAY_SLOT);
        }

        let start = slot(0, scale(SLOT, dpi));
        let room = (right - start.right).max(0);
        let shown = apps.min((room / scale(SLOT_MIN, dpi)) as usize);
        let each = match shown {
            0 => 0,
            n => (room / n as i32).min(scale(SLOT, dpi)),
        };
        Self {
            apps: (0..shown)
                .map(|i| slot(start.right + each * i as i32, each))
                .collect(),
            start,
            overflow,
            tray: icons,
            wifi,
            volume,
            clock,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        for (rect, hit) in [
            (&self.start, Hit::Start),
            (&self.overflow, Hit::Overflow),
            (&self.wifi, Hit::Wifi),
            (&self.volume, Hit::Volume),
            (&self.clock, Hit::Clock),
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

    /// Where an app button dragged to `x` belongs.
    pub fn app_position(&self, x: i32) -> usize {
        let after = self
            .apps
            .iter()
            .filter(|r| (r.left + r.right) / 2 < x)
            .count();
        after.min(self.apps.len().saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_sits_on_the_bottom_edge_at_any_scale() {
        let area = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(bar_rect(area, 96).top, 1080 - 48);
        assert_eq!(bar_rect(area, 144).top, 1080 - 72);
        assert_eq!(bar_rect(area, 144).left, -1920);
    }

    #[test]
    fn nothing_overlaps_for_any_app_count() {
        for dpi in [96, 120, 144, 192] {
            for count in 0..80 {
                let l = BarLayout::new(1920, scale(BAR_HEIGHT, dpi), dpi, count, Some(3));
                let mut all = vec![l.start];
                all.extend(&l.apps);
                all.push(l.overflow);
                all.extend(&l.tray);
                all.extend([l.wifi, l.volume, l.clock]);
                for pair in all.windows(2) {
                    assert!(pair[0].right <= pair[1].left, "dpi {dpi} count {count}");
                }
                assert_eq!(l.clock.right, 1920);
            }
        }
    }

    #[test]
    fn buttons_shrink_then_drop_off() {
        assert_eq!(BarLayout::new(1920, 48, 96, 3, None).apps[0].width(), 48);
        let many = BarLayout::new(1920, 48, 96, 500, None);
        assert!(many.apps.len() < 500 && many.apps[0].width() >= 28);
    }

    #[test]
    fn hit_testing_matches_the_layout() {
        let l = BarLayout::new(1920, 48, 96, 2, Some(1));
        assert_eq!(l.hit(5, 5), Some(Hit::Start));
        assert_eq!(l.hit(l.apps[1].left, 10), Some(Hit::App(1)));
        assert_eq!(l.hit(l.tray[0].left, 10), Some(Hit::Tray(0)));
        assert_eq!(l.hit(l.overflow.left, 10), Some(Hit::Overflow));
        assert_eq!(l.hit(1919, 47), Some(Hit::Clock));
        assert_eq!(l.hit(l.apps[1].right + 5, 10), None);
        assert_eq!(l.hit(5, 48), None);
    }

    #[test]
    fn other_monitors_have_no_tray() {
        let l = BarLayout::new(1920, 48, 96, 1, None);
        assert_eq!(l.hit(l.clock.left - 5, 10), None);
        assert_eq!(l.hit(0, 0), Some(Hit::Start));
    }

    #[test]
    fn dragging_finds_the_nearest_position() {
        let l = BarLayout::new(1920, 48, 96, 3, None);
        assert_eq!(l.app_position(0), 0);
        assert_eq!(l.app_position(l.apps[1].right - 2), 2);
        assert_eq!(l.app_position(9_999), 2);
        assert_eq!(BarLayout::default().app_position(5), 0);
    }

    #[test]
    fn a_tiny_monitor_does_not_panic() {
        assert!(BarLayout::new(50, 48, 96, 5, Some(5)).apps.is_empty());
    }
}
