//! File operations with Windows' own progress, undo and recycle bin.

use std::mem::size_of;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use crate_common::files::recycle;
use windows::core::{implement, Interface, Ref, HRESULT, PCSTR, PCWSTR, PSTR, PWSTR};
use windows::Win32::Foundation::{E_INVALIDARG, HANDLE, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::NetworkManagement::WNet::WNetConnectionDialog;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IDataObject, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Threading::{WaitForMultipleObjects, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::draw::Image;
use crate::sync::Event;
use crate::text::{from_wide, Wide};
use crate::window::{Poster, Window};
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
    /// An empty file.
    NewFile {
        inside: String,
        name: String,
    },
    /// For good, not to the recycle bin.
    Erase {
        files: Vec<String>,
    },
    /// Give each file exactly this path, one after the other. Undoing uses it.
    Put(Vec<(String, String)>),
}

/// A file that an operation moved, copied or made. `from` is empty for new
/// files. For deleted files `to` is where the recycle bin keeps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: String,
    pub to: String,
}

/// Collects what really happened, which can differ from what was asked: the
/// user may skip files or keep both.
#[implement(IFileOperationProgressSink)]
struct Results(std::sync::Arc<std::sync::Mutex<Vec<Change>>>);

impl Results {
    fn add(&self, from: Option<&IShellItem>, to: Option<&IShellItem>, result: HRESULT) {
        let path = |item: Option<&IShellItem>| {
            // SAFETY: the item is valid for this call, and `take_string` frees
            // the string.
            let name = unsafe { item?.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
            Some(crate::com::take_string(name))
        };
        if let (true, Some(to)) = (result.is_ok(), path(to)) {
            let from = path(from).unwrap_or_default();
            if let Ok(mut all) = self.0.lock() {
                all.push(Change { from, to });
            }
        }
    }
}

impl IFileOperationProgressSink_Impl for Results_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> Result<()> {
        self.add(item.as_ref(), new.as_ref(), result);
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> Result<()> {
        self.add(item.as_ref(), new.as_ref(), result);
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> Result<()> {
        self.add(item.as_ref(), new.as_ref(), result);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> Result<()> {
        self.add(item.as_ref(), new.as_ref(), result);
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> Result<()> {
        self.add(None, new.as_ref(), result);
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

fn folder(path: &str) -> Result<IShellItem> {
    let path = Wide::new(path);
    // SAFETY: `path` is live.
    unsafe { SHCreateItemFromParsingName(path.ptr(), None) }
}

/// Run an operation and wait for it. Windows shows progress and asks about
/// conflicts itself. Needs `Com::for_shell`, on a thread of its own.
///
/// Returns what happened, even if the user stopped it half way.
pub fn run(operation: &Operation) -> Result<Vec<Change>> {
    let changes = std::sync::Arc::<std::sync::Mutex<Vec<Change>>>::default();
    let sink: IFileOperationProgressSink = Results(changes.clone()).into();
    let taken = || match changes.lock() {
        Ok(mut all) => std::mem::take(&mut *all),
        Err(_) => Vec::new(),
    };
    // SAFETY: COM is ready on this thread, and names outlive their calls.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        let flags = FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_SHOWELEVATIONPROMPT;
        // Network drives have no recycle bin. Windows then asks first.
        let bin = flags | FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING;
        op.Advise(&sink)?;
        match operation {
            Operation::Copy { files, to } => {
                // Copying onto itself makes "name - Copy", as Explorer does.
                let to_long = crate::folders::long_path(to);
                let same = files.iter().any(|f| {
                    let from = crate_common::files::place::parent(&crate::folders::long_path(f));
                    from.is_some_and(|p| p.eq_ignore_ascii_case(&to_long))
                });
                let keep = if same { FOF_RENAMEONCOLLISION } else { flags };
                op.SetOperationFlags(flags | keep)?;
                op.CopyItems(&items(files)?, &folder(to)?)?;
            }
            Operation::Move { files, to } => {
                op.SetOperationFlags(flags)?;
                op.MoveItems(&items(files)?, &folder(to)?)?;
            }
            Operation::Delete { files } => {
                op.SetOperationFlags(bin)?;
                op.DeleteItems(&items(files)?)?;
            }
            Operation::Erase { files } => {
                // The caller has asked already.
                op.SetOperationFlags(FOF_NOCONFIRMATION | FOFX_SHOWELEVATIONPROMPT)?;
                op.DeleteItems(&items(files)?)?;
            }
            Operation::Rename { file, name } => {
                op.SetOperationFlags(flags)?;
                let name = Wide::new(name);
                op.RenameItem(&folder(file)?, name.ptr(), None)?;
            }
            Operation::NewFolder { inside, name } | Operation::NewFile { inside, name } => {
                op.SetOperationFlags(flags | FOF_RENAMEONCOLLISION)?;
                let name = Wide::new(name);
                let what = match operation {
                    Operation::NewFolder { .. } => crate_common::files::entry::DIRECTORY,
                    _ => 0,
                };
                op.NewItem(&folder(inside)?, what, name.ptr(), None, None)?;
            }
            Operation::Put(pairs) => {
                // One at a time: a later file may need the name of an earlier
                // one, which Windows would otherwise see as a conflict.
                let mut done = Vec::new();
                for (from, to) in pairs {
                    let one = put(from, to);
                    done.extend(taken());
                    match one {
                        Ok(changes) => done.extend(changes),
                        Err(e) if done.is_empty() => return Err(e),
                        Err(_) => break,
                    }
                }
                return Ok(done);
            }
        }
        let result = op.PerformOperations();
        let changes = taken();
        if changes.is_empty() {
            result?;
        }
        Ok(changes)
    }
}

/// Give one file a new path.
fn put(from: &str, to: &str) -> Result<Vec<Change>> {
    let split = |path: &str| {
        let path = Path::new(path);
        let folder = path.parent()?.to_string_lossy().into_owned();
        Some((folder, path.file_name()?.to_string_lossy().into_owned()))
    };
    let (Some((old, _)), Some((new, name))) = (split(from), split(to)) else {
        return Err(Error::from_hresult(E_INVALIDARG));
    };
    if old.eq_ignore_ascii_case(&new) {
        return run(&Operation::Rename {
            file: from.into(),
            name,
        });
    }
    let changes = std::sync::Arc::<std::sync::Mutex<Vec<Change>>>::default();
    let sink: IFileOperationProgressSink = Results(changes.clone()).into();
    // SAFETY: as in `run`.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        op.Advise(&sink)?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOFX_SHOWELEVATIONPROMPT | FOF_NOCONFIRMMKDIR)?;
        std::fs::create_dir_all(&new).map_err(|_| Error::from_thread())?;
        let name = Wide::new(&name);
        op.MoveItem(&folder(from)?, &folder(&new)?, name.ptr(), None)?;
        op.PerformOperations()?;
    }
    let done = changes.lock().map(|mut c| std::mem::take(&mut *c));
    Ok(done.unwrap_or_default())
}

/// Bring deleted files back. `bin` holds their places in the recycle bin.
pub fn restore(bin: &[(String, String)]) -> Result<Vec<Change>> {
    let done = run(&Operation::Put(bin.to_vec()))?;
    for (kept, _) in bin {
        // Once the file is back, the bin's own note about it is of no use.
        let back = !Path::new(kept).exists();
        if let Some(note) = recycle::partner(kept).filter(|_| back) {
            let _ = std::fs::remove_file(note);
        }
    }
    Ok(done)
}

/// Delete everything in the recycle bin. The caller has asked already.
pub fn empty_recycle_bin() -> Result<()> {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOSOUND;
    // SAFETY: a null path means every drive.
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags) }
}

/// Windows' own window with every detail about some files.
pub fn windows_properties(window: &Window, path: &str) {
    let path = Wide::new(path);
    // SAFETY: the window belongs to this thread and `path` outlives the call.
    let _ = unsafe { SHObjectProperties(Some(window.0), SHOP_FILEPATH, path.ptr(), None) };
}

/// Ask which program should open a file.
pub fn choose_program(window: &Window, path: &str) {
    let path = Wide::new(path);
    let ask = OPENASINFO {
        pcszFile: path.ptr(),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
    };
    // SAFETY: `ask` and the path it points at outlive the call.
    let _ = unsafe { SHOpenWithDialog(Some(window.0), &ask) };
}

/// Ask for a folder. `None` if the user changed their mind.
pub fn choose_folder(window: &Window) -> Option<String> {
    // SAFETY: COM is ready on threads with windows. The window belongs to this
    // one, and `take_string` frees the path.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        dialog.Show(Some(window.0)).ok()?;
        let path = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH);
        Some(crate::com::take_string(path.ok()?))
    }
}

