//! Installed apps, which app a window belongs to, and starting apps.
//! Everything here can block, so keep it off user interface threads.

use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, PROPERTYKEY};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    ApplicationDocumentLists, BHID_EnumItems, FOLDERID_AppsFolder, IApplicationDocumentLists,
    IEnumShellItems, IShellItem, IShellItem2, IShellLinkW, SHGetKnownFolderItem, ADLT_RECENT,
    KF_FLAG_DEFAULT, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

use crate::com::take_string;
use crate::process;
use crate::shell::{self, AppWindow};
use crate::text::{from_wide, Wide};
use crate::Result;

/// PKEY_AppUserModel_ID, documented in propkey.h.
pub(crate) const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};
/// PKEY_Link_TargetParsingPath, documented in propkey.h.
const LINK_TARGET: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xB9B4B3FC_2B51_4A42_B5D8_324146AFCF25),
    pid: 2,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// What identifies the app: its AppUserModelID, or a path.
    pub id: String,
    /// The program behind it, for ordinary desktop apps.
    pub program: Option<String>,
}

/// A path such as `C:\x.exe`, rather than an AppUserModelID.
pub fn is_path(id: &str) -> bool {
    id.as_bytes().get(1) == Some(&b':') || id.starts_with(r"\\")
}

/// What to hand to the shell to get this app's icon or start it.
pub fn address(id: &str) -> String {
    if is_path(id) {
        id.to_string()
    } else {
        format!(r"shell:AppsFolder\{id}")
    }
}

/// Every app in the Start menu, Store apps included. Needs `Com::for_shell`.
pub fn installed() -> Vec<App> {
    let mut apps = from_apps_folder().unwrap_or_default();
    if apps.is_empty() {
        apps = from_start_menu();
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn from_apps_folder() -> Result<Vec<App>> {
    let mut apps = Vec::new();
    // SAFETY: COM is ready on this thread, all out values are live locals, and
    // strings that come back are freed by `take_string`.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut batch = [const { None }; 1];
            let mut count = 0;
            if items.Next(&mut batch, Some(&mut count)).is_err() || count == 0 {
                return Ok(apps);
            }
            let Some(item) = batch[0].take() else {
                return Ok(apps);
            };
            let item: IShellItem = item;
            let (Ok(name), Ok(id)) = (
                item.GetDisplayName(SIGDN_NORMALDISPLAY),
                item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING),
            ) else {
                continue;
            };
            let program = item
                .cast::<IShellItem2>()
                .and_then(|i| i.GetString(&LINK_TARGET))
                .ok()
                .map(take_string);
            let (name, id) = (take_string(name), take_string(id));
            // Web links live here too. They are not apps.
            if !id.starts_with("http") {
                apps.push(App { name, id, program });
            }
        }
    }
}

/// The plain way: shortcut files in the two Start menu folders.
fn from_start_menu() -> Vec<App> {
    fn walk(folder: &std::path::Path, depth: u32, apps: &mut Vec<App>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 6 {
                    walk(&path, depth + 1, apps);
                }
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                if let Some(name) = path.file_stem() {
                    apps.push(App {
                        name: name.to_string_lossy().into_owned(),
                        id: path.to_string_lossy().into_owned(),
                        program: None,
                    });
                }
            }
        }
    }
    let mut apps = Vec::new();
    for base in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(base) {
            let folder = std::path::Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs");
            walk(&folder, 0, &mut apps);
        }
    }
    apps
}

