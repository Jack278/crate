//! Checks for the risks listed in the design brief. Used by `crate-probe`.

use std::mem::size_of;

use crate_common::layout::Rect;
use windows::core::w;
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList,
    WlanOpenHandle, WLAN_AVAILABLE_NETWORK_LIST, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IApplicationActivationManager, Shell_NotifyIconW, AO_NONE,
    NIF_ICON, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};

use crate::text::Wide;
use crate::window::{self, Handler, Kind, Message, Window};
use crate::Result;

/// Call once before the notification and Store app checks.
pub fn init_com() {
    // SAFETY: first COM use on this thread; the process exits soon after.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

pub fn has_package_identity() -> bool {
    let mut len = 0;
    // SAFETY: with no buffer the call only reports the length needed.
    let status = unsafe { GetCurrentPackageFullName(&mut len, None) };
    status != APPMODEL_ERROR_NO_PACKAGE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Denied,
    NotAsked,
}

/// Whether we may read other apps' toasts. Never shows a consent prompt.
pub fn notification_access() -> Result<Access> {
    Ok(
        match UserNotificationListener::Current()?.GetAccessStatus()? {
            UserNotificationListenerAccessStatus::Allowed => Access::Allowed,
            UserNotificationListenerAccessStatus::Denied => Access::Denied,
            _ => Access::NotAsked,
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wifi {
    /// The networks could be listed. Holds how many, never their names.
    Networks(u32),
    NoAdapter,
    /// Recent Windows 11 builds need location permission.
    PermissionDenied,
    ServiceUnavailable(u32),
}

pub fn wifi() -> Wifi {
    let (mut version, mut client) = (0, HANDLE::default());
    // SAFETY: both out pointers are live locals.
    let status = unsafe { WlanOpenHandle(2, None, &mut version, &mut client) };
    if status != 0 {
        return Wifi::ServiceUnavailable(status);
    }
    let mut interfaces: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    let mut networks: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
    // SAFETY: each list is only read after its call succeeded, and only the
    // first element once the count shows there is one. Everything is freed
    // with the matching function and not used afterwards.
    unsafe {
        let status = WlanEnumInterfaces(client, None, &mut interfaces);
        let result = if status != 0 {
            Wifi::ServiceUnavailable(status)
        } else if (*interfaces).dwNumberOfItems == 0 {
            Wifi::NoAdapter
        } else {
            let id = (*interfaces).InterfaceInfo[0].InterfaceGuid;
            match WlanGetAvailableNetworkList(client, &id, 0, None, &mut networks) {
                0 => Wifi::Networks((*networks).dwNumberOfItems),
                e if e == ERROR_ACCESS_DENIED.0 => Wifi::PermissionDenied,
                e => Wifi::ServiceUnavailable(e),
            }
        };
        if !networks.is_null() {
            WlanFreeMemory(networks.cast());
        }
        if !interfaces.is_null() {
            WlanFreeMemory(interfaces.cast());
        }
        WlanCloseHandle(client, None);
        result
    }
}

/// Start a Store app by its application user model id. Returns the process id.
pub fn launch_store_app(app_id: &str) -> Result<u32> {
    let id = Wide::new(app_id);
    // SAFETY: COM is initialised by `init_com`, and `id` is live.
    unsafe {
        let manager: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        manager.ActivateApplication(id.ptr(), w!(""), AO_NONE)
    }
}

/// Add a tray icon through the public API, then remove it. True means whatever
/// owns the tray right now accepted both.
pub fn tray_round_trip() -> Result<bool> {
    struct Quiet;
    impl Handler for Quiet {
        fn message(&self, _: &Window, _: Message<'_>) -> Option<isize> {
            None
        }
    }
    let owner = window::create(
        "Crate.Probe",
        Kind::Hidden,
        Rect::default(),
        std::rc::Rc::new(Quiet),
    )?;
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner.0,
        uID: 1,
        uFlags: NIF_ICON | NIF_TIP,
        // SAFETY: loads a shared system icon that needs no cleanup.
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }?,
        ..Default::default()
    };
    for (to, from) in data.szTip.iter_mut().zip("Crate probe".encode_utf16()) {
        *to = from;
    }
    // SAFETY: `data` is live, sized and owned by a window that outlives it.
    let (added, removed) = unsafe {
        (
            Shell_NotifyIconW(NIM_ADD, &data).as_bool(),
            Shell_NotifyIconW(NIM_DELETE, &data).as_bool(),
        )
    };
    Ok(added && removed)
}
