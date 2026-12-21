//! Account-bound protection for persisted source URLs on Windows.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(windows)]
use windows::Win32::Foundation::LocalFree;
#[cfg(windows)]
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

const PREFIX: &str = "fetchlumo:dpapi:v1:";

fn needs_protection(value: &str) -> bool {
    value.contains(['?', '#'])
        || url::Url::parse(value)
            .is_ok_and(|url| !url.username().is_empty() || url.password().is_some())
}

/// Serialize only credential-bearing source URLs as DPAPI ciphertext. The
/// existing plain URL schema remains readable, and ordinary URLs stay portable.
pub fn serialize<S: Serializer>(urls: &[String], serializer: S) -> Result<S::Ok, S::Error> {
    let protected = urls
        .iter()
        .map(|url| {
            if needs_protection(url) {
                let cipher = dpapi_protect(url.as_bytes()).map_err(serde::ser::Error::custom)?;
                Ok(format!("{PREFIX}{}", hex::encode(cipher)))
            } else {
                Ok(url.clone())
            }
        })
        .collect::<Result<Vec<_>, S::Error>>()?;
    protected.serialize(serializer)
}

/// Decode protected URLs and legacy plain URLs. Missing or invalid account
/// credentials fail closed so an existing checkpoint or queue is preserved.
pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Vec::<String>::deserialize(deserializer)?
        .into_iter()
        .map(|url| {
            let Some(cipher) = url.strip_prefix(PREFIX) else {
                return Ok(url);
            };
            let bytes = hex::decode(cipher)
                .map_err(|_| serde::de::Error::custom("invalid protected source"))?;
            let plain = dpapi_unprotect(&bytes).map_err(|_| {
                serde::de::Error::custom("protected source is unavailable for this Windows account")
            })?;
            String::from_utf8(plain)
                .map_err(|_| serde::de::Error::custom("invalid protected source"))
        })
        .collect()
}

#[cfg(windows)]
pub(crate) fn dpapi_protect(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "protected data is too large",
            )
        })?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(std::io::Error::other)?;
        let out = if out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        let _ = LocalFree(windows::Win32::Foundation::HLOCAL(out_blob.pbData as _));
        Ok(out)
    }
}

#[cfg(windows)]
pub(crate) fn dpapi_unprotect(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "protected data is too large",
            )
        })?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(std::io::Error::other)?;
        let out = if out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        let _ = LocalFree(windows::Win32::Foundation::HLOCAL(out_blob.pbData as _));
        Ok(out)
    }
}
