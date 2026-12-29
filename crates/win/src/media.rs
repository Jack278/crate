//! Plays audio and video files with what Windows has built in. Nothing of it
//! is loaded before the first file is played.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use windows::core::{implement, s, w, Interface, BSTR, HRESULT, PCSTR};
use windows::Win32::Foundation::{HMODULE, RECT, S_OK};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnDemand,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
    IMFMediaEngineClassFactory, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl, MFARGB,
    MFSTARTUP_LITE, MF_MEDIA_ENGINE_AUDIOONLY, MF_MEDIA_ENGINE_CALLBACK,
    MF_MEDIA_ENGINE_DXGI_MANAGER, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::draw::Image;
use crate::{Error, Result};

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type CreateAttributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type CreateManager =
    unsafe extern "system" fn(*mut u32, *mut Option<IMFDXGIDeviceManager>) -> HRESULT;

/// Windows' media library. Some editions come without it, so Crate must not
/// depend on it to start.
struct Library {
    attributes: CreateAttributes,
    manager: CreateManager,
}

fn library() -> Option<&'static Library> {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            // SAFETY: a system library that stays loaded for good. The types
            // are those of the functions in mfapi.h.
            unsafe {
                let flags = LOAD_LIBRARY_SEARCH_SYSTEM32;
                let library = LoadLibraryExW(w!("mfplat.dll"), None, flags).ok()?;
                let find = |name: PCSTR| GetProcAddress(library, name);
                type Any = unsafe extern "system" fn() -> isize;
                let startup = std::mem::transmute::<Any, Startup>(find(s!("MFStartup"))?);
                let attributes = find(s!("MFCreateAttributes"))?;
                let manager = find(s!("MFCreateDXGIDeviceManager"))?;
                let library = Library {
                    attributes: std::mem::transmute::<Any, CreateAttributes>(attributes),
                    manager: std::mem::transmute::<Any, CreateManager>(manager),
                };
                startup(MF_VERSION, MFSTARTUP_LITE).ok().ok()?;
                Some(library)
            }
        })
        .as_ref()
}

/// The engine insists on telling somebody. `Player::tick` asks instead, which
/// keeps everything on one thread.
#[implement(IMFMediaEngineNotify)]
struct Deaf;

impl IMFMediaEngineNotify_Impl for Deaf_Impl {
    fn EventNotify(&self, _: u32, _: usize, _: u32) -> Result<()> {
        Ok(())
    }
}

/// Decodes and shrinks video on the graphics card.
struct Card {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    manager: IMFDXGIDeviceManager,
}

