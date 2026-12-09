//! Per-user encryption helpers for sensitive credentials persisted in `config.json`.
//!
//! On Windows, secrets are protected with Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`
//! with `CRYPTPROTECT_UI_FORBIDDEN` and application-scoped entropy) bound to the current Windows
//! user account and encoded as `dpapi:v2:<base64>`, while transparently decrypting legacy
//! `dpapi:v1:<base64>` payloads.

pub const DPAPI_V1_PREFIX: &str = "dpapi:v1:";
pub const DPAPI_PREFIX: &str = "dpapi:v2:";

#[cfg(target_os = "windows")]
const DPAPI_V2_ENTROPY: &[u8] = b"MotlySCL::DPAPI::Credential::v2";

/// Returns `true` when `value` already carries a Windows DPAPI envelope prefix (`v1` or `v2`).
pub fn is_protected_secret(value: &str) -> bool {
    value.starts_with(DPAPI_PREFIX) || value.starts_with(DPAPI_V1_PREFIX)
}

/// Returns `true` when `value` carries the legacy `dpapi:v1:` envelope (eligible for upgrade to `v2`).
pub fn is_legacy_v1_secret(value: &str) -> bool {
    value.starts_with(DPAPI_V1_PREFIX)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if input.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn decode_base64(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = encoded.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("Invalid base64 length".to_string());
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let (quads, _) = bytes.as_chunks::<4>();
    let num_quads = quads.len();
    for (idx, quad) in quads.iter().enumerate() {
        let is_last = idx + 1 == num_quads;
        let c0 = decode_b64_char(quad[0])?;
        let c1 = decode_b64_char(quad[1])?;
        let pad2 = quad[2] == b'=';
        let pad3 = quad[3] == b'=';

        if !is_last && (pad2 || pad3) {
            return Err("Unexpected base64 padding".to_string());
        }
        if pad2 && !pad3 {
            return Err("Malformed base64 padding".to_string());
        }

        let c2 = if pad2 { 0 } else { decode_b64_char(quad[2])? };
        let c3 = if pad3 { 0 } else { decode_b64_char(quad[3])? };
        let triple = ((c0 as u32) << 18) | ((c1 as u32) << 12) | ((c2 as u32) << 6) | (c3 as u32);

        out.push(((triple >> 16) & 0xff) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn decode_b64_char(b: u8) -> Result<u8, String> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(format!("Invalid base64 byte: 0x{b:02x}")),
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    use super::{
        decode_base64, encode_base64, is_protected_secret, DPAPI_PREFIX, DPAPI_V1_PREFIX,
        DPAPI_V2_ENTROPY,
    };

    fn entropy_blob_v2() -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: DPAPI_V2_ENTROPY.len() as u32,
            pbData: DPAPI_V2_ENTROPY.as_ptr() as *mut u8,
        }
    }

    fn zeroize_and_free(ptr: *mut u8, len: usize) {
        if ptr.is_null() {
            return;
        }
        if len > 0 {
            // Volatile writes prevent dead-store elimination of plaintext before LocalFree.
            unsafe {
                let slice = std::slice::from_raw_parts_mut(ptr, len);
                for byte in slice {
                    std::ptr::write_volatile(byte, 0);
                }
            }
        }
        unsafe {
            LocalFree(ptr as HLOCAL);
        }
    }

    pub fn protect_secret(plaintext: &str) -> Result<String, String> {
        if plaintext.is_empty() || plaintext.starts_with(DPAPI_PREFIX) {
            return Ok(plaintext.to_string());
        }
        if is_protected_secret(plaintext) {
            let plain = unprotect_secret(plaintext)?;
            return protect_secret(&plain);
        }
        let cb_data = u32::try_from(plaintext.len())
            .map_err(|_| "Secret exceeds DPAPI maximum length".to_string())?;
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: cb_data,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let entropy = entropy_blob_v2();
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };

        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            if !out_blob.pbData.is_null() {
                unsafe {
                    LocalFree(out_blob.pbData as HLOCAL);
                }
            }
            return Err("Windows DPAPI CryptProtectData failed".to_string());
        }

        let cipher = if !out_blob.pbData.is_null() && out_blob.cbData > 0 {
            let bytes =
                unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }
                    .to_vec();
            unsafe {
                LocalFree(out_blob.pbData as HLOCAL);
            }
            bytes
        } else {
            if !out_blob.pbData.is_null() {
                unsafe {
                    LocalFree(out_blob.pbData as HLOCAL);
                }
            }
            return Err("Windows DPAPI returned empty ciphertext".to_string());
        };

        Ok(format!("{DPAPI_PREFIX}{}", encode_base64(&cipher)))
    }

    pub fn unprotect_secret(stored: &str) -> Result<String, String> {
        let (b64, use_v2_entropy) = if let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) {
            (b64, true)
        } else if let Some(b64) = stored.strip_prefix(DPAPI_V1_PREFIX) {
            (b64, false)
        } else {
            return Ok(stored.to_string());
        };
        let mut cipher = decode_base64(b64)?;
        if cipher.is_empty() {
            return Err("Encrypted secret payload is empty".to_string());
        }
        let cb_data = u32::try_from(cipher.len())
            .map_err(|_| "Ciphertext exceeds DPAPI maximum length".to_string())?;
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: cb_data,
            pbData: cipher.as_mut_ptr(),
        };
        let entropy = entropy_blob_v2();
        let entropy_ptr: *const CRYPT_INTEGER_BLOB = if use_v2_entropy {
            &entropy
        } else {
            std::ptr::null()
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };

        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                std::ptr::null_mut(),
                entropy_ptr,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            if !out_blob.pbData.is_null() {
                unsafe {
                    LocalFree(out_blob.pbData as HLOCAL);
                }
            }
            return Err("Windows DPAPI CryptUnprotectData failed".to_string());
        }

        let plain_bytes = if !out_blob.pbData.is_null() && out_blob.cbData > 0 {
            let len = out_blob.cbData as usize;
            let bytes = unsafe { std::slice::from_raw_parts(out_blob.pbData, len) }.to_vec();
            zeroize_and_free(out_blob.pbData, len);
            bytes
        } else {
            zeroize_and_free(out_blob.pbData, 0);
            Vec::new()
        };

        String::from_utf8(plain_bytes)
            .map_err(|e| format!("Decrypted DPAPI secret is not valid UTF-8: {e}"))
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::is_protected_secret;

    pub fn protect_secret(plaintext: &str) -> Result<String, String> {
        Ok(plaintext.to_string())
    }

    pub fn unprotect_secret(stored: &str) -> Result<String, String> {
        if is_protected_secret(stored) {
            return Err("Windows DPAPI secret cannot be decrypted on non-Windows platform".to_string());
        }
        Ok(stored.to_string())
    }
}

