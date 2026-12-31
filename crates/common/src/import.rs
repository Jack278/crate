//! Understands how Windows remembers the taskbar and Start, so that Crate can
//! begin with what the user already had.

/// Split the taskbar's saved pins into shell item lists, in order. Each one is
/// a zero byte, a length and the list itself, and 0xFF ends them all. Only
/// lists that are well formed come back, so they are safe to hand to Windows.
pub fn taskbar_items(saved: &[u8]) -> Vec<&[u8]> {
    let mut items = Vec::new();
    let mut rest = saved;
    while let [0, a, b, c, d, tail @ ..] = rest {
        let length = u32::from_le_bytes([*a, *b, *c, *d]) as usize;
        let Some((item, after)) = tail.split_at_checked(length) else {
            break;
        };
        if is_item_list(item) {
            items.push(item);
        }
        rest = after;
    }
    items
}

/// Items that each start with their own size, up to one with size zero.
fn is_item_list(list: &[u8]) -> bool {
    let mut rest = list;
    while let [a, b, ..] = rest {
        match usize::from(u16::from_le_bytes([*a, *b])) {
            0 => return rest.len() < list.len(),
            1 => return false,
            size => match rest.get(size..) {
                Some(next) => rest = next,
                None => return false,
            },
        }
    }
    false
}

/// `{00112233-4455-6677-8899-AABBCCDDEEFF}` as the bytes Windows has in
/// memory, where the first three parts are turned around.
pub fn guid_bytes(text: &str) -> Option<[u8; 16]> {
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    let parts: Vec<&str> = inner.split('-').collect();
    if parts.iter().map(|p| p.len()).ne([8, 4, 4, 4, 12]) {
        return None;
    }
    let digits = parts.concat();
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = u128::from_str_radix(&digits, 16).ok()?.to_be_bytes();
    bytes[0..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    Some(bytes)
}

/// A path that may start with the id of a known folder: the id and the rest.
pub fn split_known_folder(path: &str) -> Option<(&str, &str)> {
    let end = path.find('}')? + 1;
    guid_bytes(&path[..end])?;
    Some((&path[..end], path[end..].trim_start_matches('\\')))
}

/// Put names in the order of a list of numbers. The others follow.
pub fn in_saved_order(names: Vec<String>, order: &[u8]) -> Vec<String> {
    let place: Vec<String> = order
        .chunks_exact(8)
        .filter_map(|b| b.try_into().ok())
        .map(|b| u64::from_le_bytes(b).to_string())
        .collect();
    let mut names = names;
    names.sort_by_key(|n| place.iter().position(|p| p == n).unwrap_or(usize::MAX));
    names
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartPin {
    /// A shortcut file. The path can hold variables such as `%APPDATA%`.
    Link(String),
    /// The id of an app.
    App(String),
}

/// Pins from the file that `Export-StartLayout` writes.
pub fn start_pins(json: &str) -> Vec<StartPin> {
    text_pairs(json)
        .into_iter()
        .filter_map(|(name, value)| match name.as_str() {
            "desktopAppLink" => Some(StartPin::Link(value)),
            "packagedAppId" | "desktopAppId" => Some(StartPin::App(value)),
            _ => None,
        })
        .collect()
}

/// Every `"name": "value"` in some JSON, however deep.
pub(crate) fn text_pairs(json: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut chars = json.chars().peekable();
    // The last text, and whether a colon came after it.
    let mut last: Option<(String, bool)> = None;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let text = json_text(&mut chars);
                last = match last.take() {
                    Some((name, true)) => {
                        pairs.push((name, text));
                        None
                    }
                    _ => Some((text, false)),
                };
            }
            ':' => {
                if let Some((_, colon)) = &mut last {
                    *colon = true;
                }
            }
            c if c.is_whitespace() => {}
            _ => last = None,
        }
    }
    pairs
}

/// The rest of a JSON text, after its opening quote.
fn json_text(chars: &mut impl Iterator<Item = char>) -> String {
    let mut units: Vec<u16> = Vec::new();
    while let Some(c) = chars.next() {
        let c = match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('b') => '\u{8}',
                Some('f') => '\u{c}',
                Some('u') => {
                    let digits: String = chars.by_ref().take(4).collect();
                    // Two of these can make up one character.
                    units.push(u16::from_str_radix(&digits, 16).unwrap_or(0xfffd));
                    continue;
                }
                Some(c) => c,
                None => break,
            },
            c => c,
        };
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    String::from_utf16_lossy(&units)
}

