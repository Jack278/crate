//! Whether a network cable is plugged in, on one background thread.

use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::{
    MediaConnectStateConnected, NdisPhysicalMediumBluetooth,
};
use windows::Win32::Networking::WinSock::AF_UNSPEC;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    /// Still finding out, or there is no adapter, or it is switched off.
    #[default]
    NoAdapter,
    Unplugged,
    Connected,
}

/// One change is often reported many times. Look once they settle.
const SETTLE: Duration = Duration::from_millis(200);

/// Start the thread. `report` is called on it after every change.
pub fn start(report: impl Fn(State) + Send + 'static) {
    std::thread::spawn(move || {
        let (send, receive) = channel();
        // The notifications go on until the program ends, so this does too.
        let context: &'static Sender<()> = Box::leak(Box::new(send));
        let mut handle = HANDLE::default();
        // SAFETY: the callback has the right signature, its context is never
        // freed, and `handle` is a live local.
        let _ = unsafe {
            NotifyIpInterfaceChange(
                AF_UNSPEC,
                Some(on_change),
                Some(std::ptr::from_ref(context).cast()),
                0,
                &mut handle,
            )
        };
        let mut last = State::default();
        loop {
            let state = read();
            if state != last {
                last = state;
                report(state);
            }
            if receive.recv().is_err() {
                return;
            }
            std::thread::sleep(SETTLE);
            receive.try_iter().for_each(drop);
        }
    });
}

unsafe extern "system" fn on_change(
    context: *const core::ffi::c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: `context` is the sender that `start` leaked.
    let _ = unsafe { &*context.cast::<Sender<()>>() }.send(());
}

pub fn read() -> State {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: the table is only read after success. Its rows follow each other
    // in memory, as many as the count says, and it is freed once.
    unsafe {
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return State::NoAdapter;
        }
        let first = (&raw const (*table).Table).cast::<MIB_IF_ROW2>();
        let rows = std::slice::from_raw_parts(first, (*table).NumEntries as usize);
        let real = rows.iter().filter(|r| is_ethernet(r));
        let state = real.fold(State::NoAdapter, |state, r| {
            if state == State::Connected || r.MediaConnectState == MediaConnectStateConnected {
                State::Connected
            } else {
                State::Unplugged
            }
        });
        FreeMibTable(table.cast());
        state
    }
}

/// Virtual machines and VPNs add adapters that call themselves Ethernet and
/// are always connected. Only hardware counts.
fn is_ethernet(row: &MIB_IF_ROW2) -> bool {
    const HARDWARE: u8 = 1;
    row.Type == IF_TYPE_ETHERNET_CSMACD
        && row.InterfaceAndOperStatusFlags._bitfield & HARDWARE != 0
        && row.PhysicalMediumType != NdisPhysicalMediumBluetooth
}