impl Card {
    fn new(library: &Library) -> Option<Card> {
        let (mut device, mut context) = (None, None);
        let (mut manager, mut token) = (None, 0);
        // SAFETY: all out values are live locals. The engine uses the device
        // from threads of its own, so the device is told to protect itself.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .ok()?;
            let (device, context): (ID3D11Device, _) = (device?, context?);
            let _ = device
                .cast::<ID3D11Multithread>()
                .ok()?
                .SetMultithreadProtected(true);
            (library.manager)(&mut token, &mut manager).ok().ok()?;
            let manager = manager?;
            manager.ResetDevice(&device, token).ok()?;
            Some(Card {
                device,
                context,
                manager,
            })
        }
    }

    fn texture(&self, (width, height): (u32, u32), read: bool) -> Result<ID3D11Texture2D> {
        let shape = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if read {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: if read {
                0
            } else {
                D3D11_BIND_RENDER_TARGET.0 as u32
            },
            CPUAccessFlags: if read {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: `shape` and `texture` are live locals.
        unsafe {
            self.device
                .CreateTexture2D(&shape, None, Some(&mut texture))
        }?;
        texture.ok_or_else(Error::from_thread)
    }
}

/// Where the engine puts a picture, and how it gets from there to memory.
enum Surface {
    Card {
        target: ID3D11Texture2D,
        read: ID3D11Texture2D,
    },
    Memory(IWICBitmap),
}

/// One file that plays or could play. Dropping it stops it at once.
pub struct Player {
    engine: IMFMediaEngine,
    card: Option<Card>,
    surface: RefCell<Option<(Surface, (u32, u32))>>,
    picture: RefCell<Option<Rc<Image>>>,
}

impl Player {
    /// Start reading a file. Needs COM on this thread.
    pub fn open(path: &str, video: bool) -> Result<Player> {
        let library = library().ok_or_else(Error::from_thread)?;
        let card = video.then(|| Card::new(library)).flatten();
        // SAFETY: COM is ready on this thread and all values are live. The
        // engine keeps what it needs by reference count.
        unsafe {
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let mut attributes = None;
            (library.attributes)(&mut attributes, 3).ok()?;
            let attributes: IMFAttributes = attributes.ok_or_else(Error::from_thread)?;
            let notify: IMFMediaEngineNotify = Deaf.into();
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            let format = DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32;
            attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, format)?;
            if let Some(card) = &card {
                attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &card.manager)?;
            }
            let flags = if video {
                0
            } else {
                MF_MEDIA_ENGINE_AUDIOONLY.0 as u32
            };
            let player = Player {
                engine: factory.CreateInstance(flags, &attributes)?,
                card,
                surface: RefCell::default(),
                picture: RefCell::default(),
            };
            player.engine.SetSource(&BSTR::from(path))?;
            Ok(player)
        }
    }

    pub fn play(&self) {
        // SAFETY: the engine is ours and has not been shut down. The same goes
        // for every other call on it below.
        unsafe {
            if self.ended() {
                let _ = self.engine.SetCurrentTime(0.0);
            }
            let _ = self.engine.Play();
        }
    }

    pub fn pause(&self) {
        // SAFETY: as in `play`.
        let _ = unsafe { self.engine.Pause() };
    }

    pub fn playing(&self) -> bool {
        // SAFETY: as in `play`.
        let paused = unsafe { self.engine.IsPaused() }.as_bool();
        !paused && !self.ended() && !self.failed()
    }

    fn ended(&self) -> bool {
        // SAFETY: as in `play`.
        unsafe { self.engine.IsEnded() }.as_bool()
    }

    /// Windows cannot read this file, or has no decoder for it.
    pub fn failed(&self) -> bool {
        // SAFETY: as in `play`.
        unsafe { self.engine.GetError() }.is_ok()
    }

    /// Whether a jump to another time is still under way.
    pub fn seeking(&self) -> bool {
        // SAFETY: as in `play`.
        unsafe { self.engine.IsSeeking() }.as_bool()
    }

    /// Where it is, in seconds.
    pub fn position(&self) -> f64 {
        // SAFETY: as in `play`.
        unsafe { self.engine.GetCurrentTime() }.max(0.0)
    }

    /// How long it is, once that is known. A live stream has no length.
    pub fn length(&self) -> Option<f64> {
        // SAFETY: as in `play`.
        let length = unsafe { self.engine.GetDuration() };
        (length.is_finite() && length > 0.0).then_some(length)
    }

    /// Jump to a part of the whole, from 0 to 1.
    pub fn seek(&self, part: f64) {
        if let Some(length) = self.length() {
            // SAFETY: as in `play`.
            let _ = unsafe { self.engine.SetCurrentTime(part.clamp(0.0, 1.0) * length) };
        }
    }

    pub fn mute(&self, muted: bool) {
        // SAFETY: as in `play`.
        let _ = unsafe { self.engine.SetMuted(muted) };
    }

    /// Fetch the picture for this moment, no larger than `room`. True if it is
    /// a new one.
    pub fn tick(&self, room: (u32, u32)) -> bool {
        // SAFETY: as in `play`. The call is spelled out because the wrapper
        // hides the difference between a new picture and none.
        let new = unsafe {
            let mut time = 0;
            let tick = Interface::vtable(&self.engine).OnVideoStreamTick;
            self.engine.HasVideo().as_bool() && tick(self.engine.as_raw(), &mut time) == S_OK
        };
        new && self.redo(room)
    }

    /// Fetch the same picture again, for example because there is more room.
    pub fn redo(&self, room: (u32, u32)) -> bool {
        let image = self.fetch(room);
        let found = image.is_some();
        if let Some(image) = image {
            self.picture.replace(Some(Rc::new(image)));
        }
        found
    }

    /// The latest picture of a video.
    pub fn picture(&self) -> Option<Rc<Image>> {
        self.picture.borrow().clone()
    }

    /// How large the picture is on the screen: as large as fits, and never
    /// larger than it is.
    fn size_in(&self, room: (u32, u32)) -> Option<(u32, u32)> {
        let (mut width, mut height) = (0, 0);
        let (mut across, mut down) = (0, 0);
        // SAFETY: as in `play`, and all out values are live locals.
        unsafe {
            self.engine
                .GetNativeVideoSize(Some(&mut width), Some(&mut height))
                .ok()?;
            self.engine
                .GetVideoAspectRatio(Some(&mut across), Some(&mut down))
                .ok()?;
        }
        fit((width, height), (across, down), room)
    }

    fn fetch(&self, room: (u32, u32)) -> Option<Image> {
        let size = self.size_in(room)?;
        let mut slot = self.surface.borrow_mut();
        if slot.as_ref().is_none_or(|s| s.1 != size) {
            *slot = Some((self.surface(size).ok()?, size));
        }
        let (surface, _) = slot.as_ref()?;
        let all = RECT {
            left: 0,
            top: 0,
            right: size.0 as i32,
            bottom: size.1 as i32,
        };
        let border = MFARGB::default();
        let row = size.0 as usize * 4;
        let mut pixels = vec![0; row * size.1 as usize];
        // SAFETY: both kinds of surface are exactly `size` large. Mapped
        // memory holds `RowPitch` bytes for each row, is only read while it is
        // mapped, and only as many rows as there are.
        unsafe {
            match (surface, &self.card) {
                (Surface::Card { target, read }, Some(card)) => {
                    self.engine
                        .TransferVideoFrame(target, None, &all, Some(&border))
                        .ok()?;
                    card.context.CopyResource(read, target);
                    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                    card.context
                        .Map(read, 0, D3D11_MAP_READ, 0, Some(&mut map))
                        .ok()?;
                    let start = map.pData.cast::<u8>();
                    for (i, line) in pixels.chunks_exact_mut(row).enumerate() {
                        let from = start.add(i * map.RowPitch as usize);
                        std::ptr::copy_nonoverlapping(from, line.as_mut_ptr(), row);
                    }
                    card.context.Unmap(read, 0);
                }
                (Surface::Memory(bitmap), _) => {
                    self.engine
                        .TransferVideoFrame(bitmap, None, &all, Some(&border))
                        .ok()?;
                    bitmap
                        .CopyPixels(std::ptr::null(), row as u32, &mut pixels)
                        .ok()?;
                }
                _ => return None,
            }
        }
        // Video has no transparency, and not every decoder says so.
        pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        Image::new(size.0, size.1, pixels)
    }

    fn surface(&self, size: (u32, u32)) -> Result<Surface> {
        if let Some(card) = &self.card {
            return Ok(Surface::Card {
                target: card.texture(size, false)?,
                read: card.texture(size, true)?,
            });
        }
        // SAFETY: COM is ready on this thread.
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let format = &GUID_WICPixelFormat32bppPBGRA;
            wic.CreateBitmap(size.0, size.1, format, WICBitmapCacheOnDemand)
                .map(Surface::Memory)
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: the last use of the engine. This lets go of the file.
        let _ = unsafe { self.engine.Shutdown() };
    }
}

