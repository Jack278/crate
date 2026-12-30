//! Turning icons and pictures into `Image`s.
//!
//! These calls can touch disk, COM and other processes. Never use them on a
//! user interface thread.

use std::mem::size_of;

use windows::core::Interface;
use windows::Win32::Foundation::{GENERIC_READ, HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHGetFileInfoW, SHGetImageList,
    SHGetStockIconInfo, SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
    SHGSI_SYSICONINDEX, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE, SHIL_SMALL, SHSTOCKICONINFO,
    SIID_DESKTOPPC, SIID_FOLDER, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
#[cfg(target_pointer_width = "64")]
use windows::Win32::UI::WindowsAndMessaging::GetClassLongPtrW;
#[cfg(target_pointer_width = "32")]
use windows::Win32::UI::WindowsAndMessaging::GetClassLongW as GetClassLongPtrW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, SendMessageTimeoutW, GCLP_HICON, HICON, ICONINFO, ICON_BIG,
    ICON_SMALL2, SMTO_ABORTIFHUNG, WM_GETICON,
};

use crate::draw::Image;
use crate::shell::AppWindow;
use crate::text::Wide;

struct OwnedBitmap(HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        // SAFETY: we own the bitmap and this is its last use.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Copy a bitmap as top-down 32-bit rows.
fn pixels(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut shape = BITMAP::default();
    // SAFETY: the size passed matches `shape`, and the row buffer is exactly
    // as large as the header describes. The device context is released again.
    unsafe {
        let size = size_of::<BITMAP>() as i32;
        if GetObjectW(bitmap.into(), size, Some((&raw mut shape).cast())) == 0 {
            return None;
        }
        let (width, height) = (shape.bmWidth, shape.bmHeight.abs());
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; width as usize * height as usize * 4];
        let dc = CreateCompatibleDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(data.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        (rows == height).then_some((width as u32, height as u32, data))
    }
}

fn premultiply(data: &mut [u8]) {
    for p in data.chunks_exact_mut(4) {
        let a = u16::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
}

/// Convert an icon. The caller keeps ownership of it.
pub(crate) fn from_hicon(icon: HICON) -> Option<Image> {
    let mut info = ICONINFO::default();
    // SAFETY: `info` is a live local. On success we own both bitmaps, and the
    // guards below free them on every path. A stale icon makes this fail.
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let mask = OwnedBitmap(info.hbmMask);
    let colour = OwnedBitmap(info.hbmColor);
    // Black and white icons have no colour bitmap. They are too rare to matter.
    if colour.0.is_invalid() {
        return None;
    }
    let (width, height, mut data) = pixels(colour.0)?;
    if data.chunks_exact(4).all(|p| p[3] == 0) {
        // An old icon without transparency. Its mask is white where it is clear.
        let (_, _, mask) = pixels(mask.0)?;
        for (p, m) in data.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            p[3] = if m[0] == 0 { 255 } else { 0 };
        }
    }
    premultiply(&mut data);
    Image::new(width, height, data)
}

/// Copy a menu picture. The caller keeps ownership of it.
pub(crate) fn from_bitmap(bitmap: HBITMAP) -> Option<Image> {
    let (width, height, mut data) = pixels(bitmap)?;
    if data.chunks_exact(4).all(|p| p[3] == 0) {
        data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if data
        .chunks_exact(4)
        .any(|p| p[..3].iter().any(|c| *c > p[3]))
    {
        premultiply(&mut data);
    }
    Image::new(width, height, data)
}

/// The icon that every file with this ending has, or a plain folder's. Does
/// not touch the disk. An empty ending gives the plain file icon.
pub fn for_type(extension: &str, folder: bool, size: i32) -> Option<Image> {
    // Windows fills its icon list as it goes, and now and then gives nothing
    // back if two threads ask at the same time.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock();
    let name = Wide::new(&match folder {
        true => "folder".to_string(),
        false => format!("file.{extension}"),
    });
    let kind = if folder {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    let mut info = SHFILEINFOW::default();
    // SAFETY: `info` is a live local whose size is passed.
    unsafe {
        let flags = SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES;
        let bytes = size_of::<SHFILEINFOW>() as u32;
        if SHGetFileInfoW(name.ptr(), kind, Some(&mut info), bytes, flags) == 0 {
            return None;
        }
    }
    from_system_list(info.iIcon, size)
}

/// Windows' picture for a computer, or for a folder that one shares.
pub fn for_network(computer: bool, size: i32) -> Option<Image> {
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    let which = if computer {
        SIID_DESKTOPPC
    } else {
        SIID_FOLDER
    };
    // SAFETY: `info` is a live local that says its own size. Without the flag
    // for an icon, nothing comes back that must be freed.
    unsafe { SHGetStockIconInfo(which, SHGSI_SYSICONINDEX, &mut info) }.ok()?;
    from_system_list(info.iSysImageIndex, size)
}

/// An icon from the list that Windows keeps for all programs.
fn from_system_list(index: i32, size: i32) -> Option<Image> {
    let list = match size {
        ..=16 => SHIL_SMALL,
        17..=32 => SHIL_LARGE,
        33..=48 => SHIL_EXTRALARGE,
        _ => SHIL_JUMBO,
    };
    // SAFETY: the icon that comes back is ours, and is destroyed after copying.
    unsafe {
        let list: IImageList = SHGetImageList(list as i32).ok()?;
        let icon = list.GetIcon(index, ILD_TRANSPARENT.0).ok()?;
        let image = from_hicon(icon);
        let _ = DestroyIcon(icon);
        image
    }
}

/// What Windows calls files with this ending, such as "Text Document".
pub fn type_name(extension: &str, folder: bool) -> String {
    let name = Wide::new(&format!("file.{extension}"));
    let kind = if folder {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    let mut info = SHFILEINFOW::default();
    // SAFETY: as in `for_type`.
    unsafe {
        let flags = SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES;
        let bytes = size_of::<SHFILEINFOW>() as u32;
        SHGetFileInfoW(name.ptr(), kind, Some(&mut info), bytes, flags);
    }
    // A copy, because the structure is packed on 32-bit Windows.
    let name = info.szTypeName;
    crate::text::from_wide(&name)
}

/// A tray icon handle from another process, as sent over WM_COPYDATA.
pub fn from_tray(handle: u32) -> Option<Image> {
    from_hicon(HICON(handle as i32 as isize as *mut _))
}

/// The icon a window shows. A hung window is skipped after a short wait.
pub fn from_window(window: AppWindow) -> Option<Image> {
    let hwnd: HWND = window.hwnd();
    for size in [ICON_BIG, ICON_SMALL2] {
        let mut icon = 0usize;
        // SAFETY: `icon` is a live local. WM_GETICON carries no pointers.
        unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(size as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut icon),
            )
        };
        if let Some(image) = from_hicon(HICON(icon as *mut _)) {
            return Some(image);
        }
    }
    // SAFETY: takes plain values.
    let icon = unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) };
    from_hicon(HICON(icon as *mut _))
}

