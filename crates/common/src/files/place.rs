//! Where a tab can be.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Pinned folders, drives and recent files.
    Home,
    /// The computers on the network.
    Network,
    /// A folder. `\\\\server` alone shows what that computer shares.
    Folder(String),
    RecycleBin,
    /// Everything with one tag.
    Tag(usize),
    /// Results of looking through a folder and everything in it.
    Search {
        root: String,
        query: String,
    },
    /// Inside a .zip file. `inside` is empty at the top, else ends in `/`.
    Zip {
        file: String,
        inside: String,
    },
}

impl Place {
    /// The folder that new and dropped files would go into.
    pub fn folder(&self) -> Option<&str> {
        match self {
            Place::Folder(path) if !is_server(path) => Some(path),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Place::Home => "Home".into(),
            Place::Network => "Network".into(),
            Place::Folder(path) => leaf(path).into(),
            Place::RecycleBin => "Recycle Bin".into(),
            Place::Tag(_) => "Tag".into(),
            Place::Search { root, query } => format!("{query} in {}", leaf(root)),
            Place::Zip { file, inside } => match inside.trim_end_matches('/') {
                "" => leaf(file).into(),
                inside => inside.rsplit('/').next().unwrap_or(inside).into(),
            },
        }
    }

    pub fn up(&self) -> Option<Place> {
        match self {
            Place::Home => None,
            Place::Folder(path) if is_server(path) => Some(Place::Network),
            Place::Folder(path) => Some(parent(path).map_or(Place::Home, Place::Folder)),
            Place::Network | Place::RecycleBin | Place::Tag(_) => Some(Place::Home),
            Place::Search { root, .. } => Some(Place::Folder(root.clone())),
            Place::Zip { file, inside } => match inside.trim_end_matches('/') {
                "" => parent(file).map(Place::Folder),
                inside => Some(Place::Zip {
                    file: file.clone(),
                    inside: inside
                        .rfind('/')
                        .map_or(String::new(), |at| inside[..=at].into()),
                }),
            },
        }
    }

    /// One line of text, for remembering open tabs.
    pub fn to_line(&self) -> String {
        match self {
            Place::Home => "home".into(),
            Place::Network => "network".into(),
            Place::Folder(path) => path.clone(),
            Place::RecycleBin => "recycle-bin".into(),
            Place::Tag(tag) => format!("tag:{tag}"),
            // Searching again at every start would be a surprise.
            Place::Search { root, .. } => root.clone(),
            Place::Zip { file, .. } => file.clone(),
        }
    }

    /// Read a line, or something the user typed as an address.
    pub fn from_line(line: &str) -> Option<Place> {
        let line = line.trim().trim_matches('"').trim();
        if let Some(tag) = line.strip_prefix("tag:") {
            let tag = tag.parse().ok()?;
            return (tag < super::tags::COLOURS.len()).then_some(Place::Tag(tag));
        }
        match line.to_ascii_lowercase().as_str() {
            "home" | "this pc" => return Some(Place::Home),
            "network" => return Some(Place::Network),
            "recycle-bin" | "recycle bin" => return Some(Place::RecycleBin),
            _ => {}
        }
        if line.to_ascii_lowercase().ends_with(".zip") && tidy(line).is_some() {
            return Some(Place::Zip {
                file: tidy(line)?,
                inside: String::new(),
            });
        }
        tidy(line).map(Place::Folder)
    }
}