/// Windows' own window for giving a network folder a drive letter.
pub fn map_network_drive(window: &Window) {
    const DISK: u32 = 1;
    // SAFETY: the window belongs to this thread.
    let _ = unsafe { WNetConnectionDialog(window.0, DISK) };
}

/// Change the read-only and hidden marks of a file.
pub fn set_attributes(path: &str, attributes: u32) -> Result<()> {
    let path = Wide::new(path);
    // SAFETY: `path` is live and the flags are plain values.
    unsafe { SetFileAttributesW(path.ptr(), FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
}

/// A program that says it can open a kind of file.
#[derive(Clone)]
pub struct Opener {
    pub name: String,
    /// Where its icon is, for `icons::from_path`.
    pub program: String,
    handler: IAssocHandler,
}

impl Opener {
    pub fn open(&self, files: &[String]) -> Result<()> {
        // SAFETY: both objects belong to this thread.
        unsafe { self.handler.Invoke(&data_object(files)?) }
    }
}

/// The programs that Windows suggests for an ending such as `.txt`.
pub fn openers(extension: &str) -> Vec<Opener> {
    let ending = Wide::new(&format!(".{extension}"));
    let mut found = Vec::new();
    // SAFETY: COM is ready on this thread, all out values are live locals, and
    // strings that come back are freed by `take_string`.
    unsafe {
        let Ok(list) = SHAssocEnumHandlers(ending.ptr(), ASSOC_FILTER_RECOMMENDED) else {
            return found;
        };
        while found.len() < 12 {
            let mut one = [const { None }; 1];
            let mut count = 0;
            if list.Next(&mut one, Some(&mut count)).is_err() || count == 0 {
                break;
            }
            let Some(handler) = one[0].take() else { break };
            if let (Ok(name), Ok(program)) = (handler.GetUIName(), handler.GetName()) {
                found.push(Opener {
                    name: crate::com::take_string(name),
                    program: crate::com::take_string(program),
                    handler,
                });
            }
        }
    }
    found
}

/// The menu that Windows and installed programs offer for some files, as data
/// that Crate can draw itself.
///
/// This loads other companies' shell extensions into the process, and waits for
/// them. Everything with a window uses `shell_menu::HostedMenu` instead.
pub(crate) struct ShellMenu {
    menu: IContextMenu,
    handle: HMENU,
    window: Window,
    /// Crate has its own commands for files, but not for special places.
    files: bool,
}

impl Drop for ShellMenu {
    fn drop(&mut self) {
        // SAFETY: made by `new` and destroyed once.
        let _ = unsafe { DestroyMenu(self.handle) };
    }
}

pub enum ShellEntry {
    Line,
    Item {
        text: String,
        icon: Option<Image>,
        enabled: bool,
        ticked: bool,
        then: ShellThen,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum ShellThen {
    Run(u32),
    /// Pass this to `HostedMenu::entries`.
    Open(ShellSub),
}

/// The handle of a submenu, and its position in the menu above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellSub(pub(crate) isize, pub(crate) usize);

impl ShellMenu {
    const FIRST: u32 = 1;

    pub fn new(window: &Window, paths: &[String]) -> Result<Self> {
        let ids = Ids::new(paths);
        let Some(first) = ids.0.first() else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        // SAFETY: the ids outlive every use. Child ids point into them, so
        // they are not freed separately.
        unsafe {
            let mut children = Vec::new();
            for id in &ids.0 {
                let mut child = std::ptr::null_mut();
                let _: IShellFolder = SHBindToParent(*id, Some(&mut child))?;
                children.push(child.cast_const());
            }
            let parent: IShellFolder = SHBindToParent(*first, None)?;
            let menu: IContextMenu = parent.GetUIObjectOf(window.0, &children, None)?;
            let files = paths.iter().all(|p| Path::new(p).is_absolute());
            Self::fill(window, menu, files)
        }
    }

    /// The menu for the empty part of a folder.
    pub fn background(window: &Window, folder_path: &str) -> Result<Self> {
        // SAFETY: COM is ready on this thread.
        unsafe {
            let folder: IShellFolder = folder(folder_path)?.BindToHandler(None, &BHID_SFObject)?;
            Self::fill(window, folder.CreateViewObject(window.0)?, true)
        }
    }

    fn fill(window: &Window, menu: IContextMenu, files: bool) -> Result<Self> {
        // SAFETY: the menu handle is owned by the value that is returned.
        unsafe {
            let made = Self {
                menu,
                handle: CreatePopupMenu()?,
                window: *window,
                files,
            };
            made.menu
                .QueryContextMenu(made.handle, 0, Self::FIRST, 0x7fff, CMF_NORMAL)
                .ok()?;
            Ok(made)
        }
    }

    /// What is in the menu, or in one of its submenus.
    pub fn entries(&self, of: Option<ShellSub>) -> Vec<ShellEntry> {
        let handle = match of {
            None => self.handle,
            Some(ShellSub(raw, position)) => {
                let handle = HMENU(raw as *mut _);
                // Extensions fill their submenus when they are about to open.
                self.announce(handle, position);
                handle
            }
        };
        // SAFETY: a stale handle has no items.
        let count = unsafe { GetMenuItemCount(Some(handle)) }.max(0);
        let mut entries: Vec<ShellEntry> = Vec::new();
        let found = (0..count as u32).filter_map(|i| Self::entry(handle, i));
        for entry in without_doubles(found.collect()) {
            match &entry {
                // Leaving things out can leave two lines next to each other.
                ShellEntry::Line if matches!(entries.last(), None | Some(ShellEntry::Line)) => {}
                ShellEntry::Item { enabled, then, .. } if self.is_ours(*enabled, *then) => {}
                _ => entries.push(entry),
            }
        }
        if matches!(entries.last(), Some(ShellEntry::Line)) {
            entries.pop();
        }
        entries
    }

    /// Whether Crate's own menus have this command already.
    fn is_ours(&self, enabled: bool, then: ShellThen) -> bool {
        let ShellThen::Run(id) = then else {
            return false;
        };
        if !self.files {
            return false;
        }
        match self.verb(id).as_deref() {
            Some(
                "open" | "opennewwindow" | "cut" | "copy" | "copyaspath" | "delete" | "rename"
                | "properties",
            ) => true,
            Some("paste" | "pastelink") => !enabled,
            _ => false,
        }
    }

    /// The fixed name of a command, which is the same in every language.
    fn verb(&self, id: u32) -> Option<String> {
        let offset = id.checked_sub(Self::FIRST)? as usize;
        let mut name = [0u16; 128];
        let room = name.len() as u32 - 1;
        // SAFETY: the buffer is one longer than the length that is passed, so
        // it always ends in a zero.
        unsafe {
            let buffer = PSTR(name.as_mut_ptr().cast());
            self.menu
                .GetCommandString(offset, GCS_VERBW, None, buffer, room)
        }
        .ok()?;
        Some(from_wide(&name).to_lowercase()).filter(|n| !n.is_empty())
    }

    fn announce(&self, handle: HMENU, position: usize) {
        let (w, l) = (WPARAM(handle.0 as usize), LPARAM(position as isize));
        // SAFETY: the message carries a menu that lives as long as `self`.
        unsafe {
            if let Ok(menu) = self.menu.cast::<IContextMenu3>() {
                let mut answer = Default::default();
                let _ = menu.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, Some(&mut answer));
            } else if let Ok(menu) = self.menu.cast::<IContextMenu2>() {
                let _ = menu.HandleMenuMsg(WM_INITMENUPOPUP, w, l);
            }
        }
    }

    fn entry(handle: HMENU, position: u32) -> Option<ShellEntry> {
        let mut text = [0u16; 512];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            cch: text.len() as u32,
            ..Default::default()
        };
        // SAFETY: `info` and the buffer it points at are live locals.
        unsafe { GetMenuItemInfoW(handle, position, true, &mut info) }.ok()?;
        if info.fType.contains(MFT_SEPARATOR) {
            return Some(ShellEntry::Line);
        }
        let text = without_marks(&from_wide(&text));
        if text.is_empty() {
            // Drawn by its owner, which Crate cannot do.
            return None;
        }
        // Small and negative values are numbers of built-in pictures.
        let bitmap = info.hbmpItem;
        let icon = (bitmap.0 as isize > 16)
            .then(|| crate::icons::from_bitmap(bitmap))
            .flatten();
        Some(ShellEntry::Item {
            text,
            icon,
            enabled: info.fState.0 & MFS_GRAYED.0 == 0,
            ticked: info.fState.contains(MFS_CHECKED),
            then: if info.hSubMenu.is_invalid() {
                ShellThen::Run(info.wID)
            } else {
                ShellThen::Open(ShellSub(info.hSubMenu.0 as isize, position as usize))
            },
        })
    }

    pub fn run(&self, id: u32) -> Result<()> {
        let Some(offset) = id.checked_sub(Self::FIRST) else {
            return Ok(());
        };
        // Documented: a small number here is a menu offset, not a string.
        self.invoke(PCSTR(offset as usize as *const u8))
    }

    /// Run a command by its fixed name, such as `eject`.
    pub fn run_named(&self, verb: &str) -> Result<()> {
        let verb: Vec<u8> = verb.bytes().chain([0]).collect();
        self.invoke(PCSTR(verb.as_ptr()))
    }

    fn invoke(&self, verb: PCSTR) -> Result<()> {
        let command = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: self.window.0,
            lpVerb: verb,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `command` and the verb outlive the call.
        unsafe { self.menu.InvokeCommand(&command) }
    }
}

/// Programs with an entry for the short menu of Windows 11 often have an older
/// one for the long menu too, and Windows lists both. Keep the last, which is
/// the older one: it does not depend on yet another process.
fn without_doubles(entries: Vec<ShellEntry>) -> Vec<ShellEntry> {
    let name = |e: &ShellEntry| match e {
        ShellEntry::Item {
            text,
            enabled: true,
            then: ShellThen::Run(_),
            ..
        } => Some(text.clone()),
        _ => None,
    };
    let names: Vec<Option<String>> = entries.iter().map(name).collect();
    let mut at = 0;
    let mut entries = entries;
    entries.retain(|_| {
        at += 1;
        names[at - 1].is_none() || !names[at..].contains(&names[at - 1])
    });
    entries
}

/// Menu texts mark their shortcut letter with `&`, and write `&` as `&&`. A
/// tab comes before the shortcut keys.
fn without_marks(text: &str) -> String {
    let text = text.split('\t').next().unwrap_or_default();
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
        } else if let Some(next) = chars.next() {
            out.push(next);
        }
    }
    out
}