/// The identity a window or its process has declared, if any.
fn declared_id(window: AppWindow) -> Option<String> {
    let hwnd: HWND = window.hwnd();
    // SAFETY: COM is ready on this thread. The variant is a live local that
    // frees itself, and the string is freed by `take_string`.
    let from_window = unsafe {
        SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd)
            .and_then(|store| store.GetValue(&APP_ID))
            .and_then(|value| PropVariantToStringAlloc(&value))
            .map(take_string)
    };
    if let Some(id) = from_window.ok().filter(|id| !id.is_empty()) {
        return Some(id);
    }
    if cfg!(feature = "wine") {
        return None;
    }
    let handle = process::open(window.process())?;
    let mut buffer = [0u16; 256];
    let mut len = buffer.len() as u32;
    // SAFETY: `len` holds the capacity of `buffer` on entry.
    let status = unsafe {
        GetApplicationUserModelId(handle.raw(), &mut len, Some(PWSTR(buffer.as_mut_ptr())))
    };
    (status == ERROR_SUCCESS).then(|| from_wide(&buffer))
}

/// Which app a window belongs to: an id from `installed` where possible, else
/// the path of its program.
pub fn identify(window: AppWindow, apps: &[App]) -> Option<String> {
    if let Some(id) = declared_id(window) {
        return Some(id);
    }
    let program = process::image_path(window.process())?
        .to_string_lossy()
        .into_owned();
    let known = apps.iter().find(|a| {
        a.program
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(&program))
    });
    Some(known.map_or(program, |a| a.id.clone()))
}

/// A name to show for an app that is not in the Start menu.
pub fn fallback_name(id: &str) -> String {
    let file = id.rsplit('\\').next().unwrap_or(id);
    file.strip_suffix(".exe").unwrap_or(file).to_string()
}

/// Start an app, optionally with files to open.
pub fn launch(app: &App, files: &[String]) -> Result<()> {
    let program = app
        .program
        .as_deref()
        .or_else(|| is_path(&app.id).then_some(app.id.as_str()));
    match (files.is_empty(), program) {
        (true, _) => shell::open(&address(&app.id)),
        (false, Some(program)) => {
            let arguments: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
            shell::open_with(program, &arguments.join(" "))
        }
        (false, None) => open_in_store_app(&app.id, files),
    }
}

fn open_in_store_app(id: &str, files: &[String]) -> Result<()> {
    use windows::Win32::System::Com::CLSCTX_LOCAL_SERVER;
    use windows::Win32::UI::Shell::{
        ApplicationActivationManager, IApplicationActivationManager, IShellItemArray,
        SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem,
    };
    // SAFETY: COM is ready on this thread and all strings outlive their calls.
    unsafe {
        let manager: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        let id = Wide::new(id);
        for file in files {
            let file = Wide::new(file);
            let item: IShellItem = SHCreateItemFromParsingName(file.ptr(), None)?;
            let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item)?;
            manager.ActivateForFile(id.ptr(), &items, windows::core::w!("open"))?;
        }
    }
    Ok(())
}

/// Files recently opened with an app, for its jump list.
///
/// Apps can also add tasks of their own to a jump list. Windows offers no
/// documented way to read those, so they are not included.
pub fn recent_files(id: &str, most: u32) -> Vec<String> {
    let id = Wide::new(id);
    // SAFETY: COM is ready on this thread, `id` outlives its call, and the
    // strings that come back are freed by `take_string`.
    let found: Result<Vec<String>> = unsafe {
        (|| {
            let lists: IApplicationDocumentLists =
                CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
            lists.SetAppID(id.ptr())?;
            let items: IObjectArray = lists.GetList(ADLT_RECENT, most)?;
            let mut files = Vec::new();
            for i in 0..items.GetCount()? {
                if let Ok(item) = items.GetAt::<IShellItem>(i) {
                    if let Ok(path) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                        files.push(take_string(path));
                    }
                } else if let Ok(link) = items.GetAt::<IShellLinkW>(i) {
                    let mut path = [0u16; 1024];
                    if link.GetPath(&mut path, std::ptr::null_mut(), 0).is_ok() {
                        files.push(from_wide(&path));
                    }
                }
            }
            files.retain(|f| !f.is_empty());
            Ok(files)
        })()
    };
    found.unwrap_or_default()
}
