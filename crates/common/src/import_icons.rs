//! Understands how Explorer remembers the places of desktop icons.
//!
//! UNDOCUMENTED: the `IconLayouts` value is a list of names, followed by one
//! arrangement for every set of monitors that was ever connected. Each has, for
//! every monitor, the size of its grid and the column and row of its icons.
//! Anything that does not fit this exactly is refused.

/// The recycle bin, which has no file name.
const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
/// What Crate calls it.
pub const RECYCLE_BIN_NAME: &str = "Recycle Bin";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// Counts from zero. It is one less than the number in `\\.\DISPLAY1`.
    pub index: u32,
    pub columns: u32,
    pub rows: u32,
    /// Name, column and row.
    pub icons: Vec<(String, u16, u16)>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    /// A count of things that take up at least `each` bytes, so that a damaged
    /// one cannot ask for more memory than the data could fill.
    fn count(&mut self, each: usize) -> Option<usize> {
        let count = u64::from_le_bytes(self.take(8)?.try_into().ok()?);
        let count = usize::try_from(count).ok()?;
        (count <= self.0.len() / each).then_some(count)
    }

    fn text(&mut self) -> Option<String> {
        let length = self.count(2)?;
        let units: Vec<u16> = (0..length).map(|_| self.u16()).collect::<Option<_>>()?;
        Some(String::from_utf16_lossy(&units))
    }

    /// A whole number that was saved as a float.
    fn cell(&mut self) -> Option<u16> {
        let value = f32::from_le_bytes(self.take(4)?.try_into().ok()?);
        (0.0..1000.0).contains(&value).then_some(value as u16)
    }

    fn version(&mut self) -> Option<()> {
        (self.u32()? == 0x0001_0002).then_some(())
    }
}

/// Every arrangement that has icons in it. Reading stops at the first thing
/// that is not understood, and keeps what came before.
pub fn arrangements(saved: &[u8]) -> Vec<Vec<Screen>> {
    let mut reader = Reader(saved);
    let mut found = Vec::new();
    let Some((names, count)) = header(&mut reader) else {
        return found;
    };
    for _ in 0..count {
        let Some(screens) = arrangement(&mut reader, &names) else {
            break;
        };
        if screens.iter().any(|s| !s.icons.is_empty()) {
            found.push(screens);
        }
    }
    found
}

fn header(r: &mut Reader) -> Option<(Vec<String>, usize)> {
    r.take(16)?;
    if (r.u32()?, r.u32()?) != (0x0001_0003, 0x0001_0001) {
        return None;
    }
    let count = r.count(8)?;
    let mut names = Vec::new();
    for _ in 0..count {
        // Whatever follows this sign is not part of the name.
        let text = r.text()?;
        let name = text.split('>').next().unwrap_or_default();
        names.push(if name.eq_ignore_ascii_case(RECYCLE_BIN) {
            RECYCLE_BIN_NAME.into()
        } else {
            name.into()
        });
    }
    Some((names, r.count(8)?))
}

fn arrangement(r: &mut Reader, names: &[String]) -> Option<Vec<Screen>> {
    r.version()?;
    let refers = !r.text()?.is_empty();
    let count = r.count(8)?;
    let screens = (0..count)
        .map(|_| screen(r, names))
        .collect::<Option<_>>()?;
    if refers {
        r.take(8)?;
    }
    Some(screens)
}

fn screen(r: &mut Reader, names: &[String]) -> Option<Screen> {
    r.version()?;
    r.text()?;
    let (columns, rows, index) = (r.u32()?, r.u32()?, r.u32()?);
    let count = r.count(10)?;
    let mut icons = Vec::new();
    for _ in 0..count {
        let (column, row, name) = (r.cell()?, r.cell()?, r.u16()?);
        let name = names.get(usize::from(name))?;
        // Other things without a file, such as This PC.
        if !name.starts_with("::") {
            icons.push((name.clone(), column, row));
        }
    }
    Some(Screen {
        index,
        columns,
        rows,
        icons,
    })
}

