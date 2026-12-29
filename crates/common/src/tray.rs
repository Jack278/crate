//! Tray icon messages.
//!
//! UNDOCUMENTED: `Shell_NotifyIcon` finds the window with class
//! `Shell_TrayWnd` and sends it `WM_COPYDATA` with `dwData == 1`. The payload
//! is a signature, the `NIM_*` command and a `NOTIFYICONDATAW` in which every
//! handle is 32 bits wide, whatever the sender's bitness. Microsoft can change
//! this in any update, so the parser accepts nothing it does not recognise and
//! `crate-probe tray` checks the real thing end to end.

pub const COPYDATA_TRAY: usize = 1;
/// The same, for `Shell_NotifyIconGetRect`.
pub const COPYDATA_WHERE: usize = 3;
const SIGNATURE: u32 = 0x3475_3423;

const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_INFO: u32 = 0x10;
const NIF_GUID: u32 = 0x20;
const NIF_SHOWTIP: u32 = 0x80;
const NIS_HIDDEN: u32 = 0x01;

// Byte offsets into the NOTIFYICONDATAW part of the payload.
const OFF_HWND: usize = 4;
const OFF_ID: usize = 8;
const OFF_FLAGS: usize = 12;
const OFF_CALLBACK: usize = 16;
const OFF_ICON: usize = 20;
const OFF_TIP: usize = 24;
const TIP_CHARS: usize = 128;
const OFF_STATE: usize = OFF_TIP + TIP_CHARS * 2;
const OFF_STATE_MASK: usize = OFF_STATE + 4;
const OFF_INFO: usize = OFF_STATE_MASK + 4;
const OFF_VERSION: usize = OFF_INFO + 256 * 2;
const OFF_INFO_TITLE: usize = OFF_VERSION + 4;
const OFF_GUID: usize = OFF_INFO_TITLE + 64 * 2 + 4;
const MIN_LEN: usize = OFF_GUID + 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Add,
    Modify,
    Delete,
    SetFocus,
    SetVersion,
}

/// Windows identifies an icon by GUID if it has one, else by window and id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKey {
    Window { hwnd: u32, id: u32 },
    Guid([u8; 16]),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMessage {
    pub command: Command,
    pub key: IconKey,
    pub hwnd: u32,
    pub id: u32,
    pub callback: Option<u32>,
    pub icon: Option<u32>,
    pub tip: Option<String>,
    /// The app wants the ordinary tip as well as its own pop-up.
    pub show_tip: bool,
    pub hidden: Option<bool>,
    /// The title and text of a balloon, which Crate shows as a notification.
    pub balloon: Option<(String, String)>,
    pub version: u32,
}

fn text_at(data: &[u8], from: usize, to: usize) -> String {
    let units: Vec<u16> = data[from..to]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

/// Windows asks where an icon is in two halves. The second is a size, not a
/// corner: a test with `Shell_NotifyIconGetRect` on Windows 11 showed that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    TopLeft,
    Size,
}

/// Parse the question behind `Shell_NotifyIconGetRect`: where is my icon?
pub fn parse_where(payload: &[u8]) -> Option<(IconKey, Part)> {
    let part = match u32_at(payload, 4)? {
        1 => Part::TopLeft,
        2 => Part::Size,
        _ => return None,
    };
    let guid: [u8; 16] = payload.get(24..40)?.try_into().ok()?;
    let key = if guid == [0; 16] {
        IconKey::Window {
            hwnd: u32_at(payload, 16)?,
            id: u32_at(payload, 20)?,
        }
    } else {
        IconKey::Guid(guid)
    };
    (u32_at(payload, 0)? == SIGNATURE).then_some((key, part))
}

