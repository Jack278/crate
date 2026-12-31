//! The batteries of wireless devices, read on one background thread.
//!
//! There are three sources, because no single one knows every device:
//!
//! - Windows keeps the level of most Bluetooth headphones, mice and keyboards.
//! - Logitech's USB receivers are asked directly. Windows only sees a receiver.
//! - AirPods and Beats broadcast theirs over Bluetooth, and Windows ignores it.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate_common::battery::{apple, hidpp, tidy, Battery, Kind};
use windows::core::GUID;
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementFilter, BluetoothLEAdvertisementReceivedEventArgs,
    BluetoothLEAdvertisementWatcher, BluetoothLEManufacturerData, BluetoothLEScanningMode,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataReader;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW,
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_Locate_DevNodeW,
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData, HidP_GetCaps, HIDP_CAPS,
    HIDP_STATUS_SUCCESS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::{DEVPKEY_NAME, DEVPROPTYPE};
use windows::Win32::Foundation::{DEVPROPKEY, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
};

use crate::com::Com;
use crate::sync::{Event, Handle};
use crate::text::Wide;
use crate::Result;

pub enum Command {
    /// Something changed, or somebody wants to know. Look again.
    Refresh,
    /// Whether anybody wants to know. If not, the thread sleeps.
    Watch(bool),
}

/// How often to ask Windows, which costs next to nothing.
const EVERY: Duration = Duration::from_secs(60);
/// How often to ask a device itself, so that it can sleep in between.
const ASK_EVERY: Duration = Duration::from_secs(5 * 60);
/// Headphones report their level a few seconds after they connect.
const AFTER_CHANGE: Duration = Duration::from_secs(12);
/// A mouse that sleeps does not answer. Its last level counts for this long.
const REMEMBER: Duration = Duration::from_secs(60 * 60);
/// One change is often reported many times. Look once they settle.
const SETTLE: Duration = Duration::from_millis(300);

/// Start the thread, which sleeps until it is told to watch. `report` is called
/// on it after every change.
pub fn start(report: impl Fn(Vec<Battery>) + Send + 'static) -> Sender<Command> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        if let Ok(_com) = Com::for_background() {
            watch(&receive, report);
        }
    });
    send
}

