//! Tray icon messages.
//!
//! UNDOCUMENTED: `Shell_NotifyIcon` finds the window with class
//! `Shell_TrayWnd` and sends it `WM_COPYDATA` with `dwData == 1`. The payload
//! is a signature, the `NIM_*` command and a `NOTIFYICONDATAW` in which every
//! handle is 32 bits wide, whatever the sender's bitness. Microsoft can change
//! this in any update, so the parser accepts nothing it does not recognise and
//! `crate-probe tray` checks the real thing end to end.

pub const COPYDATA_TRAY: usize = 1;
const SIGNATURE: u32 = 0x3475_3423;

const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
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
const OFF_GUID: usize = OFF_VERSION + 4 + 64 * 2 + 4;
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
    pub hidden: Option<bool>,
    pub version: u32,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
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
    let tip = has(NIF_TIP).then(|| {
        let units: Vec<u16> = data[OFF_TIP..OFF_STATE]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    });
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
        hidden,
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

    pub fn visible(&self) -> impl Iterator<Item = &TrayIcon> {
        self.icons.iter().filter(|i| !i.hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn icons_of_dead_windows_are_dropped() {
        let mut t = TrayModel::default();
        t.apply(parse(&payload(0, 1, 1, ALL, "a")).unwrap());
        t.apply(parse(&payload(0, 2, 1, ALL, "b")).unwrap());
        assert!(t.retain_owners(|h| h == 2));
        assert!(!t.retain_owners(|h| h == 2));
        assert_eq!(t.visible().next().unwrap().hwnd, 2);
    }
}
