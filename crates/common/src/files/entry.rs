//! One file or folder in a list.

pub const READ_ONLY: u32 = 0x1;
pub const HIDDEN: u32 = 0x2;
pub const SYSTEM: u32 = 0x4;
pub const DIRECTORY: u32 = 0x10;
pub const ARCHIVE: u32 = 0x20;
/// A link to another folder, or a file that lives in the cloud.
pub const REPARSE: u32 = 0x400;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub name: String,
    /// The full path, when the entry is not simply inside the shown folder.
    pub path: Option<Box<str>>,
    pub size: u64,
    /// Local time in ticks, or 0 if unknown.
    pub modified: u64,
    pub created: u64,
    pub attributes: u32,
    /// What only some lists have.
    pub extra: Option<Box<Extra>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Extra {
    /// Free and total bytes, and what sort of drive it is.
    Drive {
        free: u64,
        total: u64,
        kind: &'static str,
    },
    /// Where a deleted file was. `modified` is when it was deleted.
    Deleted { from: String },
    /// A computer or a folder it shares: which of the two.
    Network(&'static str),
    /// The list it belongs to on the home page.
    Group(&'static str),
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        self.attributes & DIRECTORY != 0
    }

    pub fn is_hidden(&self) -> bool {
        self.attributes & HIDDEN != 0
    }

    pub fn is_system(&self) -> bool {
        self.attributes & SYSTEM != 0
    }

    pub fn is_drive(&self) -> bool {
        matches!(self.extra.as_deref(), Some(Extra::Drive { .. }))
    }

    /// `Computer` or `Shared folder`, for places on the network.
    pub fn network_kind(&self) -> Option<&'static str> {
        match self.extra.as_deref() {
            Some(Extra::Network(kind)) => Some(kind),
            _ => None,
        }
    }

    /// The ending without its dot, in lower case. Empty for folders.
    pub fn extension(&self) -> String {
        if self.is_folder() {
            return String::new();
        }
        extension(&self.name).to_lowercase()
    }

    pub fn path_in(&self, folder: &str) -> String {
        match &self.path {
            Some(path) => path.to_string(),
            None => join(folder, &self.name),
        }
    }

    /// The name as the user wants to see it.
    pub fn label(&self, extensions: bool) -> &str {
        let end = extension(&self.name);
        let program_detail = end.eq_ignore_ascii_case("lnk") || end.eq_ignore_ascii_case("url");
        if self.is_folder() || end.is_empty() || (extensions && !program_detail) {
            return &self.name;
        }
        &self.name[..self.name.len() - end.len() - 1]
    }

    pub fn kind(&self) -> Kind {
        if self.is_folder() {
            Kind::Folder
        } else {
            Kind::of(&self.extension())
        }
    }
}

/// The part after the last dot. Names like `.gitignore` have none.
pub fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    }
}

/// The name without its ending.
pub fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.ends_with('\\') {
        format!("{folder}{name}")
    } else {
        format!("{folder}\\{name}")
    }
}

/// Why Windows would refuse a name.
pub fn name_problem(name: &str) -> Option<&'static str> {
    const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    if name.trim().is_empty() {
        return Some("A name cannot be empty");
    }
    let bad = |c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c);
    if name.contains(bad) {
        return Some(r#"A name cannot contain \ / : * ? " < > |"#);
    }
    if name.ends_with(['.', ' ']) {
        return Some("A name cannot end with a dot or a space");
    }
    let base = name.split('.').next().unwrap_or(name).trim_end();
    let upper = base.to_ascii_uppercase();
    let port = upper.strip_prefix("COM").or(upper.strip_prefix("LPT"));
    let port = port.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0");
    if port || RESERVED.contains(&upper.as_str()) {
        return Some("Windows keeps this name for itself");
    }
    (name.encode_utf16().count() > 255).then_some("This name is too long")
}

