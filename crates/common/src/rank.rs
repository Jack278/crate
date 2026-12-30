//! Text matching shared by the launcher and the indexer.

/// Lower-case without changing the length in bytes, so that positions in the
/// folded text are also positions in the original.
pub fn fold_into(out: &mut Vec<u8>, name: &str) {
    if name.is_ascii() {
        out.extend(name.bytes().map(|b| b.to_ascii_lowercase()));
        return;
    }
    let mut buffer = [0u8; 4];
    for c in name.chars() {
        let mut lower = c.to_lowercase();
        let folded = match (lower.next(), lower.next()) {
            (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
            _ => c,
        };
        out.extend_from_slice(folded.encode_utf8(&mut buffer).as_bytes());
    }
}

pub fn fold(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    fold_into(&mut out, name);
    out
}

fn starts_word(text: &[u8], at: usize) -> bool {
    at == 0 || !(text[at - 1].is_ascii_alphanumeric() || text[at - 1] >= 0x80)
}

fn token_score(name: &[u8], token: &[u8]) -> Option<i32> {
    let mut best = None;
    for at in memchr::memmem::find_iter(name, token) {
        let score = if at == 0 && token.len() == name.len() {
            1_000
        } else if at == 0 {
            700
        } else if starts_word(name, at) {
            500
        } else {
            200
        };
        best = best.max(Some(score));
        if score >= 500 {
            break;
        }
    }
    best
}

/// Score a folded name against folded, space-separated tokens. `None` means no
/// match. Every token has to match. Shorter names win ties.
pub fn score(name: &[u8], tokens: &[&[u8]]) -> Option<i32> {
    let (first, rest) = tokens.split_first()?;
    let mut total = token_score(name, first)?;
    // "report.docx" is as good as exact for "report".
    if total == 700 && name[first.len()..].starts_with(b".") {
        total = 900;
    }
    for token in rest {
        total += token_score(name, token)? / 4;
    }
    Some(total - (name.len() as i32).min(100))
}

/// `score`, plus initials: "vsc" finds "Visual Studio Code".
pub fn score_title(title: &str, query: &str) -> Option<i32> {
    let name = fold(title);
    let query = fold(query);
    let tokens = tokens(&query);
    score(&name, &tokens).or_else(|| {
        let [token] = tokens[..] else { return None };
        let initials: Vec<u8> = (0..name.len())
            .filter(|&i| starts_word(&name, i) && name[i].is_ascii_alphanumeric())
            .map(|i| name[i])
            .collect();
        (token.len() >= 2 && initials.starts_with(token))
            .then_some(400 - name.len().min(100) as i32)
    })
}

pub fn tokens(folded: &[u8]) -> Vec<&[u8]> {
    folded
        .split(|&b| b == b' ')
        .filter(|t| !t.is_empty())
        .collect()
}

/// Places where people rarely look for their own files.
pub fn path_penalty(path: &str) -> i32 {
    let p = path.to_ascii_lowercase();
    let mut penalty = p.bytes().filter(|&b| b == b'\\').count() as i32 * 6;
    if p.contains(r"\$recycle.bin\") || p.contains(r"\system volume information\") {
        return 100_000;
    }
    for noisy in [
        r"\windows\",
        r"\winsxs\",
        r"\appdata\",
        r"\programdata\",
        r"\program files",
        r"\node_modules\",
        r"\.git\",
        r"\target\debug\",
        r"\target\release\",
    ] {
        if p.contains(noisy) {
            penalty += 250;
        }
    }
    penalty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn better_matches_score_higher() {
        let order = [
            "notes",
            "notes.txt",
            "notes archive",
            "my notes",
            "keynotes",
        ];
        let scores: Vec<i32> = order
            .iter()
            .map(|n| score_title(n, "notes").unwrap())
            .collect();
        assert!(scores.windows(2).all(|w| w[0] > w[1]), "{scores:?}");
    }

    #[test]
    fn initials_match_but_rank_below_real_words() {
        let initials = score_title("Visual Studio Code", "vsc").unwrap();
        assert!(initials < score_title("Studio Tools", "stu").unwrap());
        assert_eq!(score_title("Visual Studio Code", "vsx"), None);
    }

    #[test]
    fn every_word_must_match() {
        assert!(score_title("Budget 2026 final.xlsx", "budget final").is_some());
        assert!(score_title("Budget 2026.xlsx", "budget final").is_none());
        assert!(score_title("anything", "  ").is_none());
    }

    #[test]
    fn folding_keeps_byte_positions() {
        for s in ["Übung", "İstanbul", "ẞ", "plain", "日本語.TXT"] {
            assert_eq!(fold(s).len(), s.len(), "{s}");
        }
        assert_eq!(fold("ÜBUNG"), "übung".as_bytes());
    }

    #[test]
    fn system_folders_sink() {
        assert!(
            path_penalty(r"C:\Windows\System32\notes.txt") > path_penalty(r"C:\Users\j\notes.txt")
        );
        assert!(path_penalty(r"C:\$Recycle.Bin\S-1\notes.txt") > 10_000);
    }
}