/// The arrangement for the monitors that are connected now, given as the grid
/// that Crate would use on each.
pub fn best(all: Vec<Vec<Screen>>, grids: &[(u32, u32)]) -> Option<Vec<Screen>> {
    let distance = |screens: &Vec<Screen>| -> u32 {
        // Both in order of their number.
        let pairs = screens.iter().zip(grids);
        pairs
            .map(|(s, g)| s.columns.abs_diff(g.0) + s.rows.abs_diff(g.1))
            .sum()
    };
    all.into_iter()
        .map(|mut screens| {
            screens.sort_by_key(|s| s.index);
            screens
        })
        .filter(|screens| screens.len() == grids.len())
        .min_by_key(distance)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Icons<'a> = &'a [(f32, f32, u16)];

    fn text(out: &mut Vec<u8>, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        out.extend((units.len() as u64).to_le_bytes());
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    }

    fn add(out: &mut Vec<u8>, name: &str, screens: &[(u32, u32, u32, Icons)]) {
        out.extend(0x0001_0002u32.to_le_bytes());
        text(out, name);
        out.extend((screens.len() as u64).to_le_bytes());
        for (index, columns, rows, icons) in screens {
            out.extend(0x0001_0002u32.to_le_bytes());
            text(out, "");
            for v in [columns, rows, index] {
                out.extend(v.to_le_bytes());
            }
            out.extend((icons.len() as u64).to_le_bytes());
            for (x, y, name) in *icons {
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                out.extend(name.to_le_bytes());
            }
        }
        if !name.is_empty() {
            out.extend([255, 255, 255, 255, 0, 0, 0, 0]);
        }
    }

    /// The same shape as a real one from Windows 11 build 26300.
    fn sample() -> Vec<u8> {
        let mut out = vec![0; 16];
        out.extend([3, 0, 1, 0, 1, 0, 1, 0]);
        out.extend(4u64.to_le_bytes());
        for name in [
            "Bruno.lnk>  \0",
            "::{645FF040-5081-101B-9F08-00AA002F954E}>  \0",
            "plan>\\ \0",
            "::{2CC5CA98-6485-489A-920E-B3E88A6CCCE3}>  \0",
        ] {
            text(&mut out, name);
        }
        out.extend(3u64.to_le_bytes());
        let one: Icons = &[(1.0, 0.0, 0), (2.0, 0.0, 1), (3.0, 0.0, 2)];
        add(&mut out, "", &[(1, 34, 12, one)]);
        add(
            &mut out,
            "01:(034x012)\0",
            &[(0, 34, 14, &[]), (1, 34, 14, &[])],
        );
        let (left, main): (Icons, Icons) = (
            &[(33.0, 0.0, 0)],
            &[(7.0, 0.0, 1), (8.0, 5.0, 2), (33.0, 11.0, 3)],
        );
        add(&mut out, "", &[(1, 34, 12, main), (0, 34, 12, left)]);
        out
    }

    #[test]
    fn the_places_on_every_monitor_are_read() {
        let all = arrangements(&sample());
        assert_eq!(all.len(), 2);
        let screens = best(all, &[(34, 12), (34, 12)]).unwrap();
        assert_eq!(screens[0].index, 0);
        assert_eq!(screens[0].icons, [("Bruno.lnk".to_string(), 33, 0)]);
        assert_eq!(
            screens[1].icons,
            [
                ("Recycle Bin".to_string(), 7, 0),
                ("plan".to_string(), 8, 5)
            ]
        );
    }

    #[test]
    fn only_the_right_number_of_monitors_counts() {
        let all = arrangements(&sample());
        assert_eq!(best(all.clone(), &[(20, 9)]).unwrap()[0].icons.len(), 3);
        assert_eq!(best(all, &[(34, 12); 3]), None);
    }

    #[test]
    fn damaged_data_never_panics() {
        let good = sample();
        for end in 0..good.len() {
            let _ = arrangements(&good[..end]);
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0xff;
            let _ = arrangements(&bad);
        }
    }
}
