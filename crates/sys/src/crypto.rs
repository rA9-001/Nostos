//! SHA-256 and ECDSA P-256, from Windows' own implementation.

use std::io::Read;

use nostos_core::Result;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCKEY_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
    BCRYPT_FLAGS, BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptDestroyKey, BCryptFinishHash, BCryptHashData, BCryptImportKeyPair, BCryptVerifySignature,
};

pub struct Sha256(BCRYPT_HASH_HANDLE);

impl Default for Sha256 {
    fn default() -> Self {
        let mut handle = BCRYPT_HASH_HANDLE::default();
        let status = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut handle, None, None, 0) };
        assert!(status.is_ok(), "Windows has no SHA-256");
        Self(handle)
    }
}

impl Sha256 {
    pub fn update(&mut self, bytes: &[u8]) {
        let _ = unsafe { BCryptHashData(self.0, bytes, 0) };
    }

    pub fn finish(self) -> [u8; 32] {
        let mut digest = [0u8; 32];
        let _ = unsafe { BCryptFinishHash(self.0, &mut digest, 0) };
        digest
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        let _ = unsafe { BCryptDestroyHash(self.0) };
    }
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::default();
    hash.update(bytes);
    hash.finish()
}

pub fn sha256_reader(mut reader: impl Read) -> Result<[u8; 32]> {
    let mut hash = Sha256::default();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        match reader.read(&mut buffer)? {
            0 => return Ok(hash.finish()),
            n => hash.update(&buffer[..n]),
        }
    }
}

/// Lower-case hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Checks a DER signature over `message` against a P-256 key in SubjectPublicKeyInfo form.
/// Anything malformed is a failed check, never an error: it all arrives over the network.
pub fn verify_p256(public_key_info: &[u8], message: &[u8], der_signature: &[u8]) -> bool {
    // The fixed prefix of a P-256 SubjectPublicKeyInfo, then 0x04 and the two coordinates.
    const PREFIX: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48,
        0xCE, 0x3D, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let Some(point) = public_key_info.strip_prefix(&PREFIX).and_then(|p| p.strip_prefix(&[4])) else {
        return false;
    };
    let Some(signature) = (point.len() == 64).then(|| raw_signature(der_signature)).flatten() else {
        return false;
    };

    let header = BCRYPT_ECCKEY_BLOB { dwMagic: BCRYPT_ECDSA_PUBLIC_P256_MAGIC, cbKey: 32 };
    let mut blob = Vec::with_capacity(72);
    blob.extend_from_slice(&header.dwMagic.to_le_bytes());
    blob.extend_from_slice(&header.cbKey.to_le_bytes());
    blob.extend_from_slice(point);

    let mut key = BCRYPT_KEY_HANDLE::default();
    unsafe {
        let imported =
            BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPUBLIC_BLOB, &mut key, &blob, 0);
        if imported.is_err() {
            return false;
        }
        let good = BCryptVerifySignature(key, None, &sha256(message), &signature, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(key);
        good
    }
}

/// SEQUENCE { INTEGER r, INTEGER s } to the 64 bytes Windows wants.
fn raw_signature(der: &[u8]) -> Option<[u8; 64]> {
    let body = der.strip_prefix(&[0x30])?;
    let (&length, body) = body.split_first()?;
    if usize::from(length) != body.len() {
        return None;
    }
    let mut out = [0u8; 64];
    let mut rest = body;
    for half in out.as_chunks_mut::<32>().0 {
        let (&length, tail) = rest.strip_prefix(&[0x02])?.split_first()?;
        let (number, tail) = tail.split_at_checked(usize::from(length))?;
        let number = &number[number.iter().take_while(|&&b| b == 0).count()..];
        if number.len() > 32 {
            return None;
        }
        half[32 - number.len()..].copy_from_slice(number);
        rest = tail;
    }
    rest.is_empty().then_some(out)
}

pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have, mut padding) = (0u32, 0, 0);
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            _ => return None,
        };
        if padding > 0 {
            return None;
        }
        bits = (bits << 6) | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    (padding <= 2 && bits == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_published_vector() {
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn base64_is_strict() {
        assert_eq!(base64_decode("aGk=").as_deref(), Some(&b"hi"[..]));
        assert_eq!(base64_decode("a=Gk"), None);
        assert_eq!(base64_decode("a*"), None);
    }

    #[test]
    fn nonsense_never_verifies() {
        assert!(!verify_p256(&[], b"x", &[]));
        assert!(!verify_p256(&[0x30; 91], b"x", &[0x30, 0x06, 2, 1, 1, 2, 1, 1]));
    }
}
