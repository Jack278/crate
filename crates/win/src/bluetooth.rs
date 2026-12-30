//! Whether Bluetooth is on, and which devices are paired and connected, on one
//! background thread.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use crate_common::bluetooth::{tidy, Device};
use windows::core::HSTRING;
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceWatcher};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;

use crate::com::Com;
use crate::Result;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum State {
    /// Still finding out, or this computer has no Bluetooth.
    #[default]
    Unavailable,
    Off,
    /// The paired devices.
    On(Vec<Device>),
}

pub enum Command {
    /// Something changed. Look again.
    Refresh,
    /// Bluetooth was plugged in or taken out.
    FindRadio,
    Turn(bool),
}

/// One change is often reported many times. Look once they settle.
const SETTLE: Duration = Duration::from_millis(200);

/// Start the Bluetooth thread. `report` is called on it after every change,
/// and `log` with what went wrong.
pub fn start(
    report: impl Fn(State) + Send + 'static,
    log: impl Fn(&str) + Send + 'static,
) -> Sender<Command> {
    let (send, receive) = channel();
    let own = send.clone();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_background() else {
            return;
        };
        // They stop when they are dropped.
        let _watchers = watch(&own).unwrap_or_else(|e| {
            log(&format!("no Bluetooth events: {e}"));
            Vec::new()
        });
        let mut radio = find_radio(&own);
        let mut last = State::default();
        loop {
            let state = read(radio.as_ref());
            if state != last {
                last = state.clone();
                report(state);
            }
            let Ok(first) = receive.recv() else { return };
            std::thread::sleep(SETTLE);
            let mut find = false;
            let mut turn = None;
            for command in std::iter::once(first).chain(receive.try_iter()) {
                match command {
                    Command::Refresh => {}
                    Command::FindRadio => find = true,
                    Command::Turn(on) => turn = Some(on),
                }
            }
            if find {
                radio = find_radio(&own);
            }
            if let (Some(on), Some(radio)) = (turn, &radio) {
                if let Err(e) = switch(radio, on) {
                    log(&format!("Bluetooth did not switch: {e}"));
                }
            }
        }
    });
    send
}

fn find_radio(own: &Sender<Command>) -> Option<Radio> {
    let all = Radio::GetRadiosAsync().and_then(|r| r.join()).ok()?;
    let radio = all
        .into_iter()
        .find(|r| r.Kind().is_ok_and(|k| k == RadioKind::Bluetooth))?;
    let own = own.clone();
    let _ = radio.StateChanged(&TypedEventHandler::new(move |_, _| {
        let _ = own.send(Command::Refresh);
        Ok(())
    }));
    Some(radio)
}

fn switch(radio: &Radio, on: bool) -> Result<()> {
    let to = if on { RadioState::On } else { RadioState::Off };
    match radio.SetStateAsync(to)?.join()? {
        RadioAccessStatus::Allowed => Ok(()),
        _ => Err(windows::Win32::Foundation::E_ACCESSDENIED.into()),
    }
}

fn read(radio: Option<&Radio>) -> State {
    match radio.map(Radio::State) {
        Some(Ok(RadioState::On)) => State::On(devices().unwrap_or_default()),
        Some(Ok(_)) => State::Off,
        _ => State::Unavailable,
    }
}

fn devices() -> Result<Vec<Device>> {
    let connected = BluetoothConnectionStatus::Connected;
    Ok(tidy(
        paired(
            &BluetoothDevice::GetDeviceSelectorFromPairingState(true)?,
            &BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
        )?,
        paired(
            &BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?,
            &BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
        )?,
    ))
}

/// The devices that `paired` finds. Those that `connected` finds as well are
/// connected.
fn paired(paired: &HSTRING, connected: &HSTRING) -> Result<Vec<Device>> {
    let find = |query| DeviceInformation::FindAllAsyncAqsFilter(query)?.join();
    let connected: HashSet<String> = find(connected)?
        .into_iter()
        .filter_map(|d| Some(d.Id().ok()?.to_string_lossy()))
        .collect();
    let devices = find(paired)?.into_iter().filter_map(|d| {
        Some(Device {
            name: d.Name().ok()?.to_string_lossy(),
            connected: connected.contains(&d.Id().ok()?.to_string_lossy()),
        })
    });
    Ok(devices.collect())
}

struct Watcher(DeviceWatcher);

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.0.Stop();
    }
}

/// Hear about devices that are paired, removed, connected or disconnected, and
/// about Bluetooth itself being plugged in.
fn watch(own: &Sender<Command>) -> Result<Vec<Watcher>> {
    let connected = BluetoothConnectionStatus::Connected;
    let queries = [
        (Radio::GetDeviceSelector()?, true),
        (
            BluetoothDevice::GetDeviceSelectorFromPairingState(true)?,
            false,
        ),
        (
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
            false,
        ),
        (
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?,
            false,
        ),
        (
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
            false,
        ),
    ];
    let start = |(query, radio): (HSTRING, bool)| -> Result<Watcher> {
        let watcher = DeviceInformation::CreateWatcherAqsFilter(&query)?;
        let tell = |own: Sender<Command>| {
            move || {
                let _ = own.send(match radio {
                    true => Command::FindRadio,
                    false => Command::Refresh,
                });
            }
        };
        let (added, updated, removed) = (tell(own.clone()), tell(own.clone()), tell(own.clone()));
        watcher.Added(&TypedEventHandler::new(move |_, _| {
            added();
            Ok(())
        }))?;
        // Without this one Windows leaves out some of the others.
        watcher.Updated(&TypedEventHandler::new(move |_, _| {
            updated();
            Ok(())
        }))?;
        watcher.Removed(&TypedEventHandler::new(move |_, _| {
            removed();
            Ok(())
        }))?;
        watcher.Start()?;
        Ok(Watcher(watcher))
    };
    queries.into_iter().map(start).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads only.
    #[test]
    #[ignore = "needs a computer with Bluetooth"]
    fn the_radio_and_its_devices_can_be_read() {
        let (send, states) = channel();
        let commands = start(
            move |state| {
                let _ = send.send(state);
            },
            |problem| panic!("{problem}"),
        );
        let state = states.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_ne!(state, State::Unavailable);
        // Paired devices can be listed while Bluetooth is off.
        let _com = Com::for_background().unwrap();
        devices().unwrap();
        drop(commands);
    }
}
