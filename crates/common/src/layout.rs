//! Taskbar geometry. All input is in 96-DPI units and all output in pixels.

use crate::battery::MOST_SHOWN;
use crate::settings::{Edge, Place, Settings, Size};
use crate::status::Part;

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
const DIVIDER_SLOT: i32 = 16;
/// One device with its symbol and battery.
const BATTERY_SLOT: i32 = 52;
/// The number next to it, or below it on a bar at the side.
const BATTERY_NUMBER: i32 = 34;
const BATTERY_NUMBER_BELOW: i32 = 16;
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
    /// A divider among the apps, by its place in the same list.
    AppDivider(usize),
    Overflow,
    Tray(usize),
    Battery,
    Bluetooth,
    Wifi,
    Volume,
    Clock,
    /// A divider in the group with the clock, by its place in the settings.
    Divider(usize),
    Desktop,
}

/// What can be between Start and the end of the apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    App,
    Divider,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarLayout {
    pub start: Rect,
    /// Apps and the dividers between them.
    pub apps: Vec<Rect>,
    buttons: Vec<Button>,
    /// The arrow that opens hidden tray icons. Like everything else in that
    /// group, it is empty if it is hidden.
    pub overflow: Rect,
    pub tray: Vec<Rect>,
    /// One for each device whose battery is shown.
    pub batteries: Vec<Rect>,
    /// Empty on computers without Bluetooth.
    pub bluetooth: Rect,
    pub wifi: Rect,
    pub volume: Rect,
    pub clock: Rect,
    /// The parts of the group with the clock that take up space, by their
    /// place in the settings.
    pub status: Vec<(usize, Part, Rect)>,
    /// Shows the desktop. It touches the end of the screen, so that the mouse
    /// cannot miss it.
    pub desktop: Rect,
    /// The bar runs from top to bottom.
    pub vertical: bool,
}

/// Where two blocks start in the space from 0 to `room`. `length` is that of
/// the whole bar, whose middle is meant by the centre. Blocks with the same
/// place are next to each other, the first one in front.
fn arrange(
    (first, first_place): (i32, Place),
    (second, second_place): (i32, Place),
    room: i32,
    length: i32,
) -> (i32, i32) {
    let put = |size: i32, place| match place {
        Place::Start => 0,
        Place::Centre => ((length - size) / 2).min(room - size).max(0),
        Place::End => room - size,
    };
    if first_place == second_place {
        let from = put(first + second, first_place);
        return (from, from + first);
    }
    let (mut a, mut b) = (put(first, first_place), put(second, second_place));
    let rank = |place| match place {
        Place::Start => 0,
        Place::Centre => 1,
        Place::End => 2,
    };
    // Only a block in the middle gives way.
    let (left, right) = match rank(first_place) < rank(second_place) {
        true => ((&mut a, first, first_place), (&mut b, second, second_place)),
        false => ((&mut b, second, second_place), (&mut a, first, first_place)),
    };
    if left.2 == Place::Centre {
        *left.0 = (*left.0).min(*right.0 - left.1);
    } else if right.2 == Place::Centre {
        *right.0 = (*right.0).max(*left.0 + left.1);
    }
    (a, b)
}

