//! Enough Markdown for a preview: headings, lists, quotes, code, tables as
//! they were typed, and the usual styles inside a line.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Code,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Heading(u8),
    Paragraph,
    /// How deep, and what goes in front.
    Item(usize, String),
    Quote,
    Code,
    Line,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub text: String,
    /// Ranges count UTF-16 units, as the text drawing does.
    pub styles: Vec<(Range<usize>, Style)>,
}

pub fn parse(source: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut lines = source.lines().peekable();
    // Skip the settings that some tools keep at the top.
    if lines.peek().is_some_and(|l| l.trim_end() == "---") {
        let mut rest = lines.clone();
        rest.next();
        if rest.by_ref().take(100).any(|l| l.trim_end() == "---") {
            lines = rest;
        }
    }
    let mut open = false;
    while let Some(line) = lines.next() {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| text.starts_with(f)) {
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim_start().starts_with(fence) {
                    break;
                }
                code.push(line);
            }
            blocks.push(plain(Kind::Code, code.join("\n")));
            open = false;
            continue;
        }
        if text.is_empty() {
            open = false;
            continue;
        }
        let bare: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let ruled = bare.len() >= 3
            && ['-', '*', '_']
                .iter()
                .any(|m| bare.chars().all(|c| c == *m));
        if ruled {
            blocks.push(plain(Kind::Line, String::new()));
            open = false;
            continue;
        }
        let hashes = text.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && text[hashes..].starts_with(' ') {
            let title = text[hashes..].trim().trim_end_matches('#').trim_end();
            blocks.push(styled(Kind::Heading(hashes as u8), title));
            open = false;
            continue;
        }
        if text.starts_with('|') {
            // Tables stay readable in a font with equal widths.
            match blocks.last_mut() {
                Some(b) if b.kind == Kind::Code && open => {
                    b.text.push('\n');
                    b.text.push_str(text);
                }
                _ => blocks.push(plain(Kind::Code, text.to_string())),
            }
            open = true;
            continue;
        }
        if let Some(quote) = text.strip_prefix('>') {
            blocks.push(styled(Kind::Quote, quote.trim()));
            open = false;
            continue;
        }
        if let Some((mark, rest)) = item(text) {
            let (mark, rest) = match rest.get(..4).map(str::to_ascii_lowercase).as_deref() {
                Some("[ ] ") => ("☐".to_string(), &rest[4..]),
                Some("[x] ") => ("☑".to_string(), &rest[4..]),
                _ => (mark, rest),
            };
            blocks.push(styled(Kind::Item(indent / 2, mark), rest));
            open = true;
            continue;
        }
        // A line that carries on the one before it.
        if open {
            if let Some(last) = blocks.last_mut().filter(|b| b.kind != Kind::Code) {
                let more = styled(Kind::Paragraph, text);
                last.text.push(' ');
                let shift = last.text.encode_utf16().count();
                last.text.push_str(&more.text);
                last.styles.extend(
                    more.styles
                        .into_iter()
                        .map(|(r, s)| (r.start + shift..r.end + shift, s)),
                );
                continue;
            }
        }
        blocks.push(styled(Kind::Paragraph, text));
        open = true;
    }
    blocks
}

fn item(text: &str) -> Option<(String, &str)> {
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = text.strip_prefix(mark) {
            return Some(("•".into(), rest.trim_start()));
        }
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let rest = text[digits..].strip_prefix(['.', ')'])?;
    let numbered = (1..=9).contains(&digits) && rest.starts_with(' ');
    numbered.then(|| (format!("{}.", &text[..digits]), rest.trim_start()))
}

fn plain(kind: Kind, text: String) -> Block {
    Block {
        kind,
        text,
        styles: Vec::new(),
    }
}

/// Take the marks out of a line and remember what they meant.
fn styled(kind: Kind, source: &str) -> Block {
    let mut out = Builder::default();
    inline(source, &mut out, 0);
    Block {
        kind,
        text: out.text,
        styles: out.styles,
    }
}

#[derive(Default)]
struct Builder {
    text: String,
    length: usize,
    styles: Vec<(Range<usize>, Style)>,
}

impl Builder {
    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        self.length += text.encode_utf16().count();
    }
}