/// A name nothing in `taken` has: `New folder`, then `New folder (2)`.
pub fn free_name(wanted: &str, folder: bool, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_string();
    }
    let (base, end) = match extension(wanted) {
        end if !folder && !end.is_empty() => (stem(wanted), format!(".{end}")),
        _ => (wanted, String::new()),
    };
    (2..)
        .map(|n| format!("{base} ({n}){end}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// Broad kinds of file, for filters, symbols and previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Code,
    Program,
    Other,
}

impl Kind {
    /// The kind for a lower-case ending.
    pub fn of(extension: &str) -> Kind {
        match extension {
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "heif" | "avif" | "tif"
            | "tiff" | "svg" | "ico" | "raw" | "cr2" | "nef" | "arw" | "dng" | "psd" | "jxl" => {
                Kind::Image
            }
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "flv"
            | "3gp" => Kind::Video,
            "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" | "aiff" | "mid" => {
                Kind::Audio
            }
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "markdown" | "xls" | "xlsx"
            | "ods" | "csv" | "ppt" | "pptx" | "odp" | "epub" | "log" => Kind::Document,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "iso" => {
                Kind::Archive
            }
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "java" | "kt" | "swift" | "go"
            | "py" | "rb" | "php" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "html" | "htm"
            | "css" | "scss" | "json" | "xml" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "sql"
            | "sh" | "ps1" | "psm1" | "bat" | "cmd" | "lua" | "vue" | "razor" | "cshtml"
            | "csproj" | "sln" | "gradle" | "cmake" | "diff" | "patch" | "lock" => Kind::Code,
            "exe" | "msi" | "msix" | "appx" | "msixbundle" | "com" | "scr" => Kind::Program,
            _ => Kind::Other,
        }
    }

    pub fn from_word(word: &str) -> Option<Kind> {
        Some(match word.trim_end_matches('s') {
            "folder" => Kind::Folder,
            "image" | "picture" | "photo" => Kind::Image,
            "video" | "movie" => Kind::Video,
            "audio" | "music" | "sound" => Kind::Audio,
            "document" | "doc" => Kind::Document,
            "archive" => Kind::Archive,
            "code" => Kind::Code,
            "program" | "app" => Kind::Program,
            _ => return None,
        })
    }

    /// Whether the contents make sense as text.
    pub fn is_text(extension: &str) -> bool {
        Kind::of(extension) == Kind::Code
            || matches!(extension, "txt" | "log" | "csv" | "md" | "markdown" | "svg")
    }
}

/// Archives that Windows' own `tar.exe` can unpack.
pub fn can_extract(extension: &str) -> bool {
    matches!(
        extension,
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "iso"
    )
}

/// `1.4 MB`, with as many digits as are useful.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["bytes", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return match bytes {
            1 => "1 byte".into(),
            n => format!("{n} bytes"),
        };
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    // Never four digits: 1,000 KB reads worse than 1.0 MB.
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    match value {
        v if v < 9.95 => format!("{v:.1} {}", UNITS[unit]),
        v => format!("{v:.0} {}", UNITS[unit]),
    }
}

/// `1,234,567`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn file(name: &str) -> Entry {
        Entry {
            name: name.into(),
            ..Entry::default()
        }
    }

    pub fn folder(name: &str) -> Entry {
        Entry {
            attributes: DIRECTORY,
            ..file(name)
        }
    }

    #[test]
    fn labels_follow_the_extension_setting() {
        assert_eq!(file("a.tar.gz").label(true), "a.tar.gz");
        assert_eq!(file("a.tar.gz").label(false), "a.tar");
        assert_eq!(file(".gitignore").label(false), ".gitignore");
        assert_eq!(file("App.lnk").label(true), "App");
        assert_eq!(folder("v1.2").label(false), "v1.2");
    }

    #[test]
    fn bad_names_are_explained() {
        for bad in [
            "", " ", "a/b", "a?", "a.", "a ", "con", "NUL.txt", "com1", "a\tb",
        ] {
            assert!(name_problem(bad).is_some(), "{bad:?}");
        }
        for good in ["a", ".env", "console", "com0", "com10", "a b.txt", "é.md"] {
            assert_eq!(name_problem(good), None, "{good:?}");
        }
        assert!(name_problem(&"x".repeat(256)).is_some());
    }

    #[test]
    fn free_names_keep_the_ending() {
        let taken = ["new.txt", "new (2).txt", "v1.2"];
        let is_taken = |n: &str| taken.contains(&n);
        assert_eq!(free_name("new.txt", false, is_taken), "new (3).txt");
        assert_eq!(free_name("v1.2", true, is_taken), "v1.2 (2)");
        assert_eq!(free_name("x", true, is_taken), "x");
    }

    #[test]
    fn sizes_are_short() {
        let cases = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (1023, "1023 bytes"),
            (1024, "1.0 KB"),
            (15 * 1024, "15 KB"),
            (1023 * 1024, "1.0 MB"),
            (5 << 30, "5.0 GB"),
        ];
        for (bytes, text) in cases {
            assert_eq!(size_text(bytes), text);
        }
        assert_eq!(size_text(u64::MAX), "16384 PB");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(999), "999");
    }

    #[test]
    fn paths_join_at_the_root_of_a_drive() {
        assert_eq!(join(r"C:\", "a"), r"C:\a");
        assert_eq!(join(r"C:\b", "a"), r"C:\b\a");
    }
}