fn watch(commands: &Receiver<Command>, report: impl Fn(Vec<Battery>)) {
    let mut asked = Asked::default();
    let mut last = Vec::new();
    let mut on = false;
    let mut wait = EVERY;
    loop {
        let first = match on {
            true => commands.recv_timeout(wait),
            false => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        wait = EVERY;
        match first {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(first) => {
                std::thread::sleep(SETTLE);
                for command in std::iter::once(first).chain(commands.try_iter()) {
                    match command {
                        Command::Refresh => wait = AFTER_CHANGE,
                        Command::Watch(watch) => on = watch,
                    }
                }
            }
        }
        let now = match on {
            true => asked.read(),
            false => Vec::new(),
        };
        if now != last {
            last = now.clone();
            report(now);
        }
    }
}

/// What a device said, and when.
struct Reading {
    asked: Instant,
    heard: Instant,
    found: Vec<Battery>,
}

/// The devices that have to be asked, by their address.
#[derive(Default)]
struct Asked(HashMap<String, Reading>);

impl Asked {
    fn read(&mut self) -> Vec<Battery> {
        let paired = bluetooth_devices();
        let mut all: Vec<Battery> = paired.iter().filter_map(Paired::battery).collect();

        let receivers = logitech_paths();
        let apple: Vec<&Paired> = paired
            .iter()
            .filter(|p| p.vendor == Some(apple::COMPANY) && p.percent.is_none())
            .filter(|p| p.kind() == Kind::Headphones)
            .collect();
        self.0.retain(|id, reading| {
            let there = receivers.contains(id) || apple.iter().any(|p| p.address == *id);
            there && reading.heard.elapsed() < REMEMBER
        });
        for path in &receivers {
            all.extend(self.ask(path, || logitech(path).unwrap_or_default()));
        }
        for pods in apple {
            all.extend(self.ask(&pods.address, || {
                let heard = pods.model.and_then(listen);
                let battery = heard.map(|(percent, charging)| Battery {
                    name: pods.name.clone(),
                    kind: Kind::Headphones,
                    percent,
                    charging,
                });
                battery.into_iter().collect()
            }));
        }
        tidy(all)
    }

    /// The last answer if it is recent enough, or a new one.
    fn ask(&mut self, id: &str, question: impl FnOnce() -> Vec<Battery>) -> Vec<Battery> {
        let recent = |r: &&Reading| r.asked.elapsed() < ASK_EVERY;
        if let Some(reading) = self.0.get(id).filter(recent) {
            return reading.found.clone();
        }
        let found = question();
        let now = Instant::now();
        if !found.is_empty() {
            let reading = Reading {
                asked: now,
                heard: now,
                found: found.clone(),
            };
            self.0.insert(id.to_string(), reading);
            return found;
        }
        // Asleep. Until it answers, it is asked again every time.
        let old = self.0.get(id);
        old.map(|r| r.found.clone()).unwrap_or_default()
    }
}

/// A Bluetooth device that is connected.
struct Paired {
    address: String,
    name: String,
    class: Option<u32>,
    vendor: Option<u16>,
    model: Option<u16>,
    percent: Option<u8>,
}

impl Paired {
    fn kind(&self) -> Kind {
        match self.class.map(Kind::from_class) {
            Some(kind) if kind != Kind::Other => kind,
            _ => Kind::from_name(&self.name),
        }
    }

    fn battery(&self) -> Option<Battery> {
        Some(Battery {
            name: self.name.clone(),
            kind: self.kind(),
            percent: self.percent?,
            // Windows does not know.
            charging: false,
        })
    }
}

const fn bluetooth_key(pid: u32) -> DEVPROPKEY {
    DEVPROPKEY {
        fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
        pid,
    }
}

const ADDRESS: DEVPROPKEY = bluetooth_key(1);
const VENDOR_SOURCE: DEVPROPKEY = bluetooth_key(6);
const VENDOR: DEVPROPKEY = bluetooth_key(7);
const MODEL: DEVPROPKEY = bluetooth_key(8);
const CLASS: DEVPROPKEY = bluetooth_key(10);
/// These two are not documented. Windows' own settings show what they say.
const CONNECTED: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29),
    pid: 15,
};
const PERCENT: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};

/// The connected devices. Each has one entry for itself and more for what it
/// can do, and the battery may be in any of them.
fn bluetooth_devices() -> Vec<Paired> {
    let mut devices: Vec<Paired> = Vec::new();
    let mut levels: Vec<(String, u8)> = Vec::new();
    for enumerator in ["BTHENUM", "BTHLE", "BTHLEDEVICE"] {
        for id in device_ids(enumerator) {
            let Some(node) = locate(&id) else { continue };
            let Some(address) = text(node, &ADDRESS).or_else(|| address_in(&id)) else {
                continue;
            };
            let address = address.to_uppercase();
            if let Some(&[percent]) = property(node, &PERCENT).as_deref() {
                levels.push((address.clone(), percent));
            }
            let itself = id.to_uppercase().contains(r"\DEV_");
            let connected = property(node, &CONNECTED).is_some_and(|b| b.first() == Some(&0xff));
            if !itself || !connected || devices.iter().any(|d| d.address == address) {
                continue;
            }
            let word = |key| {
                let bytes = property(node, key)?;
                Some(u16::from_le_bytes(bytes.try_into().ok()?))
            };
            // Numbers from the USB list mean other companies.
            let own = property(node, &VENDOR_SOURCE).as_deref() == Some(&[1]);
            devices.push(Paired {
                address,
                name: text(node, &DEVPKEY_NAME).unwrap_or_default(),
                class: property(node, &CLASS)
                    .and_then(|b| Some(u32::from_le_bytes(b.try_into().ok()?))),
                vendor: word(&VENDOR).filter(|_| own),
                model: word(&MODEL),
                percent: None,
            });
        }
    }
    for device in &mut devices {
        let level = levels
            .iter()
            .find(|(address, _)| *address == device.address);
        device.percent = level.map(|l| l.1);
    }
    devices
}

/// The address is in the last part of the name of an entry, as twelve digits.
fn address_in(id: &str) -> Option<String> {
    let last = id.rsplit('\\').next()?;
    let digits = |p: &&str| p.len() == 12 && p.bytes().all(|b| b.is_ascii_hexdigit());
    last.split(['&', '_']).find(digits).map(str::to_string)
}