fn inline(source: &str, out: &mut Builder, depth: u32) {
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        // Nested marks in real documents are never this deep.
        if depth < 8 {
            if let Some(after) = mark(rest, out, depth) {
                rest = after;
                continue;
            }
        }
        let mut len = c.len_utf8();
        if c == '\\' && rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) {
            rest = &rest[1..];
            len = 1;
        }
        // Copy up to the next character that could mean something.
        let more = rest[len..].find(['*', '_', '`', '[', '!', '\\', '<']);
        let end = more.map_or(rest.len(), |n| len + n);
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
}

/// Handle one mark at the start of `rest`, and return what follows it.
fn mark<'a>(rest: &'a str, out: &mut Builder, depth: u32) -> Option<&'a str> {
    let start = out.length;
    for (sign, style) in [
        ("**", Style::Bold),
        ("__", Style::Bold),
        ("*", Style::Italic),
        ("_", Style::Italic),
    ] {
        let Some(body) = rest.strip_prefix(sign) else {
            continue;
        };
        // An underscore inside a word, as in snake_case, is only a character.
        let inside_word = out.text.ends_with(char::is_alphanumeric);
        if body.starts_with(char::is_whitespace) || (sign.starts_with('_') && inside_word) {
            return None;
        }
        let end = body.find(sign).filter(|&e| e > 0)?;
        inline(&body[..end], out, depth + 1);
        out.styles.push((start..out.length, style));
        return Some(&body[end + sign.len()..]);
    }
    if let Some(body) = rest.strip_prefix('`') {
        let end = body.find('`')?;
        out.push(&body[..end]);
        out.styles.push((start..out.length, Style::Code));
        return Some(&body[end + 1..]);
    }
    // Pictures are shown as their description.
    let link = rest.strip_prefix("![").or(rest.strip_prefix('['));
    if let Some(body) = link {
        let end = body.find("](")?;
        let close = end + body[end..].find(')')?;
        inline(&body[..end], out, depth + 1);
        out.styles.push((start..out.length, Style::Link));
        return Some(&body[close + 1..]);
    }
    if rest.starts_with('<') {
        let end = rest.find('>')?;
        let tag = &rest[1..end];
        let html = tag.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        return html.then(|| &rest[end + 1..]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_document() {
        let source = "---\ntitle: x\n---\n# Hello *you*\n\nOne\ntwo **b**.\n\n- a\n  - [x] b\n3. c\n> q\n\n```rs\nlet a;\n```\n***\n| a |\n| b |\n";
        let blocks = parse(source);
        let shape: Vec<(Kind, &str)> = blocks
            .iter()
            .map(|b| (b.kind.clone(), b.text.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                (Kind::Heading(1), "Hello you"),
                (Kind::Paragraph, "One two b."),
                (Kind::Item(0, "•".into()), "a"),
                (Kind::Item(1, "☑".into()), "b"),
                (Kind::Item(0, "3.".into()), "c"),
                (Kind::Quote, "q"),
                (Kind::Code, "let a;"),
                (Kind::Line, ""),
                (Kind::Code, "| a |\n| b |"),
            ]
        );
        assert_eq!(blocks[0].styles, [(6..9, Style::Italic)]);
        assert_eq!(blocks[1].styles, [(8..9, Style::Bold)]);
    }

    fn line(source: &str) -> (String, Vec<(Range<usize>, Style)>) {
        let b = styled(Kind::Paragraph, source);
        (b.text, b.styles)
    }

    #[test]
    fn styles_inside_a_line() {
        assert_eq!(line("snake_case_name").0, "snake_case_name");
        assert_eq!(line("2 * 3 * 4").0, "2 * 3 * 4");
        assert_eq!(line(r"\*no\*").0, "*no*");
        assert_eq!(line("a [b *c*](d) e").0, "a b c e");
        assert_eq!(line("<br>x < y").0, "x < y");
        // Positions count UTF-16 units: the smiley is two.
        assert_eq!(line("😀 `x`").1, [(3..4, Style::Code)]);
    }

    #[test]
    fn unfinished_marks_are_plain_text() {
        for odd in [
            "**a", "*", "`a", "[a](b", "[a]", "![", "_", "<", "é*é", "****",
        ] {
            line(odd);
            parse(odd);
        }
        assert_eq!(line("**a").0, "**a");
        assert_eq!(parse("```\nopen").len(), 1);
        parse(&"*a_".repeat(5_000));
    }
}