/// Replace `%NAME%` by what `value` says. Unknown names stay as they are.
pub fn expand(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest[1..]
            .find('%')
            .and_then(|end| Some((value(&rest[1..=end])?, end + 2)));
        let (part, used) = known.unwrap_or_else(|| ("%".into(), 1));
        out.push_str(&part);
        rest = &rest[used..];
    }
    out + rest
}

/// Drop repeats, and keep the first of each.
pub fn once(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for id in ids {
        if !seen.iter().any(|s| s.eq_ignore_ascii_case(&id)) {
            seen.push(id);
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(items: &[&[u8]]) -> Vec<u8> {
        let mut all = Vec::new();
        for item in items {
            all.push(0);
            all.extend((item.len() as u32).to_le_bytes());
            all.extend(*item);
        }
        all.push(0xff);
        all
    }

    #[test]
    fn taskbar_pins_are_split_and_checked() {
        let good: &[u8] = &[4, 0, 1, 2, 3, 0, 9, 0, 0];
        // Too long, no end, and nothing but an end.
        let bad: [&[u8]; 4] = [&[9, 0, 1, 0, 0], &[4, 0, 1, 2], &[0, 0], &[1, 0, 0, 0]];
        let all = saved(&[good, bad[0], bad[1], bad[2], bad[3], good]);
        assert_eq!(taskbar_items(&all), [good, good]);
        // Cut off anywhere, it must not panic or invent anything.
        for end in 0..all.len() {
            assert!(taskbar_items(&all[..end]).iter().all(|i| *i == good));
        }
        assert!(taskbar_items(&[0, 255, 255, 255, 255, 1]).is_empty());
    }

    #[test]
    fn guids_have_the_order_of_memory() {
        let bytes = guid_bytes("{00112233-4455-6677-8899-AABBCCDDEEFF}").unwrap();
        assert_eq!(bytes[..8], [0x33, 0x22, 0x11, 0, 0x55, 0x44, 0x77, 0x66]);
        assert_eq!(bytes[8..], [0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
        for bad in ["", "{}", "00112233-4455-6677-8899-AABBCCDDEEFF", "{é}"] {
            assert_eq!(guid_bytes(bad), None);
        }
        assert_eq!(guid_bytes("{+0112233-4455-6677-8899-AABBCCDDEEFF}"), None);
    }

    #[test]
    fn known_folders_are_told_from_plain_paths() {
        let id = "{6D809377-6AF0-444B-8957-A3773F02200E}";
        assert_eq!(
            split_known_folder(&format!(r"{id}\App\app.exe")),
            Some((id, r"App\app.exe"))
        );
        assert_eq!(split_known_folder(r"C:\App\app.exe"), None);
        assert_eq!(split_known_folder(r"C:\{odd}\app.exe"), None);
    }

    #[test]
    fn saved_order_comes_first() {
        let order: Vec<u8> = [30u64, 7, 99]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let names = ["1", "7", "2", "30"].map(String::from).to_vec();
        assert_eq!(in_saved_order(names, &order), ["30", "7", "1", "2"]);
    }

    #[test]
    fn start_pins_are_read_in_order() {
        let json = r#"{"pinnedList":[
            {"desktopAppLink":"%APPDATA%\\Menu\\Caf\u00e9 \ud83d\ude00 \"1\".lnk"},
            {"packagedAppId" : "Maker.App_x!App"}, {"tile": 3, "other":"x"},
            {"desktopAppId":"Maker.Tool"}], "packagedAppId": null}"#;
        assert_eq!(
            start_pins(json),
            [
                StartPin::Link("%APPDATA%\\Menu\\Café 😀 \"1\".lnk".into()),
                StartPin::App("Maker.App_x!App".into()),
                StartPin::App("Maker.Tool".into()),
            ]
        );
        for broken in ["", "{", r#"{"packagedAppId":"#, r#"["packagedAppId","x"]"#] {
            assert!(start_pins(broken).is_empty(), "{broken}");
        }
    }

    #[test]
    fn variables_are_filled_in() {
        let value = |name: &str| (name == "A").then(|| r"C:\x".to_string());
        assert_eq!(expand(r"%A%\b", value), r"C:\x\b");
        assert_eq!(expand(r"100% %B% %A%", value), r"100% %B% C:\x");
        assert_eq!(expand("%", value), "%");
    }

    #[test]
    fn repeats_are_dropped() {
        let ids = ["a", "B", "A", "b", "c"].map(String::from);
        assert_eq!(once(ids), ["a", "B", "c"]);
    }
}
