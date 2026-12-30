//! Quick maths for the launcher.

/// Evaluate `text` if it is a sum rather than a search. `None` for anything
/// that is not maths, is incomplete, or has no finite answer.
pub fn evaluate(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('=');
    if text.len() > 200 || !text.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    // A bare number or a date-like "2026" is a search, not a sum.
    if text.trim().parse::<f64>().is_ok() {
        return None;
    }
    let mut p = Parser {
        text: text.as_bytes(),
        at: 0,
        depth: 0,
    };
    let value = p.sum()?;
    p.space();
    (p.at == p.text.len() && value.is_finite()).then(|| format(value))
}

pub(crate) fn format(value: f64) -> String {
    // Twelve significant digits hide the usual 0.1 + 0.2 noise.
    let rounded: f64 = format!("{value:.11e}").parse().unwrap_or(value);
    if rounded != 0.0 && (rounded.abs() >= 1e15 || rounded.abs() < 1e-9) {
        format!("{rounded:e}")
    } else {
        format!("{}", rounded + 0.0)
    }
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    depth: u32,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.text.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }

    fn take(&mut self, options: &[u8]) -> Option<u8> {
        self.space();
        let b = *self.text.get(self.at)?;
        options.contains(&b).then(|| {
            self.at += 1;
            b
        })
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(op) = self.take(b"+-") {
            let right = self.product()?;
            value = if op == b'+' {
                value + right
            } else {
                value - right
            };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        while let Some(op) = self.take(b"*/%") {
            let right = self.signed()?;
            value = match op {
                b'*' => value * right,
                b'/' => value / right,
                _ => value % right,
            };
        }
        Some(value)
    }

    fn signed(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let value = match self.take(b"+-") {
            Some(b'-') => -self.signed()?,
            Some(_) => self.signed()?,
            None => {
                let base = self.atom()?;
                // Powers bind tighter than a leading minus: -2^2 is -4.
                match self.take(b"^") {
                    Some(_) => base.powf(self.signed()?),
                    None => base,
                }
            }
        };
        self.depth -= 1;
        Some(value)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.take(b"(").is_some() {
            let value = self.sum()?;
            self.take(b")")?;
            return Some(value);
        }
        self.space();
        let start = self.at;
        while self
            .text
            .get(self.at)
            .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
        {
            self.at += 1;
        }
        if self.at > start {
            return std::str::from_utf8(&self.text[start..self.at])
                .ok()?
                .parse()
                .ok();
        }
        while self.text.get(self.at).is_some_and(u8::is_ascii_alphabetic) {
            self.at += 1;
        }
        let name = self.text[start..self.at].to_ascii_lowercase();
        match &name[..] {
            b"pi" => Some(std::f64::consts::PI),
            b"sqrt" => Some(self.atom()?.sqrt()),
            b"sin" => Some(self.atom()?.sin()),
            b"cos" => Some(self.atom()?.cos()),
            b"tan" => Some(self.atom()?.tan()),
            b"ln" => Some(self.atom()?.ln()),
            b"log" => Some(self.atom()?.log10()),
            b"abs" => Some(self.atom()?.abs()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::evaluate;

    #[test]
    fn sums() {
        for (text, answer) in [
            ("1+2*3", "7"),
            ("(1+2)*3", "9"),
            ("0.1 + 0.2", "0.3"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("10 % 4", "2"),
            ("sqrt(16) + 1", "5"),
            ("=7/2", "3.5"),
            ("1-1", "0"),
            ("2 * pi", "6.28318530718"),
            ("2^60", "1.15292150461e18"),
        ] {
            assert_eq!(evaluate(text).as_deref(), Some(answer), "{text}");
        }
    }

    #[test]
    fn searches_are_not_sums() {
        for text in [
            "", "notepad", "2026", "3.14", "7zip", "1+", "(1+2", "1/0", "sqrt(-1)", "a-1", "file 2",
        ] {
            assert_eq!(evaluate(text), None, "{text}");
        }
        assert_eq!(evaluate(&"(".repeat(190)), None);
        assert_eq!(evaluate(&format!("{}1", "-".repeat(150))), None);
    }
}
