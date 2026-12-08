//! Encrypted storage for secrets using Windows DPAPI (tied to your Windows user).
use crate::win::*;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

const ENTROPY: &[u8] = b"RoAFK-vault-v1";

pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = DATA_BLOB { cb: data.len() as u32, pb: data.as_ptr() as *mut u8 };
        let ent = DATA_BLOB { cb: ENTROPY.len() as u32, pb: ENTROPY.as_ptr() as *mut u8 };
        let mut out = DATA_BLOB { cb: 0, pb: null_mut() };
        // flag 1 = CRYPTPROTECT_UI_FORBIDDEN
        if CryptProtectData(&input, null(), &ent, null(), null(), 1, &mut out) == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
        LocalFree(out.pb as *mut c_void);
        Some(v)
    }
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = DATA_BLOB { cb: data.len() as u32, pb: data.as_ptr() as *mut u8 };
        let ent = DATA_BLOB { cb: ENTROPY.len() as u32, pb: ENTROPY.as_ptr() as *mut u8 };
        let mut out = DATA_BLOB { cb: 0, pb: null_mut() };
        if CryptUnprotectData(&input, null_mut(), &ent, null(), null(), 1, &mut out) == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
        LocalFree(out.pb as *mut c_void);
        Some(v)
    }
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub fn encrypt_str(s: &str) -> Option<String> {
    protect(s.as_bytes()).map(|b| to_hex(&b))
}

pub fn decrypt_str(hex: &str) -> Option<String> {
    let bytes = from_hex(hex)?;
    String::from_utf8(unprotect(&bytes)?).ok()
}
