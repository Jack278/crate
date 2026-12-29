//! What is in a file, for the pane at the side and the pop-up of the space bar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::files::entry::{size_text, thousands, Entry, Extra, Kind};
use crate_common::files::markdown::{self, Block};
use crate_common::layout::{scale, Rect};
use crate_win::draw::{glyph, Align, Canvas, Colour, Font, Image, Style};
use crate_win::folders::{self, Contents};
use crate_win::icons;
use crate_win::media::{time_text, Player};
use crate_win::theme::Theme;

use crate::chrome::MediaPart;

/// More than this would only make scrolling slower, not help anyone.
const MOST_TEXT: u64 = 512 << 10;
const MOST_MARKDOWN: u64 = 128 << 10;
const MOST_LINE: usize = 2_000;

pub enum Content {
    Picture {
        image: Image,
        /// The real size, if this is the picture itself and not its thumbnail.
        size: Option<(u32, u32)>,
    },
    Text(Vec<String>),
    Markdown(Vec<Block>),
    Nothing,
}

/// Runs on a thread of its own.
pub fn load(entry: &Entry, path: &str, room: (u32, u32)) -> Content {
    if entry.is_folder() {
        return Content::Nothing;
    }
    let ending = entry.extension();
    let kind = Kind::of(&ending);
    if matches!(ending.as_str(), "md" | "markdown") {
        if let Some(text) = folders::read_text(path, MOST_MARKDOWN) {
            return Content::Markdown(markdown::parse(&text));
        }
    }
    if kind == Kind::Image {
        if let Some((image, size)) = icons::fit_picture(path, room.0, room.1) {
            return Content::Picture {
                image,
                size: Some(size),
            };
        }
    }
    // Small files without a known ending are often text too.
    let maybe_text = kind == Kind::Other && entry.size < MOST_TEXT;
    if Kind::is_text(&ending) || maybe_text {
        if let Some(text) = folders::read_text(path, MOST_TEXT) {
            let line = |l: &str| {
                let l = l.replace('\t', "    ");
                l.chars().take(MOST_LINE).collect()
            };
            return Content::Text(text.lines().map(line).collect());
        }
    }
    let edge = room.0.min(room.1).clamp(96, 1024) as i32;
    match icons::from_path(path, edge, true) {
        Some(image) => Content::Picture { image, size: None },
        None => Content::Nothing,
    }
}

/// One thing on show, with its scroll position.
pub struct Shown {
    pub entry: Entry,
    pub path: String,
    /// `None` while it is loading.
    pub content: Option<Loaded>,
    pub contents: Option<Contents>,
    pub kind: String,
    pub scroll: Cell<i32>,
    /// An audio or video file that is really there.
    pub playable: bool,
    /// Made when the user first presses play.
    pub player: Option<Player>,
    /// The height of everything, as last drawn.
    height: Cell<i32>,
    /// How tall each Markdown block is for one width.
    blocks: RefCell<(i32, Vec<i32>)>,
}

pub enum Loaded {
    Picture(Rc<Image>, Option<(u32, u32)>),
    Text(Vec<String>),
    Markdown(Vec<Block>),
    Nothing,
}

impl From<Content> for Loaded {
    fn from(content: Content) -> Self {
        match content {
            Content::Picture { image, size } => Loaded::Picture(Rc::new(image), size),
            Content::Text(lines) => Loaded::Text(lines),
            Content::Markdown(blocks) => Loaded::Markdown(blocks),
            Content::Nothing => Loaded::Nothing,
        }
    }
}

impl Shown {
    pub fn new(entry: Entry, path: String) -> Shown {
        let kind = match entry.extra.as_deref() {
            Some(Extra::Drive { kind, .. } | Extra::Network(kind)) => (*kind).to_string(),
            _ => icons::type_name(&entry.extension(), entry.is_folder()),
        };
        Shown {
            entry,
            path,
            content: None,
            contents: None,
            kind,
            scroll: Cell::new(0),
            playable: false,
            player: None,
            height: Cell::new(0),
            blocks: RefCell::default(),
        }
    }

    pub fn scroll_by(&self, by: i32, room: i32) {
        let most = (self.height.get() - room).max(0);
        self.scroll.set((self.scroll.get() + by).clamp(0, most));
    }

