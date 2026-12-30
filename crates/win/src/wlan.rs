//! Listing, joining and leaving Wi-Fi networks, on one background thread.

use std::sync::mpsc::{channel, Sender};

use crate_common::wifi::{profile_xml, tidy, Network, PasswordKind};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::*;

use crate::text::{from_wide, Wide};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum State {
    /// Still finding out, or the Wi-Fi service is not running.
    #[default]
    Unavailable,
    NoAdapter,
    /// Switched off in Windows, by flight mode or by a switch on the computer.
    Off,
    /// Windows wants location permission before it lists networks.
    NeedsLocation,
    Networks(Vec<Network>),
}

impl State {
    pub fn connected(&self) -> Option<&Network> {
        match self {
            State::Networks(list) => list.iter().find(|n| n.connected),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub enum Command {
    /// Look for networks nearby. Results arrive a few seconds later.
    Scan,
    /// Something changed. Read the list again.
    Refresh,
    Connect(Network, Option<String>),
    Disconnect,
}

/// Start the Wi-Fi thread. `report` is called on it after every change.
pub fn start(report: impl Fn(State) + Send + 'static) -> Sender<Command> {
    let (send, receive) = channel();
    let own = send.clone();
    std::thread::spawn(move || {
        let Some(client) = Client::open(own) else {
            // No service. Answer every request the same way.
            report(State::Unavailable);
            return;
        };
        let mut last = client.read();
        report(last.clone());
        while let Ok(command) = receive.recv() {
            if let Some(adapter) = client.adapter() {
                match command {
                    Command::Scan => client.scan(&adapter),
                    Command::Refresh => {}
                    Command::Connect(network, password) => {
                        client.connect(&adapter, &network, password.as_deref());
                    }
                    Command::Disconnect => client.disconnect(&adapter),
                }
            }
            let state = client.read();
            if state != last {
                last = state.clone();
                report(state);
            }
        }
    });
    send
}

struct Client {
    handle: HANDLE,
    /// Owned here, and read by the notification callback until the handle closes.
    events: *mut Sender<Command>,
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: closing the handle waits for running callbacks and stops new
        // ones, so nothing reads `events` when it is freed.
        unsafe {
            WlanCloseHandle(self.handle, None);
            drop(Box::from_raw(self.events));
        }
    }
}

unsafe extern "system" fn on_event(
    data: *mut L2_NOTIFICATION_DATA,
    context: *mut core::ffi::c_void,
) {
    // Joining, leaving, finished scans and switching off. The rest is chatter.
    const INTERESTING: [i32; 6] = [
        wlan_notification_acm_connection_complete.0,
        wlan_notification_acm_connection_attempt_fail.0,
        wlan_notification_acm_disconnected.0,
        wlan_notification_acm_scan_complete.0,
        wlan_notification_acm_interface_arrival.0,
        wlan_notification_acm_interface_removal.0,
    ];
    // SAFETY: Windows passes valid data, and `context` is the sender that the
    // client keeps alive until its handle is closed.
    unsafe {
        if data.is_null() || context.is_null() {
            return;
        }
        let code = (*data).NotificationCode as i32;
        // Both sources count from the same numbers.
        let matters = match (*data).NotificationSource {
            WLAN_NOTIFICATION_SOURCE_MSM => code == wlan_notification_msm_radio_state_change.0,
            _ => INTERESTING.contains(&code),
        };
        if matters {
            let _ = (*context.cast::<Sender<Command>>()).send(Command::Refresh);
        }
    }
}

impl Client {
    fn open(own: Sender<Command>) -> Option<Self> {
        let (mut version, mut handle) = (0, HANDLE::default());
        // SAFETY: both out pointers are live locals.
        if unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) } != 0 {
            return None;
        }
        let client = Self {
            handle,
            events: Box::into_raw(Box::new(own)),
        };
        // SAFETY: `events` lives until the handle is closed.
        unsafe {
            WlanRegisterNotification(
                handle,
                WLAN_NOTIFICATION_SOURCE_ACM | WLAN_NOTIFICATION_SOURCE_MSM,
                true,
                Some(on_event),
                Some(client.events.cast_const().cast()),
                None,
                None,
            )
        };
        Some(client)
    }

    /// The first Wi-Fi adapter. Computers with two are rare.
    fn adapter(&self) -> Option<GUID> {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: the list is only read after success and only as far as its
        // count, then freed once.
        unsafe {
            if WlanEnumInterfaces(self.handle, None, &mut list) != 0 || list.is_null() {
                return None;
            }
            let id = ((*list).dwNumberOfItems > 0).then(|| (*list).InterfaceInfo[0].InterfaceGuid);
            WlanFreeMemory(list.cast());
            id
        }
    }