impl BarLayout {
    /// Lay out a bar of `width` by `height` pixels. App buttons shrink to fit;
    /// those that still do not fit are left out. `tray` is `None` on monitors
    /// that only show apps and the clock. `batteries` is the number of devices.
    pub fn new(
        (width, height): (i32, i32),
        dpi: u32,
        settings: &Settings,
        buttons: &[Button],
        tray: Option<usize>,
        has_bluetooth: bool,
        batteries: usize,
    ) -> Self {
        let vertical = settings.bar_edge.is_side();
        let length = if vertical { height } else { width };
        let px = |v| scale(v, dpi);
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
        let room = length - px(DESKTOP_SLOT);

        let clock = if vertical { CLOCK_HEIGHT } else { CLOCK_WIDTH };
        // The arrow, if it is shown, and the icons after it.
        let arrow = |shown: bool| if shown { px(TRAY_SLOT) } else { 0 };
        let battery = px(match (vertical, settings.battery_percent) {
            (true, false) => TRAY_SLOT,
            (false, false) => BATTERY_SLOT,
            (true, true) => TRAY_SLOT + BATTERY_NUMBER_BELOW,
            (false, true) => BATTERY_SLOT + BATTERY_NUMBER,
        });
        let batteries = batteries.min(MOST_SHOWN) as i32;
        let parts: Vec<(usize, Part, bool, i32)> = settings
            .bar_status
            .list()
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let size = match (e.part, tray) {
                    (Part::Icons, Some(count)) => arrow(e.shown) + px(TRAY_SLOT) * count as i32,
                    _ if !e.shown => 0,
                    (Part::Clock, _) => px(clock),
                    (_, None) => 0,
                    (Part::Bluetooth, _) if !has_bluetooth => 0,
                    (Part::Battery, _) => battery * batteries,
                    (Part::Divider, _) => px(DIVIDER_SLOT),
                    _ => px(TRAY_SLOT),
                };
                (i, e.part, e.shown, size)
            })
            .filter(|p| p.3 > 0)
            .collect();
        let status_size: i32 = parts.iter().map(|p| p.3).sum();

        let button = px(SLOT);
        let free = (room - status_size - button).max(0);
        let dividers = buttons.iter().filter(|b| **b == Button::Divider).count() as i32;
        let apps = buttons.len() as i32 - dividers;
        let each = ((free - dividers * px(DIVIDER_SLOT)) / apps.max(1)).clamp(px(SLOT_MIN), button);
        // Where each button ends, counted from the first one.
        let mut used = 0;
        let ends: Vec<i32> = buttons
            .iter()
            .map_while(|b| {
                used += match b {
                    Button::App => each,
                    Button::Divider => px(DIVIDER_SLOT),
                };
                (used <= free).then_some(used)
            })
            .collect();
        // Start and the apps move as one block.
        let block = button + ends.last().copied().unwrap_or(0);
        let (from, mut at) = arrange(
            (block, settings.bar_icons),
            (status_size, settings.bar_status_place),
            room,
            length,
        );
        let from = from.max(0);

        let mut layout = Self {
            start: slot(from, button),
            buttons: buttons[..ends.len()].to_vec(),
            desktop: slot(room, px(DESKTOP_SLOT)),
            vertical,
            ..Self::default()
        };
        let mut begin = 0;
        for end in ends {
            let area = slot(from + button + begin, end - begin);
            layout.apps.push(area);
            begin = end;
        }
        for (i, part, shown, size) in parts {
            let area = slot(at, size);
            match part {
                Part::Icons => {
                    if shown {
                        layout.overflow = slot(at, arrow(true));
                    }
                    let first = at + arrow(shown);
                    layout.tray = (0..tray.unwrap_or(0) as i32)
                        .map(|n| slot(first + px(TRAY_SLOT) * n, px(TRAY_SLOT)))
                        .collect();
                }
                Part::Battery => {
                    let one = |n| slot(at + battery * n, battery);
                    layout.batteries = (0..batteries).map(one).collect();
                }
                Part::Bluetooth => layout.bluetooth = area,
                Part::Network => layout.wifi = area,
                Part::Volume => layout.volume = area,
                Part::Clock => layout.clock = area,
                Part::Divider => {}
            }
            layout.status.push((i, part, area));
            at += size;
        }
        layout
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
        let divider = |(i, part, area): &(usize, Part, Rect)| {
            (*part == Part::Divider && area.contains(x, y)).then_some(Hit::Divider(*i))
        };
        find(&self.apps)
            .map(|i| match self.buttons[i] {
                Button::App => Hit::App(i),
                Button::Divider => Hit::AppDivider(i),
            })
            .or_else(|| find(&self.tray).map(Hit::Tray))
            .or_else(|| find(&self.batteries).map(|_| Hit::Battery))
            .or_else(|| self.status.iter().find_map(divider))
    }

    /// Where an app button dragged to this point belongs: the button under it.
    pub fn app_position(&self, x: i32, y: i32) -> usize {
        let at = self.along(x, y);
        let before = self.apps.iter().filter(|r| self.span(r).1 <= at).count();
        before.min(self.apps.len().saturating_sub(1))
    }

    /// The place in the settings of what a button belongs to, if that can be
    /// moved within the group with the clock.
    pub fn status_part(&self, hit: Hit) -> Option<usize> {
        let wanted = match hit {
            Hit::Overflow => Part::Icons,
            Hit::Battery => Part::Battery,
            Hit::Bluetooth => Part::Bluetooth,
            Hit::Wifi => Part::Network,
            Hit::Volume => Part::Volume,
            Hit::Clock => Part::Clock,
            Hit::Divider(i) => return Some(i),
            _ => return None,
        };
        let found = self.status.iter().find(|(_, part, _)| *part == wanted);
        found.map(|(i, _, _)| *i)
    }

    /// Where a part dragged to this point belongs in the settings: the place of
    /// the part under it.
    pub fn status_position(&self, x: i32, y: i32) -> Option<usize> {
        let at = self.along(x, y);
        let over = self.status.iter().find(|(_, _, r)| at < self.span(r).1);
        over.or(self.status.last()).map(|(i, _, _)| *i)
    }

    /// Lift the part with this place in the settings, and carry it along.
    pub fn carry(&mut self, part: usize, by: i32) {
        let Some(at) = self.status.iter().position(|(i, _, _)| *i == part) else {
            return;
        };
        let (_, kind, area) = &mut self.status[at];
        let mut areas = vec![area];
        match kind {
            Part::Icons => {
                areas.push(&mut self.overflow);
                areas.extend(&mut self.tray);
            }
            Part::Battery => areas.extend(&mut self.batteries),
            Part::Bluetooth => areas.push(&mut self.bluetooth),
            Part::Network => areas.push(&mut self.wifi),
            Part::Volume => areas.push(&mut self.volume),
            Part::Clock => areas.push(&mut self.clock),
            Part::Divider => {}
        }
        for area in areas.into_iter().filter(|a| **a != Rect::default()) {
            if self.vertical {
                area.top += by;
                area.bottom += by;
            } else {
                area.left += by;
                area.right += by;
            }
        }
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
        let at = match (self.tray.get(before), self.tray.last()) {
            (Some(icon), _) => self.span(icon).0,
            (None, Some(last)) => self.span(last).1,
            (None, None) => self.span(&self.overflow).1,
        };
        let from = at - thick / 2;
        if self.vertical {
            Rect {
                top: from,
                bottom: from + thick,
                ..self.start
            }
        } else {
            Rect {
                left: from,
                right: from + thick,
                ..self.start
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Status;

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

    fn only(apps: usize) -> Vec<Button> {
        vec![Button::App; apps]
    }

    fn plain(apps: usize, tray: Option<usize>) -> BarLayout {
        BarLayout::new(WIDE, 96, &Settings::default(), &only(apps), tray, true, 2)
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
                        let l = BarLayout::new(size, dpi, &s, &only(count), Some(3), true, 2);
                        let mut all = vec![l.start];
                        all.extend(&l.apps);
                        all.push(l.overflow);
                        all.extend(&l.tray);
                        all.extend(&l.batteries);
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
            BarLayout::new(WIDE, 96, &s, &only(3), Some(0), false, 2)
        };
        assert_eq!(at(Place::Start).start.left, 0);
        let l = at(Place::Centre);
        assert_eq!(l.start.left, 1920 - l.apps[2].right);
        let l = at(Place::End);
        assert_eq!(l.apps[2].right, l.overflow.left);
    }

    #[test]
    fn both_blocks_fit_at_any_pair_of_places() {
        for &edge in Edge::ALL {
            for &icons in Place::ALL {
                for &status in Place::ALL {
                    for count in [0, 1, 5, 20, 80] {
                        let s = Settings {
                            bar_status_place: status,
                            bar_status: Status::default().divided(2),
                            ..with(edge, icons)
                        };
                        let bar = bar_rect(screen(), 96, &s);
                        let size = (bar.width(), bar.height());
                        let mut buttons = only(count);
                        buttons.insert(count / 2, Button::Divider);
                        let l = BarLayout::new(size, 96, &s, &buttons, Some(2), true, 2);
                        let mut spans = vec![l.span(&l.start), l.span(&l.desktop)];
                        spans.extend(l.apps.iter().map(|r| l.span(r)));
                        spans.extend(l.status.iter().map(|p| l.span(&p.2)));
                        spans.sort_unstable();
                        assert!(spans[0].0 >= 0);
                        for pair in spans.windows(2) {
                            let place = (edge, icons, status, count);
                            assert!(pair[0].1 <= pair[1].0, "{place:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_clock_group_joins_the_apps_at_the_same_place() {
        for &place in Place::ALL {
            let s = Settings {
                bar_status_place: place,
                ..with(Edge::Bottom, place)
            };
            let l = BarLayout::new(WIDE, 96, &s, &only(3), Some(1), true, 2);
            assert_eq!(l.apps[2].right, l.overflow.left, "{place:?}");
            match place {
                Place::Start => assert_eq!(l.start.left, 0),
                Place::Centre => assert_eq!(l.start.left, 1920 - l.clock.right),
                Place::End => assert_eq!(l.clock.right, l.desktop.left),
            }
        }
        let s = Settings {
            bar_status_place: Place::Start,
            ..with(Edge::Bottom, Place::Centre)
        };
        let l = BarLayout::new(WIDE, 96, &s, &only(3), Some(1), true, 2);
        assert_eq!(l.overflow.left, 0);
        assert!(l.start.left > l.clock.right);
    }

    #[test]
    fn hidden_parts_leave_no_gap_and_cannot_be_hit() {
        let bar_status =
            Status::from_words("clock,-volume,divider,network,-icons,-battery,bluetooth");
        let s = Settings {
            bar_status,
            ..Settings::default()
        };
        let l = BarLayout::new(WIDE, 96, &s, &only(1), Some(2), true, 2);
        assert_eq!((l.volume, l.overflow), Default::default());
        let divider = l.status[1].2;
        assert_eq!((l.clock.right, divider.right), (divider.left, l.wifi.left));
        assert_eq!(l.hit(divider.left, 5), Some(Hit::Divider(2)));
        // Hiding the arrow leaves the icons that are always shown.
        assert_eq!(l.tray[0].left, l.wifi.right);
        assert_eq!(l.hit(0, 0), Some(Hit::Start));
        let other = BarLayout::new(WIDE, 96, &s, &only(1), None, true, 2);
        assert_eq!(other.status.len(), 1);
    }

    #[test]
    fn batteries_take_the_room_that_their_devices_need() {
        let width = |battery_percent, count| {
            let s = Settings {
                battery_percent,
                ..Settings::default()
            };
            let l = BarLayout::new(WIDE, 96, &s, &only(1), Some(0), true, count);
            assert_eq!(l.batteries.len(), count.min(MOST_SHOWN));
            l.bluetooth.left - l.overflow.right
        };
        assert_eq!((width(true, 0), width(false, 0)), (0, 0));
        assert_eq!((width(true, 2), width(false, 2)), (172, 104));
        assert_eq!(width(false, 50), width(false, MOST_SHOWN));
        let mut l = plain(1, Some(0));
        let old = l.batteries.clone();
        l.carry(l.status_part(Hit::Battery).unwrap(), 7);
        assert!(old
            .iter()
            .zip(&l.batteries)
            .all(|(a, b)| a.left + 7 == b.left));
    }

    #[test]
    fn parts_are_dragged_to_the_one_under_the_mouse() {
        let l = plain(1, Some(1));
        let clock = l.status_part(Hit::Clock).unwrap();
        assert_eq!(l.status_position(l.wifi.left + 1, 5), Some(3));
        assert_eq!(l.status_position(0, 5), Some(0));
        assert_eq!(l.status_position(9_999, 5), Some(clock));
        assert_eq!(l.status_part(Hit::Overflow), Some(0));
        assert_eq!(l.status_part(Hit::Start), None);
        let mut carried = l.clone();
        carried.carry(0, -10);
        assert_eq!(carried.tray[0].left, l.tray[0].left - 10);
        assert_eq!(carried.overflow.left, l.overflow.left - 10);
        assert_eq!(carried.wifi, l.wifi);
    }

    #[test]
    fn dividers_between_apps_are_thin_and_no_apps() {
        let buttons = [Button::App, Button::Divider, Button::App];
        let l = BarLayout::new(WIDE, 96, &Settings::default(), &buttons, None, true, 2);
        assert_eq!((l.apps[1].width(), l.apps[2].left), (16, 48 + 48 + 16));
        assert_eq!(l.hit(l.apps[1].left, 5), Some(Hit::AppDivider(1)));
        assert_eq!(l.hit(l.apps[2].left, 5), Some(Hit::App(2)));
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
        assert_eq!(l.hit(l.batteries[1].left, 10), Some(Hit::Battery));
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
            &only(3),
            None,
            true,
            2,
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
        let l = BarLayout::new(
            (50, 48),
            96,
            &Settings::default(),
            &only(5),
            Some(5),
            true,
            2,
        );
        assert!(l.apps.is_empty());
    }
}
