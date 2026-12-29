//! Where everything around the lists is: tabs, buttons, the address, the side
//! bar and the preview. The same list is used for drawing and for clicks.

use crate_common::files::place::{crumbs, Place};
use crate_common::files::sort::SortBy;
use crate_common::layout::{scale, Rect};
use crate_win::draw::{glyph, Colour};

use crate::command::{Command, Menu};

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Tab(usize),
    TabClose(usize),
    Minimise,
    Maximise,
    Close,
    Button(Command),
    Crumb(Place),
    Address,
    Search,
    SearchClear,
    Side(usize),
    SideArrow(usize),
    SideEdge,
    SideBlank,
    Preview,
    /// A control of the audio or video in the preview.
    Media(MediaPart),
    PreviewEdge,
    Split,
    Strip(usize),
    Column(usize, SortBy),
    ColumnEdge(usize, SortBy),
    /// A pane, then an item in it.
    Item(usize, usize),
    Check(usize, usize),
    Bar(usize),
    Blank(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaPart {
    /// The picture itself. Plays and pauses.
    Screen,
    Play,
    Track,
    Mute,
}

/// Something around the lists that can be clicked.
#[derive(Debug, Clone)]
pub struct Part {
    pub area: Rect,
    pub hit: Hit,
    pub glyph: &'static str,
    pub text: String,
    pub enabled: bool,
    pub on: bool,
}

/// A row of the side bar.
#[derive(Debug, Clone, PartialEq)]
pub struct SideRow {
    pub title: String,
    /// `None` for a heading.
    pub place: Option<Place>,
    pub glyph: &'static str,
    pub colour: Option<Colour>,
    pub depth: i32,
    /// Whether it has folders inside, and whether they are shown.
    pub branches: Option<bool>,
    pub pinned: bool,
    /// How full a drive is, from 0 to 1.
    pub full: Option<f32>,
}

#[derive(Default)]
pub struct Chrome {
    pub size: (i32, i32),
    pub dpi: u32,
    pub parts: Vec<Part>,
    pub title: Rect,
    pub address: Rect,
    pub search: Rect,
    pub side: Rect,
    /// Everything between the side bar and the preview.
    pub middle: Rect,
    pub preview: Rect,
    pub status: Rect,
}

/// What the layout depends on.
pub struct Wish<'a> {
    pub size: (i32, i32),
    pub dpi: u32,
    pub tabs: usize,
    pub tab: usize,
    pub place: &'a Place,
    pub place_title: String,
    pub filtering: bool,
    pub side: i32,
    pub preview: Option<i32>,
    pub two_panes: bool,
    pub enabled: &'a dyn Fn(&Command) -> bool,
    pub measure: &'a dyn Fn(&str) -> i32,
}

pub const TITLE: i32 = 40;
const TOOLS: i32 = 46;
const COMMANDS: i32 = 42;
const STATUS: i32 = 28;
const CAPTION: i32 = 46;
const MOST_TAB: i32 = 232;
pub const SIDE_ROW: i32 = 32;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

impl Chrome {
    pub fn new(w: &Wish<'_>) -> Chrome {
        let px = |v| scale(v, w.dpi);
        let (width, height) = w.size;
        let mut c = Chrome {
            size: w.size,
            dpi: w.dpi,
            title: rect(0, 0, width, px(TITLE)),
            ..Chrome::default()
        };
        c.title_bar(w);
        c.tools(w);
        c.commands(w);
        let top = px(TITLE + TOOLS + COMMANDS);
        let bottom = (height - px(STATUS)).max(top);
        c.status = rect(0, bottom, width, height);
        // The side bars give way before the list gets too narrow.
        let least = px(300);
        let side = px(w.side).min(width - least).max(0);
        let side = if side < px(90) { 0 } else { side };
        let preview = w.preview.map_or(0, px).min(width - side - least).max(0);
        let preview = if preview < px(140) { 0 } else { preview };
        c.side = rect(0, top, side, bottom);
        c.preview = rect(width - preview, top, width, bottom);
        c.middle = rect(side, top, width - preview, bottom);
        c.status_buttons(w);
        c
    }