    /// The most useful facts, one per line.
    pub fn facts(&self) -> Vec<(&'static str, String)> {
        let e = &self.entry;
        let mut facts = vec![("Type", self.kind.clone())];
        if let Some(Extra::Drive { free, total, .. }) = e.extra.as_deref() {
            if *total > 0 {
                facts.push(("Free", size_text(*free)));
                facts.push(("Size", size_text(*total)));
            }
            return facts;
        }
        if !e.is_folder() {
            facts.push(("Size", size_text(e.size)));
        } else if let Some(c) = &self.contents {
            facts.push(("Size", size_text(c.bytes)));
            facts.push((
                "Contains",
                format!(
                    "{} files, {} folders",
                    thousands(c.files),
                    thousands(c.folders)
                ),
            ));
        }
        if let Some(Loaded::Picture(_, Some((w, h)))) = &self.content {
            facts.push(("Dimensions", format!("{w} × {h}")));
        }
        for (name, time) in [("Changed", e.modified), ("Created", e.created)] {
            if time > 0 {
                let (date, time) = folders::date_text(time);
                facts.push((name, format!("{date} {time}")));
            }
        }
        facts
    }

    /// Draw the contents alone.
    pub fn draw(
        &self,
        c: &Canvas,
        t: &Theme,
        dpi: u32,
        area: Rect,
        icon: Option<Rc<Image>>,
        media: MediaLook,
    ) {
        if !self.playable {
            return self.still(c, t, dpi, area, icon);
        }
        let controls = Controls::new(area, dpi);
        let film = self.player.as_ref().and_then(|p| p.picture());
        match film {
            Some(film) => c.film(&film, fitted(&film, controls.screen)),
            None => self.still(c, t, dpi, controls.screen, icon),
        }
        self.controls(c, t, dpi, &controls, media);
    }

    fn controls(&self, c: &Canvas, t: &Theme, dpi: u32, at: &Controls, media: MediaLook) {
        let px = |v| scale(v, dpi);
        let player = self.player.as_ref();
        let playing = player.is_some_and(Player::playing);
        let failed = player.is_some_and(Player::failed);
        let symbol = if playing { glyph::PAUSE } else { glyph::PLAY };
        if failed {
            let words = Rect {
                top: at.screen.bottom - px(26),
                ..at.screen
            };
            c.fill(words, px(5) as f32, t.panel);
            let text = "Windows cannot play this file";
            c.text(text, words, Align::Centre, Font::Small, t.danger);
        } else if !playing {
            // Says that this is more than a picture.
            let size = px(52).min(at.screen.height()).min(at.screen.width());
            let left = at.screen.left + (at.screen.width() - size) / 2;
            let top = at.screen.top + (at.screen.height() - size) / 2;
            let disc = Rect {
                left,
                top,
                right: left + size,
                bottom: top + size,
            };
            let hot = media.hot == Some(MediaPart::Screen);
            let shade = Colour(0x000000, if hot { 0.75 } else { 0.55 });
            c.fill(disc, size as f32 / 2.0, shade);
            c.text(
                symbol,
                disc,
                Align::Centre,
                Font::Icon,
                Colour(0xffffff, 1.0),
            );
        }
        let sound = if media.muted {
            glyph::MUTE
        } else {
            glyph::VOLUME
        };
        for (area, part, symbol) in [
            (at.play, MediaPart::Play, symbol),
            (at.mute, MediaPart::Mute, sound),
        ] {
            if media.hot == Some(part) {
                c.fill(area, px(5) as f32, t.hover);
            }
            c.text(symbol, area, Align::Centre, Font::Icon, t.text);
        }
        let (position, length) = match player {
            Some(p) => (p.position(), p.length()),
            None => (0.0, None),
        };
        let part = length.map_or(0.0, |l| (position / l).clamp(0.0, 1.0));
        let middle = (at.track.top + at.track.bottom) / 2;
        let line = Rect {
            top: middle - px(2),
            bottom: middle + px(2),
            ..at.track
        };
        let done = Rect {
            right: line.left + (f64::from(line.width()) * part) as i32,
            ..line
        };
        c.fill(line, px(2) as f32, t.active);
        c.fill(done, px(2) as f32, t.accent);
        if length.is_some() {
            let half = px(if media.hot == Some(MediaPart::Track) {
                7
            } else {
                5
            });
            let knob = Rect {
                left: done.right - half,
                top: middle - half,
                right: done.right + half,
                bottom: middle + half,
            };
            c.fill(knob, half as f32, t.accent);
        }
        if at.time.width() > 0 {
            let text = match length {
                Some(length) => format!("{} / {}", time_text(position), time_text(length)),
                None => time_text(position),
            };
            c.text(&text, at.time, Align::Right, Font::Small, t.muted);
        }
    }

