//! What the launcher and the indexer say to each other over the pipe.
//!
//! Both sides treat the other as untrusted: lengths are capped and anything
//! malformed is rejected whole.

use crate::index::Found;

pub const PIPE: &str = r"\\.\pipe\Crate.Indexer";
const VERSION: u8 = 1;
/// A request for a one-line description of the index, as plain text.
pub const STATUS: &[u8] = &[2];
pub const MAX_QUERY: usize = 512;
pub const MAX_RESULTS: usize = 50;
/// Room for a full page of long paths.
pub const MAX_REPLY: usize = 256 * 1024;

pub fn encode_query(query: &str, limit: usize) -> Vec<u8> {
    let mut end = query.len().min(MAX_QUERY);
    while !query.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = vec![VERSION, limit.min(MAX_RESULTS) as u8];
    out.extend_from_slice(&query.as_bytes()[..end]);
    out
}

pub fn decode_query(bytes: &[u8]) -> Option<(&str, usize)> {
    let [VERSION, limit, query @ ..] = bytes else {
        return None;
    };
    if query.len() > MAX_QUERY {
        return None;
    }
    let limit = usize::from(*limit).clamp(1, MAX_RESULTS);
    Some((std::str::from_utf8(query).ok()?, limit))
}

/// `ready` is false while the first scan is still running.
pub fn encode_reply(ready: bool, found: &[Found]) -> Vec<u8> {
    let mut out = vec![VERSION, u8::from(ready)];
    for f in found.iter().take(MAX_RESULTS) {
        let path = f.path.as_bytes();
        if out.len() + path.len() + 7 > MAX_REPLY || path.len() > usize::from(u16::MAX) {
            break;
        }
        out.push(u8::from(f.directory));
        out.extend(f.score.to_le_bytes());
        out.extend((path.len() as u16).to_le_bytes());
        out.extend_from_slice(path);
    }
    out
}

pub fn decode_reply(bytes: &[u8]) -> Option<(bool, Vec<Found>)> {
    let [VERSION, ready, rest @ ..] = bytes else {
        return None;
    };
    let mut rest = rest;
    let mut found = Vec::new();
    while !rest.is_empty() {
        let (head, tail) = rest.split_at_checked(7)?;
        let len = usize::from(u16::from_le_bytes([head[5], head[6]]));
        let (path, tail) = tail.split_at_checked(len)?;
        found.push(Found {
            directory: head[0] != 0,
            score: i32::from_le_bytes(head[1..5].try_into().ok()?),
            path: std::str::from_utf8(path).ok()?.to_string(),
        });
        rest = tail;
    }
    Some((*ready != 0, found))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_round_trip() {
        assert_eq!(
            decode_query(&encode_query("héllo", 20)),
            Some(("héllo", 20))
        );
        let long = "é".repeat(MAX_QUERY);
        let sent = encode_query(&long, 999);
        let (q, limit) = decode_query(&sent).unwrap();
        assert!(q.len() <= MAX_QUERY && limit == MAX_RESULTS);
    }

    #[test]
    fn replies_round_trip() {
        let found = vec![
            Found {
                path: r"C:\a".into(),
                directory: true,
                score: -5,
            },
            Found {
                path: r"C:\ü.txt".into(),
                directory: false,
                score: 900,
            },
        ];
        assert_eq!(
            decode_reply(&encode_reply(true, &found)),
            Some((true, found))
        );
        assert_eq!(
            decode_reply(&encode_reply(false, &[])),
            Some((false, vec![]))
        );
    }

    #[test]
    fn damaged_messages_are_rejected() {
        let good = encode_reply(
            true,
            &[Found {
                path: r"C:\abc".into(),
                directory: false,
                score: 1,
            }],
        );
        for len in (0..good.len()).filter(|&l| l != 2) {
            assert_eq!(decode_reply(&good[..len]), None, "length {len}");
        }
        assert_eq!(decode_query(&[9, 1, b'a']), None);
        assert_eq!(decode_query(&[VERSION, 1, 0xff]), None);
        assert_eq!(decode_query(&[]), None);
    }
}