    fn add(&mut self, area: Rect, hit: Hit, glyph: &'static str) -> &mut Part {
        self.parts.push(Part {
            area,
            hit,
            glyph,
            text: String::new(),
            enabled: true,
            on: false,
        });
        let last = self.parts.len() - 1;
        &mut self.parts[last]
    }

    fn title_bar(&mut self, w: &Wish<'_>) {
        let px = |v| scale(v, w.dpi);
        let (width, tall) = (w.size.0, px(TITLE));
        let buttons = [
            (Hit::Close, glyph::SHUT),
            (Hit::Maximise, glyph::MAXIMISE),
            (Hit::Minimise, glyph::MINIMISE),
        ];
        for (i, (hit, glyph)) in buttons.into_iter().enumerate() {
            let right = width - px(CAPTION) * i as i32;
            self.add(rect(right - px(CAPTION), 0, right, tall), hit, glyph);
        }
        // Keep a part of the title bar free to drag the window by.
        let room = width - px(3 * CAPTION + 40 + 48);
        let count = w.tabs.max(1) as i32;
        let each = (room / count).min(px(MOST_TAB)).max(px(36));
        let first = px(8);
        for i in 0..w.tabs {
            let left = first + each * i as i32;
            let area = rect(left, px(6), left + each - px(2), tall);
            self.add(area, Hit::Tab(i), "").on = i == w.tab;
            // Narrow tabs have no room for it, except the current one.
            if each > px(90) || i == w.tab && each > px(60) {
                let close = rect(area.right - px(30), px(11), area.right - px(6), px(35));
                self.add(close, Hit::TabClose(i), glyph::CLOSE);
            }
        }
        let left = first + each * count + px(2);
        let area = rect(left, px(8), left + px(30), px(36));
        self.add(area, Hit::Button(Command::NewTab), glyph::ADD);
    }

    fn tools(&mut self, w: &Wish<'_>) {
        let px = |v| scale(v, w.dpi);
        let width = w.size.0;
        let (top, bottom) = (px(TITLE + 7), px(TITLE + 41));
        let mut left = px(8);
        for (command, glyph) in [
            (Command::Back, glyph::BACK),
            (Command::Forward, glyph::FORWARD),
            (Command::Up, glyph::UPWARD),
            (Command::Refresh, glyph::REFRESH),
        ] {
            let enabled = (w.enabled)(&command);
            let area = rect(left, top, left + px(36), bottom);
            self.add(area, Hit::Button(command), glyph).enabled = enabled;
            left += px(38);
        }
        let search = (width / 4).clamp(px(120), px(280));
        self.search = rect(width - px(10) - search, top, width - px(10), bottom);
        self.address = rect(left + px(6), top, self.search.left - px(8), bottom);
        let (address, search) = (self.address, self.search);
        self.add(address, Hit::Address, "");
        self.add(search, Hit::Search, glyph::SEARCH);
        if w.filtering {
            let area = rect(search.right - px(32), top, search.right - px(2), bottom);
            self.add(area, Hit::SearchClear, glyph::CLOSE);
        }
        self.crumbs(w);
    }

    fn crumbs(&mut self, w: &Wish<'_>) {
        let px = |v| scale(v, w.dpi);
        let steps: Vec<(String, Place)> = match w.place {
            Place::Folder(path) => {
                let folder = |(name, path)| (name, Place::Folder(path));
                let steps = crumbs(path).into_iter().map(folder);
                let network = path
                    .starts_with(r"\\")
                    .then(|| (Place::Network.title(), Place::Network));
                network.into_iter().chain(steps).collect()
            }
            Place::Zip { file, inside } => {
                let zip = |inside: &str| Place::Zip {
                    file: file.clone(),
                    inside: inside.to_string(),
                };
                let mut steps: Vec<(String, Place)> = crumbs(file)
                    .into_iter()
                    .map(|(name, path)| (name, Place::Folder(path)))
                    .collect();
                if let Some(last) = steps.last_mut() {
                    last.1 = zip("");
                }
                let mut at = 0;
                for part in inside.split_inclusive('/') {
                    at += part.len();
                    let name = part.trim_end_matches('/').to_string();
                    steps.push((name, zip(&inside[..at])));
                }
                steps
            }
            place => vec![(w.place_title.clone(), place.clone())],
        };
        let gap = px(16);
        let wide: Vec<i32> = steps
            .iter()
            .map(|(name, _)| (w.measure)(name).min(px(260)) + px(16))
            .collect();
        // The end of a path says the most, so the start is what goes.
        let start = self.address.left + px(34);
        let room = self.address.right - px(24) - start;
        let mut first = steps.len().saturating_sub(1);
        let mut used = wide.last().copied().unwrap_or(0);
        while first > 0 && used + wide[first - 1] + gap <= room {
            first -= 1;
            used += wide[first] + gap;
        }
        let mut left = start;
        let (top, bottom) = (self.address.top + px(4), self.address.bottom - px(4));
        if first > 0 {
            // Opens the first step that does not fit.
            let place = steps[first - 1].1.clone();
            let area = rect(left - px(6), top, left + px(18), bottom);
            self.add(area, Hit::Crumb(place), "").text = "…".into();
            left += px(12) + gap;
        }
        for (i, (name, place)) in steps.into_iter().enumerate().skip(first) {
            let right = (left + wide[i]).min(self.address.right - px(8));
            let last = i + 1 == wide.len();
            let part = self.add(rect(left, top, right, bottom), Hit::Crumb(place), "");
            part.text = name;
            part.on = last;
            left = right + gap;
        }
    }

