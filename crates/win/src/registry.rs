//! Registry access. Writes are limited to the current user on purpose: Crate
//! never changes machine-wide settings.
//!
//! Reads always use the 64-bit view, because Windows would otherwise show a
//! 32-bit build of Crate other machine-wide keys than Explorer sees.

use windows::core::PWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
use windows::Win32::System::Registry::*;

use crate::text::{from_wide, Wide};
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
}

impl Hive {
    fn key(self) -> HKEY {
        match self {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        }
    }
}

fn read_raw(hive: Hive, path: &str, name: &str, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let (path, name) = (Wide::new(path), Wide::new(name));
    let mut size = 0u32;
    // SAFETY: strings are NUL-terminated and live; no data buffer is passed,
    // so the call only reports the size.
    let status = unsafe {
        RegGetValueW(
            hive.key(),
            path.ptr(),
            name.ptr(),
            kind | RRF_SUBKEY_WOW6464KEY,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.is_err() && status != ERROR_MORE_DATA {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` is `size` bytes long and `size` is passed with it.
    let status = unsafe {
        RegGetValueW(
            hive.key(),
            path.ptr(),
            name.ptr(),
            kind | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    data.truncate(size as usize);
    Some(data)
}

/// Read a string. `REG_EXPAND_SZ` values come back expanded.
pub fn read_string(hive: Hive, path: &str, name: &str) -> Option<String> {
    let bytes = read_raw(hive, path, name, RRF_RT_REG_SZ)?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(from_wide(&units))
}

pub fn read_binary(hive: Hive, path: &str, name: &str) -> Option<Vec<u8>> {
    read_raw(hive, path, name, RRF_RT_REG_BINARY)
}

pub fn read_u32(hive: Hive, path: &str, name: &str) -> Option<u32> {
    let bytes = read_raw(hive, path, name, RRF_RT_REG_DWORD)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// Write a string under `HKEY_CURRENT_USER`, creating the key if needed.
pub fn write_user_string(path: &str, name: &str, value: &str) -> Result<()> {
    let (path, name, value) = (Wide::new(path), Wide::new(name), Wide::new(value));
    // SAFETY: all strings are live and NUL-terminated, and the length counts
    // the terminator as REG_SZ requires.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            path.ptr(),
            name.ptr(),
            REG_SZ.0,
            Some(value.ptr().0.cast()),
            value.byte_len(),
        )
    }
    .ok()
}

pub fn write_user_u32(path: &str, name: &str, value: u32) -> Result<()> {
    let (path, name) = (Wide::new(path), Wide::new(name));
    // SAFETY: `value` is a live u32 and its exact size is passed.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            path.ptr(),
            name.ptr(),
            REG_DWORD.0,
            Some((&raw const value).cast()),
            4,
        )
    }
    .ok()
}

/// Delete a value under `HKEY_CURRENT_USER`. A missing value is a success.
pub fn delete_user_value(path: &str, name: &str) -> Result<()> {
    let (path, name) = (Wide::new(path), Wide::new(name));
    // SAFETY: both strings are live and NUL-terminated.
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.ptr(), name.ptr()) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    status.ok()
}

/// Delete a key under `HKEY_CURRENT_USER` and everything in it. A missing key
/// is a success.
pub fn delete_user_key(path: &str) -> Result<()> {
    // An empty path would mean the whole hive.
    assert!(!path.is_empty());
    let path = Wide::new(path);
    // SAFETY: the string is live and NUL-terminated.
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.ptr()) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    status.ok()
}

/// Create a key that Windows discards when the user signs out.
/// Returns true if it did not exist, so it is a once-per-session latch.
pub fn create_session_latch(path: &str) -> Result<bool> {
    let path = Wide::new(path);
    let mut key = HKEY::default();
    let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
    // SAFETY: the out pointers are live locals. On success we own `key` and
    // close it straight away.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.ptr(),
            None,
            None,
            REG_OPTION_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            Some(&mut disposition),
        )
        .ok()?;
        let _ = RegCloseKey(key);
    }
    Ok(disposition == REG_CREATED_NEW_KEY)
}

/// The names of every value in a key. Empty if the key does not exist.
pub fn value_names(hive: Hive, path: &str) -> Vec<String> {
    let path = Wide::new(path);
    let mut key = HKEY::default();
    // SAFETY: `key` is a live out pointer, closed below on every path.
    if unsafe {
        RegOpenKeyExW(
            hive.key(),
            path.ptr(),
            None,
            KEY_READ | KEY_WOW64_64KEY,
            &mut key,
        )
    }
    .is_err()
    {
        return Vec::new();
    }
    let mut names = Vec::new();
    // Registry value names are at most 16,383 characters.
    let mut buffer = vec![0u16; 16_384];
    for index in 0.. {
        let mut len = buffer.len() as u32;
        // SAFETY: `len` holds the capacity on entry and the length on return.
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS || status.is_err() {
            break;
        }
        names.push(from_wide(&buffer[..len as usize]));
    }
    // SAFETY: we own `key` and do not use it again.
    let _ = unsafe { RegCloseKey(key) };
    names
}

/// The names of every key inside a key. Empty if it does not exist.
pub fn key_names(hive: Hive, path: &str) -> Vec<String> {
    let path = Wide::new(path);
    let mut key = HKEY::default();
    // SAFETY: `key` is a live out pointer, closed below on every path.
    if unsafe {
        RegOpenKeyExW(
            hive.key(),
            path.ptr(),
            None,
            KEY_READ | KEY_WOW64_64KEY,
            &mut key,
        )
    }
    .is_err()
    {
        return Vec::new();
    }
    let mut names = Vec::new();
    // Key names are at most 255 characters.
    let mut buffer = [0u16; 256];
    for index in 0.. {
        let mut len = buffer.len() as u32;
        // SAFETY: `len` holds the capacity on entry and the length on return.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS || status.is_err() {
            break;
        }
        names.push(from_wide(&buffer[..len as usize]));
    }
    // SAFETY: we own `key` and do not use it again.
    let _ = unsafe { RegCloseKey(key) };
    names
}
