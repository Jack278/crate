//! Computers on the network and what they share. Asking a computer that is
//! away takes seconds, so keep all of this off user interface threads.

use std::io;
use std::mem::size_of;
use std::time::Duration;

use crate_common::files::entry::{Entry, Extra, DIRECTORY};
use crate_common::files::place::{is_server, leaf, server_of};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_LOGON_FAILURE, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, HANDLE,
    NO_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    WNetAddConnection3W, WNetCloseEnum, WNetEnumResourceW, WNetOpenEnumW, CONNECT_INTERACTIVE,
    CONNECT_TEMPORARY, NETRESOURCEW, NET_RESOURCE_SCOPE, RESOURCETYPE_ANY, RESOURCETYPE_DISK,
    RESOURCEUSAGE_CONTAINER, RESOURCE_CONNECTED, RESOURCE_GLOBALNET, RESOURCE_REMEMBERED,
    WNET_OPEN_ENUM_USAGE,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_NetworkFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem,
    KF_FLAG_DEFAULT, SIGDN_DESKTOPABSOLUTEPARSING,
};

use crate::com::take_string;
use crate::text::{from_wide_ptr, Wide};
use crate::Result;

/// An open list, closed when dropped.
struct List(HANDLE);

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: we own the handle and this is its last use.
        let _ = unsafe { WNetCloseEnum(self.0) };
    }
}

/// Names such as `\\server\share`, from Windows' list of network places.
fn places(scope: NET_RESOURCE_SCOPE, inside: Option<&str>) -> io::Result<Vec<String>> {
    let check = |code: windows::Win32::Foundation::WIN32_ERROR| match code {
        NO_ERROR => Ok(()),
        code => Err(io::Error::from_raw_os_error(code.0 as i32)),
    };
    let mut name = inside.map(Wide::new);
    let container = name.as_mut().map(|name| NETRESOURCEW {
        dwScope: scope,
        dwType: RESOURCETYPE_DISK,
        dwUsage: RESOURCEUSAGE_CONTAINER.0,
        lpRemoteName: name.mut_ptr(),
        ..Default::default()
    });
    let mut handle = HANDLE::default();
    // SAFETY: `container` and the name it points at outlive the call, and
    // `handle` is a live local.
    check(unsafe {
        WNetOpenEnumW(
            scope,
            RESOURCETYPE_DISK,
            WNET_OPEN_ENUM_USAGE(0),
            container.as_ref().map(|c| c as *const _),
            &mut handle,
        )
    })?;
    let list = List(handle);
    let mut found = Vec::new();
    // Aligned for the structures that Windows writes at the start.
    let mut buffer = vec![0u64; 2048];
    loop {
        let (mut count, mut bytes) = (u32::MAX, (buffer.len() * 8) as u32);
        // SAFETY: `bytes` is the size of `buffer`, and both counts are live.
        let code = unsafe {
            WNetEnumResourceW(list.0, &mut count, buffer.as_mut_ptr().cast(), &mut bytes)
        };
        match code {
            ERROR_NO_MORE_ITEMS => return Ok(found),
            // Not even one fits. `bytes` says how much it takes.
            ERROR_MORE_DATA if bytes as usize > buffer.len() * 8 => {
                buffer = vec![0; (bytes as usize).div_ceil(8)];
                continue;
            }
            code => check(code)?,
        }
        let count = (count as usize).min(buffer.len() * 8 / size_of::<NETRESOURCEW>());
        // SAFETY: Windows wrote `count` structures to the start of the buffer,
        // and their texts to the rest of it. It is not touched meanwhile.
        unsafe {
            let all = std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count);
            found.extend(
                all.iter()
                    .filter(|r| !r.lpRemoteName.is_null())
                    .map(|r| from_wide_ptr(r.lpRemoteName.0)),
            );
        }
        if count == 0 {
            return Ok(found);
        }
    }
}