    /// Everything that does not move.
    fn still(&self, c: &Canvas, t: &Theme, dpi: u32, area: Rect, icon: Option<Rc<Image>>) {
        let px = |v| scale(v, dpi);
        match &self.content {
            Some(Loaded::Picture(image, _)) => {
                self.height.set(0);
                picture(c, image, area);
            }
            Some(Loaded::Text(lines)) => {
                let row = px(18);
                self.height.set(lines.len() as i32 * row + px(16));
                self.scroll_by(0, area.height());
                c.fill(area, px(6) as f32, t.field);
                let first = (self.scroll.get() / row).max(0);
                let count = area.height() / row + 2;
                let digits = lines.len().to_string().len() as i32;
                let gutter = px(8 * digits + 16);
                c.clip(area, || {
                    for i in first..(first + count).min(lines.len() as i32) {
                        let top = area.top + px(8) + i * row - self.scroll.get();
                        let line = Rect {
                            left: area.left,
                            top,
                            right: area.left + gutter - px(8),
                            bottom: top + row,
                        };
                        let number = (i + 1).to_string();
                        c.text(&number, line, Align::Right, Font::Mono, t.muted.fade(0.6));
                        let line = Rect {
                            left: area.left + gutter,
                            right: area.right + px(20_000),
                            ..line
                        };
                        c.text(&lines[i as usize], line, Align::Left, Font::Mono, t.text);
                    }
                });
            }
            Some(Loaded::Markdown(blocks)) => {
                c.fill(area, px(6) as f32, t.field);
                c.clip(area, || {
                    self.markdown(c, t, dpi, area.inset(px(14)), blocks)
                });
            }
            _ => {
                self.height.set(0);
                if let Some(icon) = icon {
                    let edge = px(96).min(area.width()).min(area.height());
                    let (x, y) = (area.left + area.width() / 2, area.top + area.height() / 2);
                    let middle = Rect {
                        left: x - edge / 2,
                        top: y - edge / 2,
                        right: x + edge / 2,
                        bottom: y + edge / 2,
                    };
                    c.image(&icon, middle, 1.0);
                }
            }
        }
    }

    fn markdown(&self, c: &Canvas, t: &Theme, dpi: u32, area: Rect, blocks: &[Block]) {
        let px = |v| scale(v, dpi);
        let gap = px(10);
        let mut known = self.blocks.borrow_mut();
        if known.0 != area.width() {
            let measure = |b| block(c, t, dpi, area.left, 0, area.width(), b, false);
            *known = (area.width(), blocks.iter().map(measure).collect());
        }
        let total: i32 = known.1.iter().map(|h| h + gap).sum();
        self.height.set(total + px(28));
        self.scroll_by(0, area.height() + px(28));
        let mut top = area.top - self.scroll.get();
        for (b, height) in blocks.iter().zip(&known.1) {
            if top + height > area.top - px(14) && top < area.bottom + px(14) {
                block(c, t, dpi, area.left, top, area.width(), b, true);
            }
            top += height + gap;
        }
    }
}

/// What the controls of audio and video look like right now.
#[derive(Debug, Clone, Copy, Default)]
pub struct MediaLook {
    pub hot: Option<MediaPart>,
    pub muted: bool,
}

/// Where the controls of audio and video are. Used for drawing and for clicks.
pub struct Controls {
    pub screen: Rect,
    pub play: Rect,
    pub track: Rect,
    pub time: Rect,
    pub mute: Rect,
}

impl Controls {
    pub fn new(area: Rect, dpi: u32) -> Controls {
        let px = |v| scale(v, dpi);
        let top = (area.bottom - px(36)).max(area.top);
        let row = |left: i32, right: i32| Rect {
            left,
            top: top + px(4),
            right: right.max(left),
            bottom: area.bottom,
        };
        let play = row(area.left, area.left + px(34));
        let mute = row(area.right - px(34), area.right);
        let words = if area.width() < px(220) { 0 } else { px(94) };
        let time = row(mute.left - px(4) - words, mute.left - px(4));
        Controls {
            screen: Rect {
                bottom: top,
                ..area
            },
            track: row(play.right + px(10), time.left - px(8)),
            play,
            time,
            mute,
        }
    }

    pub fn at(&self, x: i32, y: i32) -> Option<MediaPart> {
        // The track is thin, so its ends may be missed by a little.
        let track = Rect {
            left: self.track.left - 6,
            right: self.track.right + 6,
            ..self.track
        };
        [
            (self.play, MediaPart::Play),
            (self.mute, MediaPart::Mute),
            (track, MediaPart::Track),
            (self.screen, MediaPart::Screen),
        ]
        .into_iter()
        .find(|(area, _)| area.contains(x, y))
        .map(|(_, part)| part)
    }

