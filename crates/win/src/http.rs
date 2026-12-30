//! Downloading one file over HTTPS with WinHTTP, which uses the proxy and the
//! certificates of Windows.

use std::ffi::c_void;

use crate_common::calendar::Address;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

use crate::text::Wide;
use crate::{Error, Result};

const PATIENCE_MS: i32 = 15_000;

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        match raw.is_null() {
            true => Err(Error::from_thread()),
            false => Ok(Self(raw)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// The status, such as 200, and what the server sent. Fails if that is more
/// than `most` bytes. Blocks, so never call it from a UI thread.
///
/// Redirects are followed, but by default never from HTTPS to HTTP.
pub fn get(address: &Address, most: usize) -> Result<(u32, Vec<u8>)> {
    let (host, path) = (Wide::new(&address.host), Wide::new(&address.path));
    // SAFETY: every string is NUL-terminated and outlives its call, every out
    // pointer is a live local with its real size, and the handles are closed
    // in the opposite order because they are dropped that way.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Crate"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(
            session.0,
            PATIENCE_MS,
            PATIENCE_MS,
            PATIENCE_MS,
            PATIENCE_MS,
        )?;
        let unpack = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        // Only makes the download smaller, so it may fail.
        let _ = WinHttpSetOption(
            Some(session.0),
            WINHTTP_OPTION_DECOMPRESSION,
            Some(&unpack.to_ne_bytes()),
        );
        let server = Handle::new(WinHttpConnect(session.0, host.ptr(), address.port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            path.ptr(),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;

        let mut body = Vec::new();
        let mut part = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                part.as_mut_ptr().cast(),
                part.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                return Ok((status, body));
            }
            body.extend_from_slice(&part[..read as usize]);
            if body.len() > most {
                return Err(Error::new(
                    windows::Win32::Foundation::E_BOUNDS,
                    "the file is too large",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the internet"]
    fn a_public_calendar_arrives() {
        let address = "https://calendar.google.com/calendar/ical/\
            en.uk%23holiday%40group.v.calendar.google.com/public/basic.ics";
        let address = Address::parse(address).unwrap();
        let (status, body) = get(&address, 10_000_000).unwrap();
        assert_eq!(status, 200);
        let text = String::from_utf8_lossy(&body);
        let calendar = crate_common::ical::Calendar::parse(&text).unwrap();
        assert!(calendar.name.is_some());
        let day = crate::text::local_clock().day;
        let year = calendar.occurrences(day - 365, day, |t| t);
        assert!(year.iter().any(|o| o.title.contains("Christmas")));
        assert!(get(&address, 100).is_err());
    }
}
