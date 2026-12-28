//! File operations with Windows' own progress, undo and recycle bin.

use std::mem::size_of;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IDataObject, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, FileOperation, IContextMenu, IFileOperation, IShellFolder, IShellItem,
    IShellItemArray, SHBindToParent, SHCreateItemFromParsingName,
    SHCreateShellItemArrayFromIDLists, SHParseDisplayName, CMF_CANRENAME, CMF_NORMAL,
    CMINVOKECOMMANDINFO, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO,
    FOF_RENAMEONCOLLISION, GCS_VERBW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, SetForegroundWindow, TrackPopupMenu, SW_SHOWNORMAL, TPM_RETURNCMD,
};

use crate::text::{from_wide, Wide};
use crate::window::{cursor, Poster, Window};
use crate::{Error, Result};

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub directory: bool,
}

/// Visible files and folders, sorted by name with folders first.
pub fn list(folder: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if meta.file_attributes() & (HIDDEN | SYSTEM) != 0 {
                return None;
            }
            Some(Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                path: e.path().to_string_lossy().into_owned(),
                directory: meta.is_dir(),
            })
        })
        .collect();
    entries.sort_by_key(|e| (!e.directory, e.name.to_lowercase()));
    entries
}

/// Item ids for a set of paths. Paths that no longer exist are skipped.
struct Ids(Vec<*mut ITEMIDLIST>);

impl Ids {
    fn new(paths: &[String]) -> Self {
        Self(
            paths
                .iter()
                .filter_map(|p| {
                    let p = Wide::new(p);
                    let mut id = std::ptr::null_mut();
                    // SAFETY: `p` is live and we own the id that comes back.
                    unsafe { SHParseDisplayName(p.ptr(), None, &mut id, 0, None) }.ok()?;
                    (!id.is_null()).then_some(id)
                })
                .collect(),
        )
    }

    fn all(&self) -> Vec<*const ITEMIDLIST> {
        self.0.iter().map(|p| p.cast_const()).collect()
    }
}

impl Drop for Ids {
    fn drop(&mut self) {
        for id in &self.0 {
            // SAFETY: each id came from SHParseDisplayName and is freed once.
            unsafe { CoTaskMemFree(Some((*id).cast())) };
        }
    }
}

fn items(paths: &[String]) -> Result<IShellItemArray> {
    let ids = Ids::new(paths);
    // SAFETY: the ids outlive the call, which copies them.
    unsafe { SHCreateShellItemArrayFromIDLists(&ids.all()) }
}

pub(crate) fn data_object(paths: &[String]) -> Result<IDataObject> {
    // SAFETY: COM is ready on this thread.
    unsafe { items(paths)?.BindToHandler(None, &BHID_DataObject) }
}

#[derive(Debug, Clone)]
pub enum Operation {
    Copy {
        files: Vec<String>,
        to: String,
    },
    Move {
        files: Vec<String>,
        to: String,
    },
    /// To the recycle bin.
    Delete {
        files: Vec<String>,
    },
    Rename {
        file: String,
        name: String,
    },
    NewFolder {
        inside: String,
        name: String,
    },
}

fn folder(path: &str) -> Result<IShellItem> {
    let path = Wide::new(path);
    // SAFETY: `path` is live.
    unsafe { SHCreateItemFromParsingName(path.ptr(), None) }
}

/// Run an operation and wait for it. Windows shows progress and asks about
/// conflicts itself. Needs `Com::for_shell`, on a thread of its own.
pub fn run(operation: &Operation) -> Result<()> {
    // SAFETY: COM is ready on this thread, and names outlive their calls.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        let mut flags = FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE;
        match operation {
            Operation::Copy { files, to } => {
                // Copying onto itself makes "name - Copy", as Explorer does.
                let same = files
                    .iter()
                    .any(|f| Path::new(f).parent() == Some(Path::new(to)));
                if same {
                    flags |= FOF_RENAMEONCOLLISION;
                }
                op.SetOperationFlags(flags)?;
                op.CopyItems(&items(files)?, &folder(to)?)?;
            }
            Operation::Move { files, to } => {
                op.SetOperationFlags(flags)?;
                op.MoveItems(&items(files)?, &folder(to)?)?;
            }
            Operation::Delete { files } => {
                op.SetOperationFlags(flags)?;
                op.DeleteItems(&items(files)?)?;
            }
            Operation::Rename { file, name } => {
                op.SetOperationFlags(flags)?;
                let name = Wide::new(name);
                op.RenameItem(&folder(file)?, name.ptr(), None)?;
            }
            Operation::NewFolder { inside, name } => {
                op.SetOperationFlags(flags | FOF_RENAMEONCOLLISION)?;
                let name = Wide::new(name);
                const DIRECTORY: u32 = 0x10;
                op.NewItem(&folder(inside)?, DIRECTORY, name.ptr(), None, None)?;
            }
        }
        op.PerformOperations()
    }
}