/// The largest size with the right shape that fits, but no larger than real.
fn fit(real: (u32, u32), shape: (u32, u32), room: (u32, u32)) -> Option<(u32, u32)> {
    if [real.0, real.1, room.0, room.1].contains(&0) {
        return None;
    }
    let (across, down) = match shape {
        (0, _) | (_, 0) => real,
        shape => shape,
    };
    // Some videos have pixels that are not square. Keep the height.
    let height = f64::from(real.1);
    let width = height * f64::from(across) / f64::from(down);
    let scale = (f64::from(room.0) / width)
        .min(f64::from(room.1) / height)
        .min(1.0);
    let side = |length: f64| ((length * scale).round() as u32).clamp(1, 8192);
    Some((side(width), side(height)))
}

/// Seconds as `1:02:03` or `2:03`.
pub fn time_text(seconds: f64) -> String {
    let all = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape() {
        assert_eq!(fit((1920, 1080), (16, 9), (960, 900)), Some((960, 540)));
        assert_eq!(fit((640, 360), (16, 9), (4000, 4000)), Some((640, 360)));
        assert_eq!(fit((720, 576), (16, 9), (4000, 4000)), Some((1024, 576)));
        assert_eq!(fit((100, 50), (0, 0), (50, 50)), Some((50, 25)));
        assert_eq!(fit((0, 0), (1, 1), (50, 50)), None);
    }

    #[test]
    fn times_are_short() {
        assert_eq!(time_text(0.4), "0:00");
        assert_eq!(time_text(75.9), "1:15");
        assert_eq!(time_text(3723.0), "1:02:03");
        assert_eq!(time_text(f64::NAN), "0:00");
    }
}