fn split(list: &[u16]) -> Vec<String> {
    let names = list.split(|c| *c == 0).filter(|name| !name.is_empty());
    names.map(String::from_utf16_lossy).collect()
}

fn device_ids(enumerator: &str) -> Vec<String> {
    let filter = Wide::new(enumerator);
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut length = 0;
    // SAFETY: the filter is live and NUL-terminated, and the buffer's length
    // travels with it.
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut length, filter.ptr(), flags) != CR_SUCCESS {
            return Vec::new();
        }
        let mut list = vec![0; length as usize];
        match CM_Get_Device_ID_ListW(filter.ptr(), &mut list, flags) {
            CR_SUCCESS => split(&list),
            _ => Vec::new(),
        }
    }
}

fn locate(id: &str) -> Option<u32> {
    let id = Wide::new(id);
    let mut node = 0;
    // SAFETY: the name is live and NUL-terminated, and `node` is a live local.
    let result = unsafe { CM_Locate_DevNodeW(&mut node, id.ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    (result == CR_SUCCESS).then_some(node)
}

fn property(node: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let mut bytes = vec![0; 1024];
    let mut length = bytes.len() as u32;
    let mut kind = DEVPROPTYPE::default();
    // SAFETY: `length` is the size of the buffer, and the rest are live locals.
    let result = unsafe {
        let buffer = Some(bytes.as_mut_ptr());
        CM_Get_DevNode_PropertyW(node, key, &mut kind, buffer, &mut length, 0)
    };
    bytes.truncate(length as usize);
    (result == CR_SUCCESS && length > 0).then_some(bytes)
}

fn text(node: u32, key: &DEVPROPKEY) -> Option<String> {
    let bytes = property(node, key)?;
    let units = bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]));
    let units: Vec<u16> = units.take_while(|u| *u != 0).collect();
    Some(String::from_utf16_lossy(&units))
}

/// Logitech devices on USB, which are mostly receivers. Those on Bluetooth
/// have another kind of path, and Windows knows their batteries.
fn logitech_paths() -> Vec<String> {
    let mut length = 0;
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    // SAFETY: no device means all of them. The buffer's length travels with it.
    let list = unsafe {
        let class = HidD_GetHidGuid();
        let none = windows::core::PCWSTR::null();
        if CM_Get_Device_Interface_List_SizeW(&mut length, &class, none, flags) != CR_SUCCESS {
            return Vec::new();
        }
        let mut list = vec![0; length as usize];
        if CM_Get_Device_Interface_ListW(&class, none, &mut list, flags) != CR_SUCCESS {
            return Vec::new();
        }
        list
    };
    let ours = |path: &String| path.to_lowercase().contains("vid_046d");
    split(&list).into_iter().filter(ours).collect()
}

/// A device that takes HID++ requests.
struct Hidpp {
    file: Handle,
    /// That of the last request.
    mark: Cell<u8>,
}

impl Hidpp {
    /// `None` if it is another part of the device, such as its keys.
    fn open(path: &str) -> Option<Self> {
        let path = Wide::new(path);
        let open = |access| {
            // SAFETY: `path` is live, and we own the handle that comes back.
            let raw = unsafe {
                CreateFileW(
                    path.ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                )
            };
            raw.ok().map(Handle::own)
        };
        // Without rights it can only be asked what it is.
        let caps = caps(&open(0)?)?;
        let speaks = caps.UsagePage == 0xff00
            && caps.Usage == 2
            && usize::from(caps.OutputReportByteLength) == hidpp::LENGTH
            && usize::from(caps.InputReportByteLength) == hidpp::LENGTH;
        if !speaks {
            return None;
        }
        Some(Self {
            file: open(GENERIC_READ.0 | GENERIC_WRITE.0)?,
            mark: Cell::new(0),
        })
    }

    fn write(&self, report: &hidpp::Report) -> Result<()> {
        let mut bytes = *report;
        self.transfer(&mut bytes, Duration::from_millis(500), true)?;
        Ok(())
    }

    fn read(&self, patience: Duration) -> Result<hidpp::Report> {
        let mut bytes = [0; hidpp::LENGTH];
        self.transfer(&mut bytes, patience, false)?;
        Ok(bytes)
    }

