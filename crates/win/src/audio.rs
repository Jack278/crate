//! Volume, mute and output devices. Everything runs on one background thread,
//! because audio calls go to another process and can block.

use std::sync::mpsc::{channel, Receiver, Sender};

use windows::core::{implement, interface, IUnknown, Result, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};

use crate::com::{take_string, Com};
use crate::text::Wide;

/// PKEY_Device_FriendlyName, documented in functiondiscoverykeys_devpkey.h.
const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    /// 0 to 100. `None` when there is no output device.
    pub volume: Option<u32>,
    pub muted: bool,
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone)]
pub enum Command {
    Set(u32),
    /// Up or down by this many points. Turning it up also unmutes.
    Change(i32),
    ToggleMute,
    Use(String),
    /// Something changed. Read everything again.
    Refresh,
}

/// Start the audio thread. `report` is called on that thread, first with the
/// current state and then after every change.
pub fn start(report: impl Fn(State) + Send + 'static) -> Sender<Command> {
    let (send, receive) = channel();
    let own = send.clone();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_background() else {
            return;
        };
        let _ = serve(own, receive, &report);
    });
    send
}

fn serve(own: Sender<Command>, commands: Receiver<Command>, report: &dyn Fn(State)) -> Result<()> {
    // SAFETY: COM is ready on this thread.
    let list: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let device_events: IMMNotificationClient = DeviceEvents(own.clone()).into();
    // SAFETY: the client is kept alive until this function returns.
    unsafe { list.RegisterEndpointNotificationCallback(&device_events) }?;
    let volume_events: IAudioEndpointVolumeCallback = VolumeEvents(own).into();

    let mut endpoint = Endpoint::open(&list, &volume_events);
    let mut last = read(&list, endpoint.as_ref());
    report(last.clone());
    while let Ok(command) = commands.recv() {
        let volume = endpoint.as_ref().map(|e| &e.volume);
        // SAFETY: plain values; a null event context means "no particular app".
        unsafe {
            match command {
                Command::Set(level) => {
                    if let Some(v) = volume {
                        let level = level.min(100) as f32 / 100.0;
                        let _ = v.SetMasterVolumeLevelScalar(level, std::ptr::null());
                    }
                }
                Command::Change(by) => {
                    if let Some(v) = volume {
                        let now = v.GetMasterVolumeLevelScalar().unwrap_or(0.0) * 100.0;
                        let level = (now.round() as i32 + by).clamp(0, 100) as f32 / 100.0;
                        let _ = v.SetMasterVolumeLevelScalar(level, std::ptr::null());
                        if by > 0 {
                            let _ = v.SetMute(false, std::ptr::null());
                        }
                    }
                }
                Command::ToggleMute => {
                    if let Some(v) = volume {
                        let muted = v.GetMute().is_ok_and(|m| m.as_bool());
                        let _ = v.SetMute(!muted, std::ptr::null());
                    }
                }
                Command::Use(id) => {
                    let _ = set_default(&id);
                }
                Command::Refresh => {
                    // Reports come in bursts. Only the last one matters.
                    let mut waiting = commands.try_iter().peekable();
                    while waiting.next_if(|c| matches!(c, Command::Refresh)).is_some() {}
                    drop(waiting);
                    let current = default_id(&list);
                    if endpoint.as_ref().map(|e| &e.id) != current.as_ref() {
                        endpoint = Endpoint::open(&list, &volume_events);
                    }
                }
            }
        }
        let state = read(&list, endpoint.as_ref());
        if state != last {
            last = state.clone();
            report(state);
        }
    }
    Ok(())
}

/// The device sound comes out of now.
struct Endpoint {
    id: String,
    volume: IAudioEndpointVolume,
    events: IAudioEndpointVolumeCallback,
}

impl Endpoint {
    fn open(list: &IMMDeviceEnumerator, events: &IAudioEndpointVolumeCallback) -> Option<Self> {
        // SAFETY: COM is ready on this thread and all values are reference counted.
        unsafe {
            let device = list.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            volume.RegisterControlChangeNotify(events).ok()?;
            Some(Self {
                id: take_string(device.GetId().ok()?),
                volume,
                events: events.clone(),
            })
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        // SAFETY: matches the registration in `open`.
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.events) };
    }
}

fn default_id(list: &IMMDeviceEnumerator) -> Option<String> {
    // SAFETY: the string that comes back is freed by `take_string`.
    unsafe {
        let device = list.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        Some(take_string(device.GetId().ok()?))
    }
}

fn read(list: &IMMDeviceEnumerator, endpoint: Option<&Endpoint>) -> State {
    let current = endpoint.map(|e| e.id.as_str());
    // SAFETY: COM is ready on this thread.
    unsafe {
        State {
            volume: endpoint
                .and_then(|e| e.volume.GetMasterVolumeLevelScalar().ok())
                .map(|v| (v * 100.0).round() as u32),
            muted: endpoint.is_some_and(|e| e.volume.GetMute().is_ok_and(|m| m.as_bool())),
            devices: devices(list, current).unwrap_or_default(),
        }
    }
}

fn devices(list: &IMMDeviceEnumerator, current: Option<&str>) -> Result<Vec<Device>> {
    // SAFETY: as in `read`. Strings are freed by `take_string`.
    unsafe {
        let found = list.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for i in 0..found.GetCount()? {
            let device: IMMDevice = found.Item(i)?;
            let id = take_string(device.GetId()?);
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|s| s.GetValue(&FRIENDLY_NAME))
                .and_then(|v| PropVariantToStringAlloc(&v))
                .map(take_string)
                .unwrap_or_else(|_| "Speakers".to_string());
            out.push(Device {
                default: current == Some(id.as_str()),
                id,
                name,
            });
        }
        Ok(out)
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents(Sender<Command>);

impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let _ = self.0.send(Command::Refresh);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceEvents(Sender<Command>);

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.0.send(Command::Refresh);
        Ok(())
    }
}

impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.changed()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.changed()
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.changed()
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.changed()
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// UNDOCUMENTED: Windows has no public way to choose the default output. Audio
/// tools have used this interface since Windows 7. If Microsoft removes it,
/// creating the object fails and nothing changes. The unused methods are only
/// here to keep `set_default_endpoint` in the right place.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    unsafe fn get_mix_format(&self) -> HRESULT;
    unsafe fn get_device_format(&self) -> HRESULT;
    unsafe fn reset_device_format(&self) -> HRESULT;
    unsafe fn set_device_format(&self) -> HRESULT;
    unsafe fn get_processing_period(&self) -> HRESULT;
    unsafe fn set_processing_period(&self) -> HRESULT;
    unsafe fn get_share_mode(&self) -> HRESULT;
    unsafe fn set_share_mode(&self) -> HRESULT;
    unsafe fn get_property_value(&self) -> HRESULT;
    unsafe fn set_property_value(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn set_default(id: &str) -> Result<()> {
    let id = Wide::new(id);
    // SAFETY: the interface id is checked by COM before we get a pointer, and
    // `id` outlives the calls.
    unsafe {
        let policy: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL)?;
        for role in [eConsole, eMultimedia, eCommunications] {
            policy.set_default_endpoint(id.ptr(), role).ok()?;
        }
    }
    Ok(())
}
