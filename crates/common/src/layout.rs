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

pub const BAR_HEIGHT: i32 = 44;
const MENU_WIDTH: i32 = 52;
const CLOCK_WIDTH: i32 = 92;
const TRAY_SLOT: i32 = 28;
const BUTTON_MAX: i32 = 200;
const BUTTON_MIN: i32 = 44;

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
    Menu,
    Window(usize),
    Tray(usize),
    Clock,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarLayout {
    pub menu: Rect,
    pub windows: Vec<Rect>,
    pub tray: Vec<Rect>,
    pub clock: Rect,
}

impl BarLayout {
    /// Lay out a bar of `width` by `height` pixels. Buttons shrink to fit;
    /// those that still do not fit at the minimum width are left out.
    pub fn new(width: i32, height: i32, dpi: u32, windows: usize, tray: usize) -> Self {
        let slot = |left: i32, w: i32| Rect {
            left,
            top: 0,
            right: left + w,
            bottom: height,
        };
        let clock_w = scale(CLOCK_WIDTH, dpi);
        let tray_w = scale(TRAY_SLOT, dpi);
        let clock = slot(width - clock_w, clock_w);
        let tray_left = clock.left - tray_w * tray as i32;
        let tray = (0..tray)
            .map(|i| slot(tray_left + tray_w * i as i32, tray_w))
            .collect();

        let menu = slot(0, scale(MENU_WIDTH, dpi));
        let room = (tray_left - menu.right).max(0);
        let min = scale(BUTTON_MIN, dpi);
        let shown = windows.min((room / min) as usize);
        let button = if shown == 0 {
            0
        } else {
            (room / shown as i32).min(scale(BUTTON_MAX, dpi))
        };
        let windows = (0..shown)
            .map(|i| slot(menu.right + button * i as i32, button))
            .collect();
        Self {
            menu,
            windows,
            tray,
            clock,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if self.menu.contains(x, y) {
            return Some(Hit::Menu);
        }
        if self.clock.contains(x, y) {
            return Some(Hit::Clock);
        }
        if let Some(i) = self.windows.iter().position(|r| r.contains(x, y)) {
            return Some(Hit::Window(i));
        }
        self.tray
            .iter()
            .position(|r| r.contains(x, y))
            .map(Hit::Tray)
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
        assert_eq!(bar_rect(area, 96).top, 1080 - 44);
        assert_eq!(bar_rect(area, 144).top, 1080 - 66);
        assert_eq!(bar_rect(area, 144).left, -1920);
    }

    #[test]
    fn nothing_overlaps_for_any_window_count() {
        for dpi in [96, 120, 144, 192] {
            for count in 0..60 {
                let l = BarLayout::new(1920, scale(BAR_HEIGHT, dpi), dpi, count, 3);
                let mut all = vec![l.menu];
                all.extend(&l.windows);
                all.extend(&l.tray);
                all.push(l.clock);
                for pair in all.windows(2) {
                    assert!(pair[0].right <= pair[1].left, "dpi {dpi} count {count}");
                }
                assert_eq!(all.last().unwrap().right, 1920);
            }
        }
    }

    #[test]
    fn buttons_shrink_then_drop_off() {
        let few = BarLayout::new(1920, 44, 96, 3, 0);
        assert_eq!(few.windows[0].width(), 200);
        let many = BarLayout::new(1920, 44, 96, 500, 0);
        assert!(many.windows.len() < 500);
        assert!(many.windows[0].width() >= 44);
    }

    #[test]
    fn hit_testing_matches_the_layout() {
        let l = BarLayout::new(1920, 44, 96, 2, 1);
        assert_eq!(l.hit(5, 5), Some(Hit::Menu));
        assert_eq!(l.hit(l.windows[1].left, 10), Some(Hit::Window(1)));
        assert_eq!(l.hit(l.tray[0].left, 10), Some(Hit::Tray(0)));
        assert_eq!(l.hit(1919, 43), Some(Hit::Clock));
        assert_eq!(l.hit(l.windows[1].right + 5, 10), None);
        assert_eq!(l.hit(5, 44), None);
    }

    #[test]
    fn a_tiny_monitor_does_not_panic() {
        let l = BarLayout::new(50, 44, 96, 5, 5);
        assert!(l.windows.is_empty());
    }
}
