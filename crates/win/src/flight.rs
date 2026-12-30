//! Flight mode, read and switched on one background thread.
//!
//! Windows has no documented way to switch it. This is the interface that its
//! own settings use. If a version of Windows lacks it, there is no switch.

use std::sync::mpsc::{channel, Sender};

use windows::core::{interface, IUnknown, GUID, HRESULT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::com::Com;
use crate::Result;

const RADIO_MANAGEMENT: GUID = GUID::from_u128(0x581333f6_28db_41be_bc7a_ff201f12f3f6);

#[interface("db3afbfb-08e6-46c6-aa70-bf9a34c30ab7")]
unsafe trait IRadioManager: IUnknown {
    unsafe fn is_supported(&self, answer: *mut u32) -> HRESULT;
    unsafe fn radios(&self, all: *mut *mut core::ffi::c_void) -> HRESULT;
    unsafe fn state(&self, radios_on: *mut i32, other: *mut i32, reason: *mut i32) -> HRESULT;
    unsafe fn set_state(&self, radios_on: i32) -> HRESULT;
}

pub enum Command {
    /// Look again. Nothing reports a change made elsewhere.
    Refresh,
    Turn(bool),
}

/// Start the thread. `report` is called on it after every change, with `None`
/// if flight mode cannot be switched here, and `log` with what went wrong.
pub fn start(
    report: impl Fn(Option<bool>) + Send + 'static,
    log: impl Fn(&str) + Send + 'static,
) -> Sender<Command> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_background() else {
            return;
        };
        let mut last = None;
        while let Ok(command) = receive.recv() {
            if let Command::Turn(on) = command {
                if let Err(e) = turn(on) {
                    log(&format!("flight mode did not switch: {e}"));
                }
            }
            let state = is_on().ok();
            if state != last {
                last = state;
                report(state);
            }
        }
    });
    send
}

fn manager() -> Result<IRadioManager> {
    // SAFETY: plain values, and COM is ready on this thread.
    unsafe { CoCreateInstance(&RADIO_MANAGEMENT, None, CLSCTX_ALL) }
}

/// Needs COM, and waits for another process.
pub fn is_on() -> Result<bool> {
    let manager = manager()?;
    let (mut supported, mut radios_on, mut other, mut reason) = (0, 0, 0, 0);
    // SAFETY: every out pointer is a live local.
    unsafe {
        manager.is_supported(&mut supported).ok()?;
        if supported == 0 {
            return Err(windows::Win32::Foundation::E_NOTIMPL.into());
        }
        manager
            .state(&mut radios_on, &mut other, &mut reason)
            .ok()?;
    }
    Ok(radios_on == 0)
}

fn turn(on: bool) -> Result<()> {
    // SAFETY: takes a plain value.
    unsafe { manager()?.set_state(i32::from(!on)) }.ok()
}