/// Tells a window when something in a folder changes, until it is dropped.
pub struct Watch(std::sync::Arc<Event>);

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.set();
    }
}

impl Watch {
    /// Post `value` whenever a file in `folder` is added, removed, renamed or
    /// written to.
    pub fn new(folder: &str, poster: Poster, value: usize) -> Result<Watch> {
        let stop = std::sync::Arc::new(Event::unnamed()?);
        let (folder, own) = (folder.to_string(), stop.clone());
        std::thread::spawn(move || {
            let folder = Wide::new(&folder);
            let what = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_DIR_NAME
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_ATTRIBUTES
                | FILE_NOTIFY_CHANGE_LAST_WRITE;
            // SAFETY: `folder` is live, and the handle is closed exactly once.
            // Opening it here keeps a slow network folder off the window.
            unsafe {
                let Ok(handle) = FindFirstChangeNotificationW(folder.ptr(), false, what) else {
                    return;
                };
                let both = [handle, own.raw()];
                while WaitForMultipleObjects(&both, false, INFINITE) == WAIT_OBJECT_0 {
                    poster.post(value);
                    // Copying a large file reports every write.
                    if WaitForSingleObject(own.raw(), 200) == WAIT_OBJECT_0
                        || FindNextChangeNotification(handle).is_err()
                    {
                        break;
                    }
                }
                let _ = FindCloseChangeNotification(handle);
            }
        });
        Ok(Watch(stop))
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
