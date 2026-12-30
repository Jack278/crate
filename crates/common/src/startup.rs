//! Startup apps. Explorer normally launches these, so Crate has to do it.

/// Whether Task Manager's "Startup apps" page has this entry switched on.
///
/// UNDOCUMENTED: the `StartupApproved` values are 12-byte blobs. In practice an
/// even first byte means enabled and an odd one means disabled. A missing or
/// empty value means the user never changed the entry, so it is enabled.
pub fn is_approved(blob: Option<&[u8]>) -> bool {
    match blob.and_then(|b| b.first()) {
        Some(first) => first & 1 == 0,
        None => true,
    }
}

/// Files in a Startup folder that must not be launched.
pub fn is_launchable_file(name: &str) -> bool {
    !name.eq_ignore_ascii_case("desktop.ini")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_follows_the_first_byte() {
        assert!(is_approved(None));
        assert!(is_approved(Some(&[])));
        assert!(is_approved(Some(&[2, 0, 0, 0])));
        assert!(is_approved(Some(&[6, 0, 0, 0])));
        assert!(!is_approved(Some(&[3, 0, 0, 0])));
        assert!(!is_approved(Some(&[7, 0, 0, 0])));
    }

    #[test]
    fn desktop_ini_is_skipped() {
        assert!(!is_launchable_file("Desktop.ini"));
        assert!(is_launchable_file("Backup.lnk"));
    }
}
