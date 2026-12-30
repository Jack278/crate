//! Small settings files: one item per line, easy to read, edit and delete.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

/// A list saved in `%LOCALAPPDATA%\Crate\<name>.txt`.
#[derive(Debug, Clone)]
pub struct Store {
    path: Option<PathBuf>,
}

impl Store {
    /// `folder` is `None` when the profile cannot be found. Reads are then
    /// empty and writes do nothing.
    pub fn new(folder: Option<PathBuf>, name: &str) -> Self {
        Self {
            path: folder.map(|f| f.join(format!("{name}.txt"))),
        }
    }

    pub fn exists(&self) -> bool {
        self.path.as_ref().is_some_and(|p| p.exists())
    }

    pub fn load(&self) -> Vec<String> {
        let text = self
            .path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();
        text.lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Replace the whole list. A crash part way leaves the old file intact.
    pub fn save(&self, lines: &[String]) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension("tmp");
        let mut file = fs::File::create(&temporary)?;
        for line in lines.iter().filter(|l| !l.contains(['\n', '\r'])) {
            writeln!(file, "{line}")?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_overwrites() {
        let folder = std::env::temp_dir().join(format!("crate-store-{}", std::process::id()));
        let s = Store::new(Some(folder.clone()), "pins");
        assert!(!s.exists() && s.load().is_empty());
        s.save(&["a b".into(), "é|1".into(), "bad\nline".into()])
            .unwrap();
        assert_eq!(s.load(), ["a b", "é|1"]);
        s.save(&["c".into()]).unwrap();
        assert_eq!(s.load(), ["c"]);
        fs::remove_dir_all(folder).unwrap();
        Store::new(None, "x").save(&["y".into()]).unwrap();
    }
}