    fn commands(&mut self, w: &Wish<'_>) {
        let px = |v| scale(v, w.dpi);
        let (top, bottom) = (px(TITLE + TOOLS + 3), px(TITLE + TOOLS + 37));
        let mut left = px(8);
        let mut right = w.size.0 - px(8);
        for (command, glyph, on) in [
            (Command::PreviewPane, glyph::PREVIEW, w.preview.is_some()),
            (Command::TwoPanes, glyph::TWO_PANES, w.two_panes),
        ] {
            let area = rect(right - px(38), top, right, bottom);
            self.add(area, Hit::Button(command), glyph).on = on;
            right -= px(40);
        }
        let bin = *w.place == Place::RecycleBin;
        let zip = matches!(w.place, Place::Zip { .. });
        let mut row: Vec<(Command, &'static str, &str)> = Vec::new();
        if bin {
            row.push((Command::Restore, glyph::UNDO, "Restore"));
            row.push((Command::Erase, glyph::DELETE, "Delete for good"));
            row.push((Command::EmptyBin, glyph::ARCHIVE, "Empty Recycle Bin"));
        } else if zip {
            row.push((Command::Extract, glyph::ARCHIVE, "Extract all"));
        } else {
            row.push((Command::Menu(Menu::New), glyph::ADD, "New"));
            row.push((Command::Cut, glyph::CUT, ""));
            row.push((Command::Copy, glyph::COPY, ""));
            row.push((Command::Paste, glyph::PASTE, ""));
            row.push((Command::Rename, glyph::RENAME, ""));
            row.push((Command::Delete, glyph::DELETE, ""));
        }
        row.push((Command::Menu(Menu::Sort), glyph::SORT, "Sort"));
        row.push((Command::Menu(Menu::View), glyph::VIEW, "View"));
        row.push((Command::Menu(Menu::Select), glyph::SELECT, "Select"));
        row.push((Command::Menu(Menu::More), glyph::MORE, ""));
        let texts: i32 = row.iter().map(|r| (w.measure)(r.2)).sum();
        let menus = row.iter().filter(|r| is_menu(&r.0)).count() as i32;
        // Too narrow for words: symbols alone still say enough.
        let words = left + texts + px(46) * row.len() as i32 + px(14) * menus < right;
        for (command, glyph, text) in row {
            let text = if words || bin || zip { text } else { "" };
            let menu = is_menu(&command) && !text.is_empty();
            let long = match text {
                "" => px(38),
                text => (w.measure)(text) + px(44) + if menu { px(16) } else { 0 },
            };
            if left + long > right {
                break;
            }
            let enabled = (w.enabled)(&command);
            let area = rect(left, top, left + long, bottom);
            let part = self.add(area, Hit::Button(command), glyph);
            part.text = text.into();
            part.enabled = enabled;
            left += long + px(2);
        }
    }

    fn status_buttons(&mut self, w: &Wish<'_>) {
        let px = |v| scale(v, w.dpi);
        let mut right = self.status.right - px(8);
        for (command, glyph) in [
            (
                Command::View(crate_common::files::views::View::Large),
                glyph::VIEW,
            ),
            (
                Command::View(crate_common::files::views::View::Details),
                glyph::LIST,
            ),
        ] {
            let (top, bottom) = (self.status.top + px(2), self.status.bottom - px(2));
            let area = rect(right - px(30), top, right, bottom);
            self.add(area, Hit::Button(command), glyph);
            right -= px(32);
        }
    }

    /// The part at a point. Later parts lie on top of earlier ones.
    pub fn part(&self, x: i32, y: i32) -> Option<&Part> {
        self.parts.iter().rfind(|p| p.area.contains(x, y))
    }
}

pub fn is_menu(command: &Command) -> bool {
    matches!(command, Command::Menu(_))
}

/// Columns of the details view from left to right, with their edges. The name
/// gets what the others leave, and others disappear when it gets too narrow.
pub fn columns(
    width: i32,
    dpi: u32,
    wanted: &[(SortBy, i32)],
    before: i32,
) -> Vec<(SortBy, i32, i32)> {
    const LEAST_NAME: i32 = 170;
    let px = |v| scale(v, dpi);
    let room = width - before - px(LEAST_NAME) - px(16);
    let (mut used, mut kept) = (0, Vec::new());
    for &(by, wide) in wanted {
        if used + px(wide) > room {
            break;
        }
        used += px(wide);
        kept.push((by, px(wide)));
    }
    let mut left = width - px(16) - used;
    let mut out = vec![(SortBy::Name, 0, left)];
    for (by, wide) in kept {
        out.push((by, left, left + wide));
        left += wide;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chrome(width: i32, tabs: usize, path: &str) -> Chrome {
        let place = Place::Folder(path.into());
        Chrome::new(&Wish {
            size: (width, 700),
            dpi: 96,
            tabs,
            tab: 0,
            place: &place,
            place_title: String::new(),
            filtering: false,
            side: 220,
            preview: Some(280),
            two_panes: false,
            enabled: &|_| true,
            measure: &|t| t.chars().count() as i32 * 7,
        })
    }

    #[test]
    fn nothing_leaves_the_window_at_any_width() {
        for width in (520..2600).step_by(40) {
            for tabs in [1, 3, 10] {
                let c = chrome(width, tabs, r"C:\Users\somebody\Documents\Work\2026");
                for p in &c.parts {
                    let inside = p.area.left >= 0 && p.area.right <= width;
                    assert!(inside, "{width} {tabs} {:?}", p.hit);
                    assert!(p.area.width() > 0, "{width} {:?}", p.hit);
                }
                assert!(c.middle.width() >= 300);
            }
        }
    }

    #[test]
    fn buttons_do_not_overlap() {
        for width in (520..2000).step_by(60) {
            let c = chrome(width, 2, r"C:\a");
            let buttons: Vec<_> = c
                .parts
                .iter()
                .filter(|p| matches!(p.hit, Hit::Button(_)))
                .collect();
            for (i, a) in buttons.iter().enumerate() {
                for b in &buttons[i + 1..] {
                    let apart = a.area.right <= b.area.left
                        || b.area.right <= a.area.left
                        || a.area.bottom <= b.area.top
                        || b.area.bottom <= a.area.top;
                    assert!(apart, "{width} {:?} {:?}", a.hit, b.hit);
                }
            }
        }
    }

    #[test]
    fn long_paths_keep_their_end() {
        let path = format!(r"C:\{}\end", vec!["long folder name"; 30].join("\\"));
        let c = chrome(900, 1, &path);
        let crumbs: Vec<&str> = c
            .parts
            .iter()
            .filter(|p| matches!(p.hit, Hit::Crumb(_)))
            .map(|p| p.text.as_str())
            .collect();
        assert_eq!(crumbs.first(), Some(&"…"));
        assert_eq!(crumbs.last(), Some(&"end"));
    }

    #[test]
    fn columns_give_way_to_the_name() {
        let wanted = [(SortBy::Modified, 150), (SortBy::Size, 90)];
        let all = columns(800, 96, &wanted, 0);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].2, all[1].1);
        assert_eq!(columns(340, 96, &wanted, 0).len(), 2);
        assert_eq!(columns(200, 96, &wanted, 0).len(), 1);
    }
}