    /// Read or write one report, and give up after a while.
    fn transfer(&self, bytes: &mut [u8], patience: Duration, write: bool) -> Result<u32> {
        let event = Event::unnamed()?;
        let mut state = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        let mut length = 0;
        let file = self.file.raw();
        // SAFETY: Windows uses the buffer and `state` until the transfer has
        // ended. This waits for that, also after cancelling it.
        unsafe {
            let started = match write {
                true => WriteFile(file, Some(bytes), None, Some(&mut state)),
                false => ReadFile(file, Some(bytes), None, Some(&mut state)),
            };
            if let Err(e) = started {
                if e.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(e);
                }
            }
            let ms = patience.as_millis() as u32;
            let done = GetOverlappedResultEx(file, &state, &mut length, ms, false);
            if done.is_err() {
                let _ = CancelIoEx(file, Some(&state));
                // It may have ended just before it was cancelled.
                GetOverlappedResult(file, &state, &mut length, true)?;
            }
        }
        Ok(length)
    }

    fn next_mark(&self) -> u8 {
        let mark = hidpp::next_mark(self.mark.get());
        self.mark.set(mark);
        mark
    }

    /// Call a function of the feature at `index`, and wait for the answer.
    /// `None` if it was refused or nobody answered, which says nothing about
    /// what the device can do.
    fn call(&self, device: u8, index: u8, function: u8, values: &[u8]) -> Option<Vec<u8>> {
        // Answers take a few milliseconds, but sometimes one gets lost.
        for _ in 0..3 {
            let request = hidpp::request(self.next_mark(), device, index, function, values);
            self.write(&request).ok()?;
            let until = Instant::now() + Duration::from_millis(200);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                let Ok(report) = self.read(left) else { break };
                match hidpp::answer(&request, &report) {
                    Some(hidpp::Answer::Values(values)) => return Some(values.to_vec()),
                    Some(hidpp::Answer::Refused) => return None,
                    None => {}
                }
            }
        }
        None
    }

    /// Where a feature is in the device's list, or zero if it lacks it.
    fn find(&self, device: u8, feature: u16) -> Option<u8> {
        Some(self.call(device, 0, 0, &feature.to_be_bytes())?[0])
    }

    /// The numbers of the devices that are awake. All are asked at once, so
    /// that the missing ones do not add up. 255 is the one on the cable.
    fn awake(&self) -> Vec<u8> {
        let mut awake = Vec::new();
        for _ in 0..2 {
            let mark = self.next_mark();
            let numbers = [1, 2, 3, 4, 5, 6, 0xff].into_iter();
            let missing = numbers.filter(|n| !awake.contains(n));
            let requests: Vec<_> = missing
                .map(|n| hidpp::find(mark, n, hidpp::NAME))
                .filter(|r| self.write(r).is_ok())
                .collect();
            let until = Instant::now() + Duration::from_millis(300);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                let Ok(report) = self.read(left) else { break };
                let from = requests.iter().find(|r| {
                    let answer = hidpp::answer(r, &report);
                    matches!(answer, Some(hidpp::Answer::Values(_)))
                });
                if let Some(request) = from.filter(|r| !awake.contains(&r[1])) {
                    awake.push(request[1]);
                }
            }
        }
        awake
    }

    fn name(&self, device: u8) -> Option<(String, Kind)> {
        let index = self.find(device, hidpp::NAME).filter(|i| *i != 0)?;
        let length = usize::from(self.call(device, index, 0, &[])?[0]);
        let mut name = Vec::new();
        while name.len() < length {
            let part = self.call(device, index, 1, &[name.len() as u8])?;
            name.extend(part.into_iter().take(length - name.len()));
        }
        let name = String::from_utf8_lossy(&name);
        let name = name.trim_matches(['\0', ' ']).to_string();
        let kind = hidpp::kind(self.call(device, index, 2, &[])?[0]);
        Some((name, kind))
    }

    fn battery(&self, device: u8) -> Option<Battery> {
        for feature in hidpp::BATTERIES {
            let index = self.find(device, feature)?;
            if index == 0 {
                continue;
            }
            let function = hidpp::battery_function(feature);
            let values = self.call(device, index, function, &[])?;
            let (percent, charging) = hidpp::battery(feature, &values)?;
            let (name, kind) = self.name(device)?;
            return Some(Battery {
                name,
                kind,
                percent,
                charging,
            });
        }
        None
    }
}