/// The icon or thumbnail for a file, folder or `shell:` address.
/// Needs `Com::for_shell` on this thread.
pub fn from_path(path: &str, size: i32, thumbnail: bool) -> Option<Image> {
    let path = Wide::new(path);
    let mut flags = SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK;
    if !thumbnail {
        flags |= SIIGBF_ICONONLY;
    }
    // SAFETY: `path` is live, and we own the bitmap that comes back.
    let bitmap = unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(path.ptr(), None).ok()?;
        OwnedBitmap(factory.GetImage(SIZE { cx: size, cy: size }, flags).ok()?)
    };
    let (width, height, mut data) = pixels(bitmap.0)?;
    if data.iter().all(|b| *b == 0) {
        return None;
    }
    if data.chunks_exact(4).all(|p| p[3] == 0) {
        data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if data
        .chunks_exact(4)
        .any(|p| p[..3].iter().any(|c| *c > p[3]))
    {
        // The shell returns both kinds. A colour above its alpha gives it away.
        premultiply(&mut data);
    }
    Image::new(width, height, data)
}

/// Read a picture file and shrink it to cover `width` by `height`.
/// Needs COM on this thread.
pub fn from_picture(path: &str, width: u32, height: u32) -> Option<Image> {
    picture(path, |w, h| {
        (f64::from(width) / f64::from(w)).max(f64::from(height) / f64::from(h))
    })
    .map(|(image, _)| image)
}

/// Like `from_picture`, but the whole picture fits into the space. Also returns
/// its real size.
pub fn fit_picture(path: &str, width: u32, height: u32) -> Option<(Image, (u32, u32))> {
    picture(path, |w, h| {
        (f64::from(width) / f64::from(w)).min(f64::from(height) / f64::from(h))
    })
}

fn picture(path: &str, scale: impl Fn(u32, u32) -> f64) -> Option<(Image, (u32, u32))> {
    let path = Wide::new(path);
    // SAFETY: every pointer is to a live local, and the pixel buffer is sized
    // from the same width and height that are passed with it.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = wic
            .CreateDecoderFromFilename(
                path.ptr(),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        // Never enlarge here: the graphics card does that for free.
        let real = (w, h);
        let scale = scale(w, h).min(1.0);
        let w = ((w as f64 * scale).round() as u32).clamp(1, 16_384);
        let h = ((h as f64 * scale).round() as u32).clamp(1, 16_384);
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, w, h, WICBitmapInterpolationModeFant)
            .ok()?;
        let converter = wic.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let source: windows::Win32::Graphics::Imaging::IWICBitmapSource = converter.cast().ok()?;
        let mut data = vec![0u8; w as usize * h as usize * 4];
        source.CopyPixels(std::ptr::null(), w * 4, &mut data).ok()?;
        Some((Image::new(w, h, data)?, real))
    }
}