/// Encrypts `plaintext` for local persistence (`dpapi:v1:<base64>` on Windows).
pub fn protect_secret(plaintext: &str) -> Result<String, String> {
    imp::protect_secret(plaintext)
}

/// Decrypts a persisted secret (`dpapi:v1:<base64>` on Windows) or returns legacy plaintext as-is.
pub fn unprotect_secret(stored: &str) -> Result<String, String> {
    imp::unprotect_secret(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_covers_padding_and_utf8() {
        let cases: &[&[u8]] = &[
            b"",
            b"a",
            b"ab",
            b"abc",
            b"2-298612-123456-AbCdEfGh",
            "xin chào motly".as_bytes(),
        ];
        for &raw in cases {
            let enc = encode_base64(raw);
            let dec = decode_base64(&enc).expect("valid base64 must decode");
            assert_eq!(dec, raw);
        }
    }

    #[test]
    fn decode_base64_rejects_malformed_inputs() {
        assert!(decode_base64("abc").is_err());
        assert!(decode_base64("ab=c").is_err());
        assert!(decode_base64("a=cd").is_err());
        assert!(decode_base64("ab!d").is_err());
    }

    #[test]
    fn detects_dpapi_prefix_and_handles_legacy_plaintext() {
        assert!(is_protected_secret("dpapi:v1:AAAA"));
        assert!(is_protected_secret("dpapi:v2:AAAA"));
        assert!(is_legacy_v1_secret("dpapi:v1:AAAA"));
        assert!(!is_legacy_v1_secret("dpapi:v2:AAAA"));
        assert!(!is_protected_secret("2-raw-token"));
        assert_eq!(unprotect_secret("2-legacy-token").as_deref(), Ok("2-legacy-token"));
        assert!(unprotect_secret("dpapi:v1:not-valid-cipher!!!").is_err());
        assert!(unprotect_secret("dpapi:v2:not-valid-cipher!!!").is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn dpapi_v2_entropy_roundtrip_and_v1_legacy_upgrade() {
        use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
        use windows_sys::Win32::Security::Cryptography::{
            CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };

        let secret = "2-298612-123456-MotlyDpapiV2Roundtrip";
        let protected = protect_secret(secret).expect("protect_secret v2");
        assert!(protected.starts_with(DPAPI_PREFIX));
        assert_eq!(unprotect_secret(&protected).as_deref(), Ok(secret));
        assert_eq!(protect_secret(&protected).as_deref(), Ok(protected.as_str()));

        // Build an authentic legacy v1 (null-entropy) ciphertext and verify transparent decrypt + v2 upgrade.
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: secret.len() as u32,
            pbData: secret.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        assert_ne!(ok, 0);
        let cipher =
            unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }
                .to_vec();
        unsafe {
            LocalFree(out_blob.pbData as HLOCAL);
        }
        let legacy_v1 = format!("{DPAPI_V1_PREFIX}{}", encode_base64(&cipher));
        assert_eq!(unprotect_secret(&legacy_v1).as_deref(), Ok(secret));
        let upgraded = protect_secret(&legacy_v1).expect("upgrade v1 -> v2");
        assert!(upgraded.starts_with(DPAPI_PREFIX));
        assert_eq!(unprotect_secret(&upgraded).as_deref(), Ok(secret));
    }
}
