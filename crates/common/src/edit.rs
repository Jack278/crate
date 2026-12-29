//! A single-line text field: the state, without the drawing.

#[derive(Debug, Clone, Default)]
pub struct TextField {
    text: Vec<char>,
    cursor: usize,
    /// The other end of the selection. Equal to `cursor` when nothing is selected.
    anchor: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

impl TextField {
    pub fn new(text: &str) -> Self {
        let text: Vec<char> = text.chars().collect();
        let cursor = text.len();
        Self {
            text,
            cursor,
            anchor: cursor,
        }
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn selected(&self) -> String {
        self.text[self.selection()].iter().collect()
    }

    /// Everything before `position`, for measuring where to draw the caret.
    pub fn before(&self, position: usize) -> String {
        self.text[..position].iter().collect()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Put the cursor somewhere, as a mouse click does.
    pub fn place(&mut self, at: usize, select: bool) {
        self.cursor = at.min(self.text.len());
        if !select {
            self.anchor = self.cursor;
        }
    }

    /// Where the cursor would go for a click this far into the text.
    pub fn nearest(&self, x: i32, width: impl Fn(&str) -> i32) -> usize {
        // Widths only grow, so look for the place by halving.
        let (mut low, mut high) = (0, self.text.len());
        while low < high {
            let middle = (low + high) / 2;
            let (a, b) = (width(&self.before(middle)), width(&self.before(middle + 1)));
            if (a + b) / 2 < x {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// Select the name but not the extension, as when renaming a file.
    pub fn select_stem(&mut self) {
        let dot = self.text.iter().rposition(|&c| c == '.').filter(|&i| i > 0);
        self.anchor = 0;
        self.cursor = dot.unwrap_or(self.text.len());
    }

    /// Type or paste. Line breaks and other control characters are dropped.
    pub fn insert(&mut self, text: &str) {
        let range = self.selection();
        let new: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
        self.cursor = range.start + new.len();
        self.anchor = self.cursor;
        self.text.splice(range, new);
    }

    pub fn backspace(&mut self, word: bool) {
        if self.selection().is_empty() {
            let to = if word { Move::WordLeft } else { Move::Left };
            self.cursor = self.target(to);
        }
        self.insert("");
    }

    pub fn delete(&mut self, word: bool) {
        if self.selection().is_empty() {
            let to = if word { Move::WordRight } else { Move::Right };
            self.cursor = self.target(to);
        }
        self.insert("");
    }

    pub fn go(&mut self, to: Move, select: bool) {
        let selection = self.selection();
        self.cursor = match to {
            // An arrow key first collapses a selection to that side.
            Move::Left if !select && !selection.is_empty() => selection.start,
            Move::Right if !select && !selection.is_empty() => selection.end,
            _ => self.target(to),
        };
        if !select {
            self.anchor = self.cursor;
        }
    }

    fn target(&self, to: Move) -> usize {
        let at = self.cursor;
        match to {
            Move::Left => at.saturating_sub(1),
            Move::Right => (at + 1).min(self.text.len()),
            Move::Home => 0,
            Move::End => self.text.len(),
            Move::WordLeft => {
                let mut i = at;
                while i > 0 && self.text[i - 1] == ' ' {
                    i -= 1;
                }
                while i > 0 && self.text[i - 1] != ' ' {
                    i -= 1;
                }
                i
            }
            Move::WordRight => {
                let mut i = at;
                while i < self.text.len() && self.text[i] != ' ' {
                    i += 1;
                }
                while i < self.text.len() && self.text[i] == ' ' {
                    i += 1;
                }
                i
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_goes_to_the_nearest_gap() {
        let mut f = TextField::new("abcd");
        let width = |t: &str| t.len() as i32 * 10;
        let at: Vec<usize> = [-5, 4, 6, 24, 26, 99]
            .iter()
            .map(|x| f.nearest(*x, width))
            .collect();
        assert_eq!(at, [0, 0, 1, 2, 3, 4]);
        f.place(1, false);
        f.place(3, true);
        assert_eq!(f.selected(), "bc");
    }

    #[test]
    fn typing_and_deleting() {
        let mut f = TextField::default();
        f.insert("hello\r\n wörld");
        assert_eq!(f.text(), "hello wörld");
        f.backspace(true);
        assert_eq!(f.text(), "hello ");
        f.go(Move::Home, false);
        f.delete(false);
        f.backspace(false);
        assert_eq!(f.text(), "ello ");
    }

    #[test]
    fn selection_is_replaced() {
        let mut f = TextField::new("one two");
        f.go(Move::WordLeft, true);
        assert_eq!(f.selected(), "two");
        f.insert("three");
        assert_eq!(f.text(), "one three");
        f.select_all();
        f.go(Move::Left, false);
        assert_eq!((f.cursor(), f.selection().is_empty()), (0, true));
    }

    #[test]
    fn renaming_selects_the_stem() {
        for (name, stem) in [
            ("a.tar.gz", "a.tar"),
            (".gitignore", ".gitignore"),
            ("folder", "folder"),
        ] {
            let mut f = TextField::new(name);
            f.select_stem();
            assert_eq!(f.selected(), stem);
        }
    }
}
