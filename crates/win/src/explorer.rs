//! File Explorer windows that other programs open, so that Crate's file
//! manager can take their place. Explorer itself is never changed.

use std::path::Path;

use windows::core::Interface;
use windows::Win32::System::Com::{CoCreateInstance, IDispatch, CLSCTX_ALL};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellFolderViewDual, IShellWindows, IWebBrowser2, PathCreateFromUrlW, ShellWindows,
};

use crate::registry::{self, Hive};
use crate::shell::AppWindow;
use crate::text::{from_wide, Wide};
use crate::Result;

/// A File Explorer window that shows a real folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderWindow {
    pub window: isize,
    pub folder: String,
    /// What the program that opened it wanted to point out.
    pub selected: Option<String>,
}

/// Every open File Explorer window. Needs `Com::for_shell`.
pub fn folder_windows() -> Result<Vec<FolderWindow>> {
    let mut found = Vec::new();
    // SAFETY: COM is ready on this thread, and all values are owned locals.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        for i in 0..windows.Count()? {
            if let Ok(one) = windows.Item(&VARIANT::from(i)) {
                found.extend(describe(&one).ok().flatten());
            }
        }
    }
    Ok(found)
}

fn describe(window: &IDispatch) -> Result<Option<FolderWindow>> {
    // SAFETY: as in `folder_windows`.
    unsafe {
        let browser: IWebBrowser2 = window.cast()?;
        let url = from_wide(&browser.LocationURL()?);
        let Some(folder) = from_url(&url) else {
            return Ok(None);
        };
        let selected = browser
            .Document()
            .and_then(|d| d.cast::<IShellFolderViewDual>())
            .and_then(|view| view.SelectedItems())
            .and_then(|items| items.Item(&VARIANT::from(0)))
            .and_then(|item| item.Path())
            .map(|path| from_wide(&path));
        Ok(Some(FolderWindow {
            window: browser.HWND()?.0,
            folder,
            selected: selected.ok().filter(|s| !s.is_empty()),
        }))
    }
}

fn from_url(url: &str) -> Option<String> {
    if !url.to_ascii_lowercase().starts_with("file:") {
        return None;
    }
    let url = Wide::new(url);
    let mut path = [0u16; 2048];
    let mut length = path.len() as u32;
    // SAFETY: `url` is live, and `length` holds the capacity of `path`.
    unsafe {
        PathCreateFromUrlW(
            url.ptr(),
            windows::core::PWSTR(path.as_mut_ptr()),
            &mut length,
            0,
        )
    }
    .ok()?;
    Some(from_wide(&path))
}

/// Whether a window belongs to File Explorer and shows a folder.
pub fn is_folder_window(window: AppWindow) -> bool {
    let mut class = [0u16; 32];
    // SAFETY: the buffer's length travels with it.
    let len = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetClassNameW(window.hwnd(), &mut class)
    };
    from_wide(&class[..len.max(0) as usize]) == "CabinetWClass"
}

const CLASSES: &str = r"Software\Classes";
const VERB: &str = "crate";
/// What was the default before, for each kind of folder.
const BEFORE: &str = r"Software\Crate\FolderVerbs";
const KINDS: [&str; 2] = ["Directory", "Drive"];

/// Open folders with Crate when any program asks Windows to open one. Only for
/// this user, and undone by `give_back_folders`.
pub fn take_folders(files_exe: &Path) -> Result<()> {
    for kind in KINDS {
        let shell = format!(r"{CLASSES}\{kind}\shell");
        let before = registry::read_string(Hive::CurrentUser, &shell, "");
        if let Some(before) = before.filter(|b| !b.is_empty() && b != VERB) {
            registry::write_user_string(BEFORE, kind, &before)?;
        }
        let verb = format!(r"{shell}\{VERB}");
        registry::write_user_string(&verb, "", "Open in Crate Files")?;
        let command = format!("\"{}\" \"%1\"", files_exe.display());
        registry::write_user_string(&format!(r"{verb}\command"), "", &command)?;
        // Last, so that the default never names a verb without a command.
        registry::write_user_string(&shell, "", VERB)?;
    }
    Ok(())
}

pub fn give_back_folders() -> Result<()> {
    for kind in KINDS {
        let shell = format!(r"{CLASSES}\{kind}\shell");
        if registry::read_string(Hive::CurrentUser, &shell, "").as_deref() == Some(VERB) {
            match registry::read_string(Hive::CurrentUser, BEFORE, kind) {
                Some(before) => registry::write_user_string(&shell, "", &before)?,
                None => registry::delete_user_value(&shell, "")?,
            }
        }
        registry::delete_user_key(&format!(r"{shell}\{VERB}"))?;
    }
    registry::delete_user_key(BEFORE)
}

/// Open folders in the Crate that is running now, or in Explorer again.
pub fn use_folders(on: bool) -> Result<()> {
    if on {
        take_folders(&crate::process::sibling(crate_common::names::FILES_EXE)?)
    } else {
        give_back_folders()
    }
}

/// Whether folders open in Crate now.
pub fn has_folders() -> bool {
    KINDS.iter().all(|kind| {
        let shell = format!(r"{CLASSES}\{kind}\shell");
        registry::read_string(Hive::CurrentUser, &shell, "").as_deref() == Some(VERB)
    })
}
