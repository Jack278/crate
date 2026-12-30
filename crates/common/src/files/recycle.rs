//! The small files that describe what is in the Recycle Bin. Every deleted
//! `$R….ext` has a `$I….ext` beside it that says where it came from.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted {
    pub size: u64,
    /// UTC ticks.
    pub when: u64,
    pub from: String,
}

/// Read one description. Windows 10 and later write version 2.
pub fn parse(bytes: &[u8]) -> Option<Deleted> {
    let number = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    let text = match number(0)? {
        1 => bytes.get(24..)?,
        2 => {
            let count = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
            bytes.get(28..28usize.checked_add(count.checked_mul(2)?)?)?
        }
        _ => return None,
    };
    let units: Vec<u16> = text
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|u| *u != 0)
        .collect();
    let from = String::from_utf16(&units).ok()?;
    (!from.is_empty()).then_some(Deleted {
        size: number(8)?,
        when: number(16)?,
        from,
    })
}

/// The description that belongs to a deleted file, or the other way round.
pub fn partner(path: &str) -> Option<String> {
    let at = path.rfind('\\')? + 1;
    let (folder, name) = path.split_at(at);
    match name.get(..2)? {
        "$R" => Some(format!("{folder}$I{}", &name[2..])),
        "$I" => Some(format!("{folder}$R{}", &name[2..])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(from: &str) -> Vec<u8> {
        let units: Vec<u16> = from.encode_utf16().chain([0]).collect();
        let mut out = Vec::new();
        for n in [2u64, 1234, 99] {
            out.extend(n.to_le_bytes());
        }
        out.extend((units.len() as u32).to_le_bytes());
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        out
    }

    #[test]
    fn descriptions_are_read() {
        let bytes = made(r"C:\é\a.txt");
        let found = parse(&bytes).unwrap();
        assert_eq!((found.size, found.when), (1234, 99));
        assert_eq!(found.from, r"C:\é\a.txt");
        for len in 0..bytes.len() {
            assert_eq!(parse(&bytes[..len]), None, "{len}");
        }
        let mut huge = bytes;
        huge[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse(&huge), None);
    }

    #[test]
    fn partners_point_at_each_other() {
        let file = r"C:\$Recycle.Bin\S-1\$RABC.txt";
        let info = partner(file).unwrap();
        assert_eq!(info, r"C:\$Recycle.Bin\S-1\$IABC.txt");
        assert_eq!(partner(&info).unwrap(), file);
        assert_eq!(partner(r"C:\a.txt"), None);
    }
}