/// A full path in its usual form: backslashes, no trailing one except at the
/// root of a drive, and no `.` or `..`. `None` if it is not a full path.
pub fn tidy(path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    let (root, rest) = if let Some(share) = path.strip_prefix(r"\\") {
        if share.starts_with(['?', '.']) {
            return None;
        }
        (r"\\".to_string(), share)
    } else {
        let letter = path.chars().next()?;
        if !letter.is_ascii_alphabetic() || path.as_bytes().get(1) != Some(&b':') {
            return None;
        }
        (format!("{}:\\", letter.to_ascii_uppercase()), &path[2..])
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    if root == r"\\" && parts.is_empty() {
        return None;
    }
    Some(root + &parts.join("\\"))
}

/// Whether a path is a computer on the network, and not something it shares.
pub fn is_server(path: &str) -> bool {
    server_of(path).is_some_and(|server| server.len() == path.trim_end_matches('\\').len())
}

/// The `\\server` part of a path on the network.
pub fn server_of(path: &str) -> Option<&str> {
    let name = path.strip_prefix(r"\\")?;
    let length = name.find('\\').unwrap_or(name.len());
    let odd = length == 0 || name.starts_with(['?', '.', ':']);
    (!odd).then(|| &path[..2 + length])
}

/// The folder above, or `None` at the top of a drive or computer.
pub fn parent(path: &str) -> Option<String> {
    let path = path.trim_end_matches('\\');
    let at = path.rfind('\\')?;
    if let Some(share) = path.strip_prefix(r"\\") {
        return share.contains('\\').then(|| path[..at].to_string());
    }
    Some(if at <= 2 {
        path[..at + 1].to_string()
    } else {
        path[..at].to_string()
    })
}

/// The last part of a path. A drive is its own name.
pub fn leaf(path: &str) -> &str {
    let path = path.trim_end_matches('\\');
    match path.rfind('\\') {
        Some(at) if at + 1 < path.len() => &path[at + 1..],
        _ => path,
    }
}

/// Each step on the way to a folder: what to call it, and its full path.
pub fn crumbs(path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut at = Some(path.to_string());
    while let Some(path) = at {
        at = parent(&path);
        out.push((leaf(&path).to_string(), path));
    }
    out.reverse();
    out
}

/// Whether `path` is `folder` or somewhere inside it.
pub fn is_within(path: &str, folder: &str) -> bool {
    let (path, folder) = (path.to_lowercase(), folder.to_lowercase());
    let folder = folder.trim_end_matches('\\');
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_paths_are_tidied() {
        for (typed, path) in [
            ("c:", Some(r"C:\")),
            (r"c:\", Some(r"C:\")),
            ("C:/Users//Ann/", Some(r"C:\Users\Ann")),
            (r"C:\a\..\..\b\.", Some(r"C:\b")),
            (r"\\nas\share\", Some(r"\\nas\share")),
            ("notes", None),
            ("", None),
            (r"\\", None),
            (r"\\?\C:\x", None),
        ] {
            assert_eq!(tidy(typed).as_deref(), path, "{typed}");
        }
    }

    #[test]
    fn going_up_ends_at_home() {
        let mut place = Place::Folder(r"C:\a\b".into());
        let mut seen = Vec::new();
        while let Some(up) = place.up() {
            seen.push(up.to_line());
            place = up;
        }
        assert_eq!(seen, [r"C:\a", r"C:\", "home"]);
        assert_eq!(parent(r"\\nas\share\x").as_deref(), Some(r"\\nas\share"));
        assert_eq!(parent(r"\\nas\share").as_deref(), Some(r"\\nas"));
        assert_eq!(parent(r"\\nas"), None);
        let server = Place::Folder(r"\\nas".into());
        assert_eq!(server.up(), Some(Place::Network));
        assert_eq!(Place::Network.up(), Some(Place::Home));
        // Files cannot go straight into a computer.
        assert_eq!(server.folder(), None);
    }

    #[test]
    fn computers_are_told_from_shares() {
        assert!(is_server(r"\\nas") && is_server(r"\\nas\"));
        for other in [r"\\nas\x", r"\\", r"\\?\C:\", r"C:\", "", "::{1}"] {
            assert!(!is_server(other), "{other}");
        }
        assert_eq!(server_of(r"\\nas\a\b"), Some(r"\\nas"));
        assert_eq!(server_of(r"C:\a"), None);
    }

    #[test]
    fn crumbs_lead_to_the_folder() {
        let names = |p| crumbs(p).into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(names(r"C:\a b\c"), ["C:", "a b", "c"]);
        assert_eq!(names(r"\\nas\share\x"), ["nas", "share", "x"]);
        assert_eq!(crumbs(r"C:\a")[0].1, r"C:\");
    }

    #[test]
    fn places_survive_saving() {
        for place in [
            Place::Home,
            Place::Network,
            Place::RecycleBin,
            Place::Tag(3),
            Place::Folder(r"\\nas".into()),
            Place::Folder(r"C:\x".into()),
        ] {
            assert_eq!(Place::from_line(&place.to_line()), Some(place));
        }
        assert_eq!(Place::from_line("tag:9"), None);
        assert_eq!(
            Place::from_line("\"C:\\a\\\""),
            Some(Place::Folder(r"C:\a".into()))
        );
    }

    #[test]
    fn zip_folders_go_up_one_at_a_time() {
        let zip = |inside: &str| Place::Zip {
            file: r"C:\a.zip".into(),
            inside: inside.into(),
        };
        assert_eq!(zip("x/y/").up(), Some(zip("x/")));
        assert_eq!(zip("x/").up(), Some(zip("")));
        assert_eq!(zip("").up(), Some(Place::Folder(r"C:\".into())));
        assert_eq!(zip("x/y/").title(), "y");
    }

    #[test]
    fn within_compares_whole_names() {
        assert!(is_within(r"C:\A\b", r"c:\a") && is_within(r"C:\a", r"C:\a"));
        assert!(!is_within(r"C:\ab", r"C:\a"));
        assert!(is_within(r"C:\ab", r"C:\"));
    }
}
