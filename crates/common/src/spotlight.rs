//! Windows Spotlight: a new picture on the desktop every day.
//!
//! Explorer changes the picture and has new ones downloaded, so without it
//! Crate does both. What Windows has saved is only read, never changed.

use crate::import::text_pairs;

/// Where Windows itself gets four pictures for the desktop. It is the same
/// for everybody: the address says nothing about the user or the computer.
pub const FEED: &str = "https://fd.api.iris.microsoft.com/v4/api/selection\
    ?placement=88000820&bcnt=4&country=US&locale=en-US&fmt=json";

/// `BackgroundType` when Spotlight is chosen in Windows settings.
const SPOTLIGHT: u32 = 3;

/// Whether Windows is set to Spotlight. The path is checked too, because a
/// program that sets a wallpaper may leave the type as it was.
pub fn is_on(background_type: Option<u32>, wallpaper: &str) -> bool {
    let path = wallpaper.to_ascii_lowercase();
    let folders = [r"\irisservice\", r"\web\wallpaper\spotlight\"];
    background_type == Some(SPOTLIGHT) && folders.iter().any(|f| path.contains(f))
}

/// A picture that the feed offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub address: String,
    /// The page about the picture, or nothing.
    pub link: String,
    /// What the picture shows, such as the name of a place.
    pub title: String,
}

impl Offer {
    /// What to call the file. `None` if the address does not end in a plain
    /// name of a JPEG, so that the feed can never choose another folder.
    pub fn file_name(&self) -> Option<&str> {
        let name = self.address.rsplit('/').next()?;
        let stem = name.strip_suffix(".jpg")?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        (!stem.is_empty() && stem.len() <= 200 && stem.chars().all(plain)).then_some(name)
    }
}

/// The pictures in an answer of the feed. Skips what it does not understand.
pub fn offers(feed: &str) -> Vec<Offer> {
    text_pairs(feed)
        .into_iter()
        // Each item is JSON of its own, saved as a text.
        .filter(|(name, _)| name == "item")
        .filter_map(|(_, item)| {
            let wide = &item[item.find("\"landscapeImage\"")?..];
            let find = |json: &str, wanted: &str| {
                let mut pairs = text_pairs(json).into_iter();
                pairs.find(|(name, _)| name == wanted).map(|(_, v)| v)
            };
            let address = find(wide, "asset").filter(|a| is_web(a))?;
            let link = find(&item, "ctaUri").unwrap_or_default();
            // Without this it would open in Edge, whatever the user chose.
            let link = link.strip_prefix("microsoft-edge:").unwrap_or(&link);
            // The place comes first, then whose picture it is.
            let about = find(&item, "iconHoverText").unwrap_or_default();
            Some(Offer {
                address,
                title: about.lines().next().unwrap_or("").trim().to_string(),
                link: if is_web(link) { link } else { "" }.to_string(),
            })
        })
        .collect()
}

fn is_web(address: &str) -> bool {
    let bad = |c: char| c.is_whitespace() || c.is_control() || c == '"';
    address.starts_with("https://") && !address.contains(bad)
}

/// A downloaded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub path: String,
    /// The page about the picture, or nothing.
    pub link: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    /// The wallpaper that Windows has saved. If it changes, Windows or the
    /// user has chosen another one, which then wins.
    windows: String,
    /// The day of the last change, counted from 1601.
    day: i64,
    /// The newest set. If it is empty, the wallpaper that Windows has saved is
    /// on the desktop.
    pub pictures: Vec<Picture>,
    /// Which of them is on the desktop.
    pub chosen: usize,
}

impl State {
    pub fn from_lines(lines: &[String]) -> Self {
        let mut s = Self::default();
        for (name, value) in lines.iter().filter_map(|l| l.split_once('=')) {
            match name {
                "windows" => s.windows = value.to_string(),
                "day" => s.day = value.parse().unwrap_or(0),
                "chosen" => s.chosen = value.parse().unwrap_or(0),
                "picture" => {
                    // Only the title, which is last, can contain a tab.
                    let mut parts = value.splitn(3, '\t').map(str::to_string);
                    let mut part = || parts.next().unwrap_or_default();
                    s.pictures.push(Picture {
                        path: part(),
                        link: part(),
                        title: part(),
                    });
                }
                _ => {}
            }
        }
        s
    }

    pub fn to_lines(&self) -> Vec<String> {
        let pictures = self.pictures.iter();
        [
            format!("windows={}", self.windows),
            format!("day={}", self.day),
            format!("chosen={}", self.chosen),
        ]
        .into_iter()
        .chain(pictures.map(|p| format!("picture={}\t{}\t{}", p.path, p.link, p.title)))
        .collect()
    }

    /// Compare with the wallpaper that Windows has saved now. Returns whether
    /// it is another one. The first time ever, a new picture is due at once,
    /// because nobody knows how old the one of Windows is.
    pub fn follow(&mut self, windows: &str, today: i64) -> bool {
        if self.windows == windows {
            return false;
        }
        let first = self.windows.is_empty();
        *self = Self {
            windows: windows.to_string(),
            day: if first { 0 } else { today },
            ..Self::default()
        };
        true
    }