/// The answer to that question: two signed 16-bit numbers in one.
pub fn pack_point(x: i32, y: i32) -> isize {
    (((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)) as isize
}

/// Parse a `WM_COPYDATA` payload. `None` means "not something we understand".
pub fn parse(payload: &[u8]) -> Option<TrayMessage> {
    if u32_at(payload, 0)? != SIGNATURE {
        return None;
    }
    let command = match u32_at(payload, 4)? {
        0 => Command::Add,
        1 => Command::Modify,
        2 => Command::Delete,
        3 => Command::SetFocus,
        4 => Command::SetVersion,
        _ => return None,
    };
    let data = payload.get(8..)?;
    if data.len() < MIN_LEN {
        return None;
    }
    let hwnd = u32_at(data, OFF_HWND)?;
    let id = u32_at(data, OFF_ID)?;
    let flags = u32_at(data, OFF_FLAGS)?;
    let has = |flag: u32| flags & flag != 0;

    let key = if has(NIF_GUID) {
        IconKey::Guid(data[OFF_GUID..OFF_GUID + 16].try_into().ok()?)
    } else {
        IconKey::Window { hwnd, id }
    };
    let tip = has(NIF_TIP).then(|| text_at(data, OFF_TIP, OFF_STATE));
    let balloon = has(NIF_INFO)
        .then(|| {
            (
                text_at(data, OFF_INFO_TITLE, OFF_GUID - 4),
                text_at(data, OFF_INFO, OFF_VERSION),
            )
        })
        // An empty text is how an app takes its balloon down again.
        .filter(|(_, text)| !text.is_empty());
    let hidden = if has(NIF_STATE) && u32_at(data, OFF_STATE_MASK)? & NIS_HIDDEN != 0 {
        Some(u32_at(data, OFF_STATE)? & NIS_HIDDEN != 0)
    } else {
        None
    };
    Some(TrayMessage {
        command,
        key,
        hwnd,
        id,
        callback: has(NIF_MESSAGE)
            .then(|| u32_at(data, OFF_CALLBACK))
            .flatten(),
        icon: has(NIF_ICON).then(|| u32_at(data, OFF_ICON)).flatten(),
        tip,
        show_tip: has(NIF_SHOWTIP),
        hidden,
        balloon,
        version: u32_at(data, OFF_VERSION)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayIcon {
    pub key: IconKey,
    pub hwnd: u32,
    pub id: u32,
    pub callback: u32,
    pub icon: u32,
    pub tip: String,
    pub show_tip: bool,
    pub hidden: bool,
    pub version: u32,
}

/// The icons applications have registered, in the order they arrived.
#[derive(Debug, Default)]
pub struct TrayModel {
    icons: Vec<TrayIcon>,
}

impl TrayModel {
    /// Apply a message. The result is what `Shell_NotifyIcon` reports back.
    pub fn apply(&mut self, m: TrayMessage) -> bool {
        let at = self.icons.iter().position(|i| i.key == m.key);
        match (m.command, at) {
            (Command::Add, None) => {
                self.icons.push(TrayIcon {
                    key: m.key,
                    hwnd: m.hwnd,
                    id: m.id,
                    callback: m.callback.unwrap_or(0),
                    icon: m.icon.unwrap_or(0),
                    tip: m.tip.unwrap_or_default(),
                    show_tip: m.show_tip,
                    hidden: m.hidden.unwrap_or(false),
                    version: 0,
                });
                true
            }
            (Command::Modify, Some(i)) => {
                let icon = &mut self.icons[i];
                if let Some(v) = m.callback {
                    icon.callback = v;
                }
                if let Some(v) = m.icon {
                    icon.icon = v;
                }
                if let Some(v) = m.tip {
                    icon.tip = v;
                    icon.show_tip = m.show_tip;
                }
                if let Some(v) = m.hidden {
                    icon.hidden = v;
                }
                true
            }
            (Command::Delete, Some(i)) => {
                self.icons.remove(i);
                true
            }
            (Command::SetVersion, Some(i)) => {
                self.icons[i].version = m.version;
                true
            }
            (Command::SetFocus, Some(_)) => true,
            _ => false,
        }
    }

    /// Drop icons whose owner has gone without saying goodbye.
    pub fn retain_owners(&mut self, alive: impl Fn(u32) -> bool) -> bool {
        let before = self.icons.len();
        self.icons.retain(|i| alive(i.hwnd));
        self.icons.len() != before
    }

    pub fn contains(&self, key: &IconKey) -> bool {
        self.icons.iter().any(|i| i.key == *key)
    }

    pub fn visible(&self) -> impl Iterator<Item = &TrayIcon> {
        self.icons.iter().filter(|i| !i.hidden)
    }
}

impl TrayIcon {
    /// Apps that asked for version 4 draw their own pop-up, unless they say
    /// that they want the ordinary tip too.
    pub fn own_popup(&self) -> bool {
        self.version >= 4 && !self.show_tip
    }
}

/// What the user did to an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Left,
    Double,
    Right,
}

/// The callback messages an app expects, as (wParam, lParam) pairs. `x` and
/// `y` are screen coordinates. The format depends on the version the app asked
/// for with `NIM_SETVERSION`, as documented for `Shell_NotifyIcon`.
pub fn click_messages(icon: &TrayIcon, click: Click, x: i32, y: i32) -> Vec<(usize, isize)> {
    const WM_CONTEXTMENU: u32 = 0x007B;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONDOWN: u32 = 0x0204;
    const WM_RBUTTONUP: u32 = 0x0205;
    const NIN_SELECT: u32 = 0x0400;

    let mut events = match click {
        Click::Left => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        Click::Double => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Click::Right => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
    };
    if icon.version >= 3 {
        match click {
            Click::Left => events.push(NIN_SELECT),
            Click::Right => events.push(WM_CONTEXTMENU),
            Click::Double => {}
        }
    }
    encode(icon, &events, x, y)
}

/// The messages for the mouse resting on an icon, or leaving it again.
pub fn hover_messages(icon: &TrayIcon, over: bool, x: i32, y: i32) -> Vec<(usize, isize)> {
    const WM_MOUSEMOVE: u32 = 0x0200;
    const NIN_POPUPOPEN: u32 = 0x0406;
    const NIN_POPUPCLOSE: u32 = 0x0407;
    let events: &[u32] = match (icon.version >= 4, over) {
        (true, true) => &[WM_MOUSEMOVE, NIN_POPUPOPEN],
        (true, false) => &[NIN_POPUPCLOSE],
        // Older apps refresh their tip when the mouse moves.
        (false, true) => &[WM_MOUSEMOVE],
        (false, false) => &[],
    };
    encode(icon, events, x, y)
}

fn encode(icon: &TrayIcon, events: &[u32], x: i32, y: i32) -> Vec<(usize, isize)> {
    events
        .iter()
        .map(|&event| {
            if icon.version >= 4 {
                let at = (x as u16 as usize) | ((y as u16 as usize) << 16);
                (at, ((event & 0xffff) | (icon.id << 16)) as i32 as isize)
            } else {
                (icon.id as usize, event as isize)
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Visible,
    Overflow,
}

/// How an icon that has a GUID is remembered. The bytes are as in memory.
pub fn guid_id(guid: &[u8; 16]) -> String {
    guid.iter().map(|b| format!("{b:02x}")).collect()
}

/// How any other icon is remembered: its program, and its number there.
pub fn window_id(program: &str, number: u32) -> String {
    format!("{program}|{number}")
}

fn has(list: &[String], id: &str) -> bool {
    list.iter().any(|i| i.eq_ignore_ascii_case(id))
}

/// Which icons are on the bar and which are tucked away. Identities are kept
/// for apps that are not running, so the layout survives restarts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TrayOrder {
    visible: Vec<String>,
    overflow: Vec<String>,
}

impl TrayOrder {
    pub fn from_lines(lines: &[String]) -> Self {
        let pick = |mark: char| {
            lines
                .iter()
                .filter_map(|l| l.strip_prefix(mark).map(str::to_string))
                .collect()
        };
        Self {
            visible: pick('+'),
            overflow: pick('-'),
        }
    }

    pub fn to_lines(&self) -> Vec<String> {
        let mark = |mark: char, list: &[String]| -> Vec<String> {
            list.iter().map(|i| format!("{mark}{i}")).collect()
        };
        [mark('+', &self.visible), mark('-', &self.overflow)].concat()
    }

    fn list(&mut self, area: Area) -> &mut Vec<String> {
        match area {
            Area::Visible => &mut self.visible,
            Area::Overflow => &mut self.overflow,
        }
    }

    /// Positions in `running` for the bar and for the overflow, in order.
    /// Icons never seen before join the end of the bar.
    pub fn split(&mut self, running: &[String]) -> (Vec<usize>, Vec<usize>) {
        for id in running {
            if !has(&self.visible, id) && !has(&self.overflow, id) {
                self.visible.push(id.clone());
            }
        }
        let pick = |list: &[String]| {
            list.iter()
                .filter_map(|id| running.iter().position(|r| r.eq_ignore_ascii_case(id)))
                .collect()
        };
        (pick(&self.visible), pick(&self.overflow))
    }

    /// Move an icon so that it sits before `before`, or last if `None`.
    pub fn place(&mut self, id: &str, area: Area, before: Option<&str>) {
        if before.is_some_and(|b| b.eq_ignore_ascii_case(id)) {
            return;
        }
        self.visible.retain(|i| !i.eq_ignore_ascii_case(id));
        self.overflow.retain(|i| !i.eq_ignore_ascii_case(id));
        let list = self.list(area);
        let at = before
            .and_then(|b| list.iter().position(|i| i.eq_ignore_ascii_case(b)))
            .unwrap_or(list.len());
        list.insert(at, id.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_where_an_icon_is() {
        let mut p = vec![0u8; 40];
        p[0..4].copy_from_slice(&SIGNATURE.to_le_bytes());
        p[4] = 2;
        p[16] = 7;
        p[20] = 9;
        let key = IconKey::Window { hwnd: 7, id: 9 };
        assert_eq!(parse_where(&p), Some((key, Part::Size)));
        p[24] = 1;
        assert!(matches!(parse_where(&p), Some((IconKey::Guid(_), _))));
        assert_eq!(parse_where(&p[..30]), None);
        p[4] = 9;
        assert_eq!(parse_where(&p), None);
        assert_eq!(pack_point(-2, 1), 0x1_fffe);
    }

    fn payload(command: u32, hwnd: u32, id: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut data = vec![0u8; MIN_LEN + 4];
        let mut put = |at: usize, v: u32| data[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(OFF_HWND, hwnd);
        put(OFF_ID, id);
        put(OFF_FLAGS, flags);
        put(OFF_CALLBACK, 0x8001);
        put(OFF_ICON, 77);
        put(OFF_VERSION, 4);
        for (i, u) in tip.encode_utf16().take(TIP_CHARS).enumerate() {
            data[OFF_TIP + i * 2..OFF_TIP + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        let mut out = SIGNATURE.to_le_bytes().to_vec();
        out.extend(command.to_le_bytes());
        out.extend(data);
        out
    }

    const ALL: u32 = NIF_MESSAGE | NIF_ICON | NIF_TIP;

    #[test]
    fn offsets_match_the_documented_structure_size() {
        // NOTIFYICONDATAW is 956 bytes for a 32-bit process.
        assert_eq!(MIN_LEN + 4, 956);
    }

    #[test]
    fn parses_an_add() {
        let m = parse(&payload(0, 10, 1, ALL, "Volume: 40%")).unwrap();
        assert_eq!(m.command, Command::Add);
        assert_eq!(m.key, IconKey::Window { hwnd: 10, id: 1 });
        assert_eq!((m.callback, m.icon), (Some(0x8001), Some(77)));
        assert_eq!(m.tip.as_deref(), Some("Volume: 40%"));
    }

    #[test]
    fn a_full_length_tip_without_a_terminator_is_safe() {
        let m = parse(&payload(0, 1, 1, ALL, &"x".repeat(200))).unwrap();
        assert_eq!(m.tip.unwrap().len(), TIP_CHARS);
    }

    #[test]
    fn rejects_bad_and_truncated_payloads() {
        let good = payload(0, 1, 1, ALL, "a");
        for len in 0..(8 + MIN_LEN) {
            assert!(parse(&good[..len]).is_none(), "length {len}");
        }
        let mut wrong_signature = good.clone();
        wrong_signature[0] ^= 0xff;
        assert!(parse(&wrong_signature).is_none());
        assert!(parse(&payload(9, 1, 1, ALL, "a")).is_none());
    }

    #[test]
    fn model_adds_modifies_and_deletes() {
        let mut t = TrayModel::default();
        let send =
            |t: &mut TrayModel, c, tip: &str| t.apply(parse(&payload(c, 1, 1, ALL, tip)).unwrap());
        assert!(!send(&mut t, 1, "too early"));
        assert!(send(&mut t, 0, "one"));
        assert!(!send(&mut t, 0, "duplicate"));
        assert!(send(&mut t, 1, "two"));
        assert!(send(&mut t, 4, ""));
        let icon = t.visible().next().unwrap();
        assert_eq!((icon.tip.as_str(), icon.version), ("two", 4));
        assert!(send(&mut t, 2, ""));
        assert_eq!(t.visible().count(), 0);
    }

    #[test]
    fn balloons_are_read_and_cancelled() {
        let mut p = payload(1, 1, 1, NIF_INFO, "");
        for (i, u) in "Low battery".encode_utf16().enumerate() {
            p[8 + OFF_INFO + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        for (i, u) in "Power".encode_utf16().enumerate() {
            p[8 + OFF_INFO_TITLE + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        let m = parse(&p).unwrap();
        assert_eq!(m.balloon, Some(("Power".into(), "Low battery".into())));
        assert_eq!(
            parse(&payload(1, 1, 1, NIF_INFO, "")).unwrap().balloon,
            None
        );
    }

    #[test]
    fn clicks_use_the_format_the_app_asked_for() {
        let mut t = TrayModel::default();
        t.apply(parse(&payload(0, 1, 7, ALL, "a")).unwrap());
        let mut icon = t.visible().next().unwrap().clone();
        assert_eq!(
            click_messages(&icon, Click::Right, 1, 2),
            [(7, 0x204), (7, 0x205)]
        );
        icon.version = 4;
        let m = click_messages(&icon, Click::Right, -1, 2);
        assert_eq!(m.last(), Some(&(0x0002_ffff, 0x0007_007b)));
    }

    #[test]
    fn resting_on_an_icon_uses_its_own_popup_or_the_tip() {
        let mut t = TrayModel::default();
        t.apply(parse(&payload(0, 1, 7, ALL, "a")).unwrap());
        let mut icon = t.visible().next().unwrap().clone();
        assert!(!icon.own_popup());
        assert_eq!(hover_messages(&icon, true, 1, 2), [(7, 0x200)]);
        assert!(hover_messages(&icon, false, 1, 2).is_empty());
        icon.version = 4;
        assert!(icon.own_popup());
        let open = hover_messages(&icon, true, 1, 2);
        assert_eq!(open.last(), Some(&(0x0002_0001, 0x0007_0406)));
        t.apply(parse(&payload(1, 1, 7, NIF_TIP | NIF_SHOWTIP, "b")).unwrap());
        assert!(t.visible().next().unwrap().show_tip);
    }

    #[test]
    fn tray_layout_survives_a_restart() {
        let ids = |s: &[&str]| -> Vec<String> { s.iter().map(|s| s.to_string()).collect() };
        let mut o = TrayOrder::default();
        o.split(&ids(&["a", "b", "c"]));
        o.place("a", Area::Overflow, None);
        o.place("c", Area::Visible, Some("b"));
        o.place("b", Area::Visible, Some("b"));
        let mut o = TrayOrder::from_lines(&o.to_lines());
        // "a" is not running at first, and "d" is new.
        assert_eq!(o.split(&ids(&["b", "c", "d"])), (vec![1, 0, 2], vec![]));
        assert_eq!(o.split(&ids(&["a", "b"])), (vec![1], vec![0]));
    }

    #[test]
    fn icons_of_dead_windows_are_dropped() {
        let mut t = TrayModel::default();
        t.apply(parse(&payload(0, 1, 1, ALL, "a")).unwrap());
        t.apply(parse(&payload(0, 2, 1, ALL, "b")).unwrap());
        assert!(t.retain_owners(|h| h == 2));
        assert!(!t.retain_owners(|h| h == 2));
        assert_eq!(t.visible().next().unwrap().hwnd, 2);
    }
}