    /// How far along the track the mouse is, from 0 to 1.
    pub fn along(&self, x: i32) -> f64 {
        let part = f64::from(x - self.track.left) / f64::from(self.track.width().max(1));
        part.clamp(0.0, 1.0)
    }
}

/// A picture as large as it fits, but never blurred up a lot.
pub fn picture(c: &Canvas, image: &Image, area: Rect) {
    c.image(image, fitted(image, area), 1.0);
}

fn fitted(image: &Image, area: Rect) -> Rect {
    let (w, h) = (
        f64::from(image.width.max(1)),
        f64::from(image.height.max(1)),
    );
    let fit = (f64::from(area.width()) / w).min(f64::from(area.height()) / h);
    let fit = fit.min(1.0);
    let (w, h) = ((w * fit) as i32, (h * fit) as i32);
    let left = area.left + (area.width() - w) / 2;
    let top = area.top + (area.height() - h) / 2;
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// Draw or only measure one block. Returns its height.
#[allow(clippy::too_many_arguments)]
fn block(
    c: &Canvas,
    t: &Theme,
    dpi: u32,
    left: i32,
    top: i32,
    width: i32,
    b: &Block,
    draw: bool,
) -> i32 {
    let px = |v| scale(v, dpi);
    let styles: Vec<_> = b
        .styles
        .iter()
        .map(|(range, style)| {
            let style = match style {
                markdown::Style::Bold => Style::Bold,
                markdown::Style::Italic => Style::Italic,
                markdown::Style::Code => Style::Mono,
                markdown::Style::Link => Style::Underline,
            };
            (range.clone(), style)
        })
        .collect();
    let colour = draw.then_some(t.text);
    let rich = |left: i32, top: i32, width: i32, font, colour| {
        c.rich(&b.text, &styles, (left, top, width), font, colour)
    };
    match &b.kind {
        markdown::Kind::Heading(level) => {
            let font = match level {
                1 => Font::Title,
                2 => Font::Large,
                _ => Font::Strong,
            };
            px(6) + rich(left, top + px(6), width, font, colour)
        }
        markdown::Kind::Paragraph => rich(left, top, width, Font::Normal, colour),
        markdown::Kind::Item(depth, mark) => {
            let indent = px(20 * (*depth as i32 + 1) + 4);
            if draw {
                let area = Rect {
                    left,
                    top,
                    right: left + indent - px(8),
                    bottom: top + px(19),
                };
                c.text(mark, area, Align::Right, Font::Normal, t.muted);
            }
            rich(left + indent, top, width - indent, Font::Normal, colour)
        }
        markdown::Kind::Quote => {
            let height = rich(
                left + px(16),
                top,
                width - px(16),
                Font::Normal,
                draw.then_some(t.muted),
            );
            if draw {
                let bar = Rect {
                    left,
                    top,
                    right: left + px(3),
                    bottom: top + height,
                };
                c.fill(bar, px(1) as f32, t.accent);
            }
            height
        }
        markdown::Kind::Code => {
            let height = rich(left + px(10), 0, width - px(20), Font::Mono, None) + px(16);
            if draw {
                let area = Rect {
                    left,
                    top,
                    right: left + width,
                    bottom: top + height,
                };
                c.fill(area, px(5) as f32, t.hover);
                rich(
                    left + px(10),
                    top + px(8),
                    width - px(20),
                    Font::Mono,
                    colour,
                );
            }
            height
        }
        markdown::Kind::Line => {
            if draw {
                let line = Rect {
                    left,
                    top: top + px(4),
                    right: left + width,
                    bottom: top + px(4) + px(1).max(1),
                };
                c.fill(line, 0.0, t.active);
            }
            px(9)
        }
    }
}

/// A symbol for a file that has no picture yet.
pub fn symbol(entry: &Entry) -> &'static str {
    if entry.is_drive() {
        glyph::DRIVE
    } else if entry.is_folder() {
        glyph::FOLDER
    } else {
        glyph::FILE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_can_all_be_reached() {
        for width in [120, 276, 1100] {
            let area = Rect {
                left: 10,
                top: 20,
                right: 10 + width,
                bottom: 320,
            };
            let at = Controls::new(area, 96);
            let middle = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            for (part, r) in [
                (MediaPart::Screen, at.screen),
                (MediaPart::Play, at.play),
                (MediaPart::Track, at.track),
                (MediaPart::Mute, at.mute),
            ] {
                let (x, y) = middle(r);
                assert_eq!(at.at(x, y), Some(part), "{width}");
            }
            assert_eq!(at.at(0, 0), None);
            assert_eq!(at.along(at.track.left - 50), 0.0);
            assert_eq!(at.along(at.track.right + 50), 1.0);
        }
    }
}