    fn read(&self) -> State {
        let Some(adapter) = self.adapter() else {
            return State::NoAdapter;
        };
        if self.is_off(&adapter) {
            return State::Off;
        }
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        // SAFETY: the list is only read after success. Its items follow each
        // other in memory, as many as the count says, and it is freed once.
        unsafe {
            let status = WlanGetAvailableNetworkList(self.handle, &adapter, 0, None, &mut list);
            if status == ERROR_ACCESS_DENIED.0 {
                return State::NeedsLocation;
            }
            if status != 0 || list.is_null() {
                return State::Unavailable;
            }
            let first = (&raw const (*list).Network).cast::<WLAN_AVAILABLE_NETWORK>();
            let items = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize);
            let networks = items.iter().map(convert).collect();
            WlanFreeMemory(list.cast());
            State::Networks(tidy(networks))
        }
    }

    /// Whether every radio of the adapter is off.
    fn is_off(&self, adapter: &GUID) -> bool {
        let mut size = 0;
        let mut data = std::ptr::null_mut();
        // SAFETY: the out pointers are live locals. The answer is only read
        // after success and if it is large enough, then freed once.
        unsafe {
            let opcode = wlan_intf_opcode_radio_state;
            let status = WlanQueryInterface(
                self.handle,
                adapter,
                opcode,
                None,
                &mut size,
                &mut data,
                None,
            );
            if status != 0 || data.is_null() {
                return false;
            }
            let mut off = false;
            if size as usize >= size_of::<WLAN_RADIO_STATE>() {
                let state = &*data.cast::<WLAN_RADIO_STATE>();
                let count = (state.dwNumberOfPhys as usize).min(state.PhyRadioState.len());
                off = count > 0
                    && state.PhyRadioState[..count].iter().all(|r| {
                        r.dot11SoftwareRadioState == dot11_radio_state_off
                            || r.dot11HardwareRadioState == dot11_radio_state_off
                    });
            }
            WlanFreeMemory(data);
            off
        }
    }

    fn scan(&self, adapter: &GUID) {
        // SAFETY: all optional pointers are left out.
        unsafe { WlanScan(self.handle, adapter, None, None, None) };
    }

    fn disconnect(&self, adapter: &GUID) {
        // SAFETY: `adapter` is live.
        unsafe { WlanDisconnect(self.handle, adapter, None) };
    }

    fn connect(&self, adapter: &GUID, network: &Network, password: Option<&str>) {
        let name = match (&network.profile, password) {
            // Windows knows this one already.
            (Some(profile), None) => profile.clone(),
            _ => {
                let security = match (network.password_kind, password) {
                    (Some(kind), Some(password)) => Some((kind, password)),
                    _ => None,
                };
                let xml = Wide::new(&profile_xml(&network.ssid, security));
                let mut reason = 0;
                // SAFETY: `xml` and `reason` are live. Flags 0 saves the
                // profile for all users, as Windows' own dialog does.
                let status = unsafe {
                    WlanSetProfile(
                        self.handle,
                        adapter,
                        0,
                        xml.ptr(),
                        PCWSTR::null(),
                        true,
                        None,
                        &mut reason,
                    )
                };
                if status != 0 {
                    return;
                }
                network.name()
            }
        };
        let name = Wide::new(&name);
        let request = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: name.ptr(),
            dot11BssType: dot11_BSS_type_infrastructure,
            ..Default::default()
        };
        // SAFETY: `request` and the name it points at are live.
        unsafe { WlanConnect(self.handle, adapter, &request, None) };
    }
}

fn convert(n: &WLAN_AVAILABLE_NETWORK) -> Network {
    let len = (n.dot11Ssid.uSSIDLength as usize).min(n.dot11Ssid.ucSSID.len());
    let profile = from_wide(&n.strProfileName);
    Network {
        ssid: n.dot11Ssid.ucSSID[..len].to_vec(),
        profile: (!profile.is_empty()).then_some(profile),
        signal: n.wlanSignalQuality,
        secured: n.bSecurityEnabled.as_bool(),
        password_kind: match n.dot11DefaultAuthAlgorithm {
            DOT11_AUTH_ALGO_RSNA_PSK => Some(PasswordKind::Wpa2),
            DOT11_AUTH_ALGO_WPA3_SAE => Some(PasswordKind::Wpa3),
            _ => None,
        },
        connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
    }
}