fn caps(file: &Handle) -> Option<HIDP_CAPS> {
    let mut data = PHIDP_PREPARSED_DATA::default();
    let mut caps = HIDP_CAPS::default();
    // SAFETY: the file is open, the out pointers are live locals, and `data`
    // is freed once.
    unsafe {
        if HidD_GetPreparsedData(file.raw(), &mut data) == 0 {
            return None;
        }
        let status = HidP_GetCaps(data, &mut caps);
        HidD_FreePreparsedData(data);
        (status == HIDP_STATUS_SUCCESS).then_some(caps)
    }
}

/// `None` if this is not something that can be asked.
fn logitech(path: &str) -> Option<Vec<Battery>> {
    let device = Hidpp::open(path)?;
    let awake = device.awake();
    Some(
        awake
            .into_iter()
            .filter_map(|n| device.battery(n))
            .collect(),
    )
}

/// Listen for AirPods or Beats of this model: the level, and whether they are
/// charging. The broadcast does not say whose they are, so the strongest one
/// counts, and none from the other end of the room.
fn listen(model: u16) -> Option<(u8, bool)> {
    const PATIENCE: Duration = Duration::from_secs(4);
    const FAINTEST: i16 = -75;
    let (send, heard) = channel();
    let run = || -> Result<BluetoothLEAdvertisementWatcher> {
        let watcher = BluetoothLEAdvertisementWatcher::new()?;
        watcher.SetScanningMode(BluetoothLEScanningMode::Passive)?;
        let company = BluetoothLEManufacturerData::new()?;
        company.SetCompanyId(apple::COMPANY)?;
        let filter = BluetoothLEAdvertisementFilter::new()?;
        filter
            .Advertisement()?
            .ManufacturerData()?
            .Append(&company)?;
        watcher.SetAdvertisementFilter(&filter)?;
        watcher.Received(&TypedEventHandler::<
            BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementReceivedEventArgs,
        >::new(move |_, event| {
            let Some(event) = event.as_ref() else {
                return Ok(());
            };
            let strength = event.RawSignalStrengthInDBm()?;
            let all = event.Advertisement()?;
            for data in all.GetManufacturerDataByCompanyId(apple::COMPANY)? {
                let data = data.Data()?;
                let mut bytes = vec![0; data.Length()? as usize];
                DataReader::FromBuffer(&data)?.ReadBytes(&mut bytes)?;
                if let Some(pods) = apple::parse(&bytes) {
                    let _ = send.send((strength, pods));
                }
            }
            Ok(())
        }))?;
        watcher.Start()?;
        Ok(watcher)
    };
    let watcher = run().ok()?;
    std::thread::sleep(PATIENCE);
    let _ = watcher.Stop();
    let near = heard
        .try_iter()
        .filter(|(strength, pods)| pods.model == model && *strength >= FAINTEST);
    let (_, pods) = near.max_by_key(|(strength, _)| *strength)?;
    Some((pods.percent, pods.charging))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_found_in_the_name_of_an_entry() {
        let id = r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&0D58\A&26FEEEA5&1&7CD5665B2C18_C00000000";
        assert_eq!(address_in(id).as_deref(), Some("7CD5665B2C18"));
        assert_eq!(address_in(r"BTH\MS_BTHBRB\9&38C58C5&0&1"), None);
    }

    /// Reads only. Shows what it finds with `-- --ignored --nocapture`.
    #[test]
    #[ignore = "depends on the devices of this computer"]
    fn the_batteries_can_be_read() {
        let _com = Com::for_background().unwrap();
        for enumerator in ["BTHENUM", "BTHLE", "BTHLEDEVICE"] {
            println!("{enumerator}: {} entries", device_ids(enumerator).len());
        }
        for path in logitech_paths() {
            if let Some(device) = Hidpp::open(&path) {
                println!("{path}: awake {:?}", device.awake());
            }
        }
        let start = Instant::now();
        let all = Asked::default().read();
        println!("{all:#?} in {:?}", start.elapsed());
        assert!(all.iter().all(|b| b.percent <= 100));
    }
}