fn entry(path: &str, kind: &'static str) -> Entry {
    Entry {
        name: leaf(path).to_string(),
        path: Some(path.into()),
        attributes: DIRECTORY,
        extra: Some(Box::new(Extra::Network(kind))),
        ..Entry::default()
    }
}

/// A computer, without asking whether it is there.
pub fn computer(path: &str) -> Entry {
    entry(path, "Computer")
}

/// The folders a computer shares.
pub fn shares(server: &str) -> io::Result<Vec<Entry>> {
    Ok(places(RESOURCE_GLOBALNET, Some(server))?
        .iter()
        // Those that end in $ are not meant to be seen.
        .filter(|path| !path.ends_with('$') && !is_server(path))
        .map(|path| entry(path, "Shared folder"))
        .collect())
}

/// How often to ask again, and for how long: computers answer one by one.
const ASK_EVERY: Duration = Duration::from_millis(1500);
const ASK_TIMES: u32 = 6;

/// Every computer Windows knows of. `partly` gets what is known so far each
/// time there is more, and returns false to stop. Needs `Com::for_shell`.
pub fn computers(mut partly: impl FnMut(&[Entry]) -> bool) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    let add = |all: &mut Vec<Entry>, path: &str| {
        let known = |e: &Entry| {
            e.path
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(path))
        };
        if !all.iter().any(known) {
            all.push(computer(path));
        }
    };
    for scope in [RESOURCE_CONNECTED, RESOURCE_REMEMBERED] {
        for path in places(scope, None).unwrap_or_default() {
            if let Some(server) = server_of(&path) {
                add(&mut all, server);
            }
        }
    }
    for round in 0..ASK_TIMES {
        if round > 0 {
            std::thread::sleep(ASK_EVERY);
        }
        // Also tells whether anybody still waits for this.
        if !partly(&all) {
            break;
        }
        for path in discovered().unwrap_or_default() {
            // Media players and printers are in the same list.
            if is_server(&path) {
                add(&mut all, &path);
            }
        }
    }
    all
}

/// The paths in Windows' own Network folder.
fn discovered() -> Result<Vec<String>> {
    let mut paths = Vec::new();
    // SAFETY: COM is ready on this thread, all out values are live locals, and
    // `take_string` frees the texts.
    unsafe {
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_NetworkFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut batch = [const { None::<IShellItem> }; 1];
            let mut count = 0;
            if items.Next(&mut batch, Some(&mut count)).is_err() || count == 0 {
                return Ok(paths);
            }
            let Some(item) = batch[0].take() else {
                return Ok(paths);
            };
            if let Ok(path) = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) {
                paths.push(take_string(path));
            }
        }
    }
}

/// Whether a computer wants to know who is asking.
pub fn wants_sign_in(path: &str, e: &io::Error) -> bool {
    /// ERROR_INVALID_PASSWORD, which some file servers send.
    const WRONG_PASSWORD: i32 = 86;
    let code = e.raw_os_error();
    // Inside a share it is about this one folder, and no password helps.
    let top = path.starts_with(r"\\") && path.matches('\\').count() <= 3;
    top && (code == Some(WRONG_PASSWORD)
        || code == Some(ERROR_ACCESS_DENIED.0 as i32)
        || code == Some(ERROR_LOGON_FAILURE.0 as i32))
}

/// Let Windows ask for a name and a password in its own window. Crate never
/// sees them. True once the computer has let the user in.
pub fn sign_in(path: &str) -> bool {
    // A connection needs a share, and every computer has this one.
    let share = match is_server(path) {
        true => format!(r"{path}\IPC$"),
        false => path.to_string(),
    };
    let mut share = Wide::new(&share);
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_ANY,
        lpRemoteName: share.mut_ptr(),
        ..Default::default()
    };
    // SAFETY: `resource` and the name it points at outlive the call.
    let code = unsafe {
        WNetAddConnection3W(
            None,
            &resource,
            None,
            None,
            CONNECT_INTERACTIVE | CONNECT_TEMPORARY,
        )
    };
    code == NO_ERROR
}
