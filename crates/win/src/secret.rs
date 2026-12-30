//! Text that only this Windows user can read back, for what works like a
//! password. Windows keeps the key.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::Result;

fn blob(bytes: &mut [u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    }
}

/// Copy what Windows allocated, and free it.
///
/// # Safety
/// `out` must have been filled in by one of the two calls below.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    // SAFETY: promised by the caller.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        bytes
    }
}

/// Encrypt some text. The result is made of the digits 0 to f.
pub fn protect(text: &str) -> Result<String> {
    let mut bytes = text.as_bytes().to_vec();
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the input lives until the end, and `out` is only read after
    // Windows has filled it in.
    let sealed = unsafe {
        CryptProtectData(
            &blob(&mut bytes),
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )?;
        take(out)
    };
    Ok(sealed.iter().map(|b| format!("{b:02x}")).collect())
}

/// `None` if another user made it, or if it is damaged.
pub fn reveal(sealed: &str) -> Option<String> {
    if sealed.is_empty() || !sealed.is_ascii() || sealed.len() % 2 != 0 {
        return None;
    }
    let mut bytes = (0..sealed.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&sealed[i..i + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    let text = unsafe {
        CryptUnprotectData(
            &blob(&mut bytes),
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .ok()?;
        take(out)
    };
    String::from_utf8(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_and_is_not_readable() {
        let sealed = protect("https://a.com/private-é").unwrap();
        assert!(sealed.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(reveal(&sealed).as_deref(), Some("https://a.com/private-é"));
        for bad in ["", "0", "zz", "00ff", "éé", &sealed[2..]] {
            assert_eq!(reveal(bad), None);
        }
    }
}