    pub fn is_due(&self, today: i64) -> bool {
        self.day != today
    }

    /// Whether pictures have to be downloaded before the next change.
    pub fn is_last(&self) -> bool {
        self.chosen + 1 >= self.pictures.len()
    }

    /// Go to the next picture. `new` are used if there is none left.
    pub fn advance(&mut self, new: Vec<Picture>, today: i64) {
        if self.is_last() {
            self.pictures = new;
            self.chosen = 0;
        } else {
            self.chosen += 1;
        }
        self.day = today;
    }

    /// Put one of the pictures on the desktop. It stays for the day. Returns
    /// false if the picture is not one of the set any more.
    pub fn choose(&mut self, path: &str, today: i64) -> bool {
        let Some(at) = self.pictures.iter().position(|p| p.path == path) else {
            return false;
        };
        self.chosen = at;
        self.day = today;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: &str = r"C:\Users\A\Packages\X\LocalCache\Microsoft\IrisService\1\2.jpg";

    fn picture(name: &str) -> Picture {
        Picture {
            path: format!(r"C:\{name}.jpg"),
            link: "https://www.bing.com/a?b=c|d".into(),
            title: "Here, there = everywhere".into(),
        }
    }

    #[test]
    fn only_spotlight_counts() {
        assert!(is_on(Some(3), WINDOWS));
        assert!(is_on(
            Some(3),
            r"C:\Windows\Web\Wallpaper\Spotlight\img50.jpg"
        ));
        assert!(!is_on(Some(0), WINDOWS));
        assert!(!is_on(None, WINDOWS));
        assert!(!is_on(Some(3), r"C:\Users\A\Pictures\cat.jpg"));
    }

    #[test]
    fn reads_the_feed() {
        let feed = r#"{"batchrsp":{"ver":"1.0","items":[
            {"item":"{\"ad\":{\"portraitImage\":{\"asset\":\"https://x.y/tall.jpg\"},\"landscapeImage\":{\"asset\":\"https://x.y/s/wide_1.jpg\"},\"iconHoverText\":\"A \\\"b\\\"\\r\\n(c) Me\",\"ctaUri\":\"microsoft-edge:https://www.bing.com/spotlight?q=1\"}}"},
            {"item":"{\"ad\":{\"landscapeImage\":{\"asset\":\"http://x.y/plain.jpg\"}}}"},
            {"item":"{\"ad\":{\"landscapeImage\":{\"asset\":\"https://x.y/2.jpg\"},\"ctaUri\":\"calc.exe\"}}"},
            {"item":"nonsense"}]}}"#;
        let found = offers(feed);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].address, "https://x.y/s/wide_1.jpg");
        assert_eq!(found[0].file_name(), Some("wide_1.jpg"));
        assert_eq!(found[0].title, "A \"b\"");
        assert_eq!(found[0].link, "https://www.bing.com/spotlight?q=1");
        assert_eq!(found[1].link, "");
        // Cut off anywhere, it must not panic.
        for end in 0..feed.len() {
            offers(&feed[..end]);
        }
    }

    #[test]
    fn file_names_stay_in_their_folder() {
        for bad in ["https://x/..\\a.jpg", "https://x/a.exe", "https://x/.jpg"] {
            let offer = Offer {
                address: bad.into(),
                link: String::new(),
                title: String::new(),
            };
            assert_eq!(offer.file_name(), None, "{bad}");
        }
    }

    #[test]
    fn one_picture_a_day() {
        let mut s = State::default();
        assert!(s.follow(WINDOWS, 10) && s.is_due(10) && s.is_last());
        s.advance(vec![picture("a"), picture("b")], 10);
        assert!(!s.follow(WINDOWS, 10) && !s.is_due(10));
        assert_eq!(State::from_lines(&s.to_lines()), s);
        assert!(s.is_due(11) && !s.is_last());
        s.advance(Vec::new(), 11);
        assert_eq!((s.pictures.len(), s.chosen), (2, 1));
        assert!(s.is_last());
        s.advance(vec![picture("c")], 12);
        assert_eq!((&s.pictures[..], s.chosen), (&[picture("c")][..], 0));
    }

    #[test]
    fn a_chosen_picture_stays_for_the_day() {
        let mut s = State::default();
        s.follow(WINDOWS, 10);
        s.advance(["a", "b", "c", "d"].map(picture).into(), 10);
        assert!(s.choose(r"C:\c.jpg", 11) && !s.is_due(11));
        assert_eq!(State::from_lines(&s.to_lines()).chosen, 2);
        s.advance(Vec::new(), 12);
        assert_eq!(s.chosen, 3);
        assert!(!s.choose(r"C:\gone.jpg", 13) && s.is_due(13));
    }

    #[test]
    fn a_choice_made_in_windows_wins() {
        let mut s = State::default();
        s.follow(WINDOWS, 10);
        s.advance(vec![picture("a")], 10);
        assert!(s.follow(r"C:\IrisService\3.jpg", 12));
        assert!(s.pictures.is_empty() && !s.is_due(12) && s.is_due(13));
    }
}