/// What the user picked in a file's menu that the caller has to do itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuChoice {
    Handled,
    Rename,
}

/// Show the normal Windows menu for some files at the mouse.
///
/// This loads other companies' shell extensions into the process, which is why
/// the desktop is separate from the taskbar.
pub fn context_menu(window: &Window, paths: &[String]) -> Result<MenuChoice> {
    const FIRST: u32 = 1;
    let ids = Ids::new(paths);
    let Some(first) = ids.0.first() else {
        return Ok(MenuChoice::Handled);
    };
    // SAFETY: the ids outlive every use. Child ids point into them, so they are
    // not freed separately. The menu is destroyed before returning.
    unsafe {
        let mut children = Vec::new();
        for id in &ids.0 {
            let mut child = std::ptr::null_mut();
            let _: IShellFolder = SHBindToParent(*id, Some(&mut child))?;
            children.push(child.cast_const());
        }
        let parent: IShellFolder = SHBindToParent(*first, None)?;
        let shell_menu: IContextMenu = parent.GetUIObjectOf(window.0, &children, None)?;
        let menu = CreatePopupMenu()?;
        let filled =
            shell_menu.QueryContextMenu(menu, 0, FIRST, 0x7fff, CMF_NORMAL | CMF_CANRENAME);
        let (x, y) = cursor();
        let _ = SetForegroundWindow(window.0);
        let chosen = if filled.is_ok() {
            TrackPopupMenu(menu, TPM_RETURNCMD, x, y, None, window.0, None).0 as u32
        } else {
            0
        };
        let _ = DestroyMenu(menu);
        if chosen < FIRST {
            return Ok(MenuChoice::Handled);
        }
        let verb = (chosen - FIRST) as usize;
        // Renaming happens in our own text box, so the shell cannot do it.
        let mut name = [0u16; 64];
        let named = shell_menu.GetCommandString(
            verb,
            GCS_VERBW,
            None,
            windows::core::PSTR(name.as_mut_ptr().cast()),
            name.len() as u32,
        );
        if named.is_ok() && from_wide(&name).eq_ignore_ascii_case("rename") {
            return Ok(MenuChoice::Rename);
        }
        let command = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: window.0,
            // Documented: a small number here is a menu offset, not a string.
            lpVerb: PCSTR(verb as *const u8),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        shell_menu.InvokeCommand(&command)?;
        Ok(MenuChoice::Handled)
    }
}

/// Post `value` whenever something in `folder` is added, removed or renamed.
/// The thread sleeps until Windows reports a change.
pub fn watch(folder: &Path, poster: Poster, value: usize) {
    let folder = folder.to_string_lossy().into_owned();
    std::thread::spawn(move || -> Result<()> {
        let folder = Wide::new(&folder);
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;
        // SAFETY: `folder` is live, and the handle is closed exactly once.
        unsafe {
            let handle: HANDLE = FindFirstChangeNotificationW(folder.ptr(), false, what)?;
            while WaitForSingleObject(handle, INFINITE) == WAIT_OBJECT_0 {
                poster.post(value);
                if FindNextChangeNotification(handle).is_err() {
                    break;
                }
            }
            let _ = FindCloseChangeNotification(handle);
        }
        Err(Error::from_thread())
    });
}

/// The user's desktop folder and the one shared by everybody.
pub fn desktop_folders() -> Vec<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_PublicDesktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    };
    [FOLDERID_Desktop, FOLDERID_PublicDesktop]
        .iter()
        .filter_map(|id| {
            // SAFETY: the id is a constant, and `take_string` frees the result.
            let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
            Some(crate::com::take_string(path).into())
        })
        .collect()
}

// Keeps the cast helper trait in use for both pointer kinds above.
const _: fn(&IFileOperation) -> *mut core::ffi::c_void = Interface::as_raw;
