//! The P-256 signing key, in Windows' own implementation. This holds only its two file formats:
//! the key as PKCS#8, the signature as DER.

use nostos_core::{Error, Result, base64};
use nostos_sys::WinResult;
use nostos_sys::crypto::sha256;
use windows::Win32::Security::Cryptography::*;

/// PrivateKeyInfo for P-256 up to the private number, then up to the public point.
const PKCS8_HEAD: [u8; 36] = [
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08,
    0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07, 0x04, 0x6D, 0x30, 0x6B, 0x02, 0x01, 0x01, 0x04, 0x20,
];
const PKCS8_POINT: [u8; 6] = [0xA1, 0x44, 0x03, 0x42, 0x00, 0x04];

/// AlgorithmIdentifier: an EC key, on P-256.
const P256: &[u8] = &[
    0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03,
    0x01, 0x07,
];

const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
const END: &str = "-----END PRIVATE KEY-----";

pub struct SigningKey {
    handle: BCRYPT_KEY_HANDLE,
    /// The two coordinates.
    point: [u8; 64],
    number: [u8; 32],
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        let _ = unsafe { BCryptDestroyKey(self.handle) };
    }
}

impl SigningKey {
    pub fn generate() -> Result<Self> {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        unsafe {
            BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut handle, 256, 0).ok().win()?;
            let finished = BCryptFinalizeKeyPair(handle, 0).ok().win();
            finished.and_then(|()| Self::read(handle)).inspect_err(|_| {
                let _ = BCryptDestroyKey(handle);
            })
        }
    }

    /// Reads a PKCS#8 key as .NET and OpenSSL write it.
    pub fn from_pem(pem: &str) -> Result<Self> {
        let der = pem
            .split_once(BEGIN)
            .and_then(|(_, rest)| rest.split_once(END))
            .and_then(|(body, _)| base64::decode(body))
            .ok_or_else(|| Error::invalid("the key is not a PKCS#8 'PRIVATE KEY' in PEM form"))?;
        let (number, point) = parse_pkcs8(&der).ok_or_else(|| Error::invalid("the key is not an ECDSA P-256 key"))?;

        // Without the public half, zeros: Windows then works it out.
        let mut blob = Vec::with_capacity(104);
        blob.extend_from_slice(&BCRYPT_ECDSA_PRIVATE_P256_MAGIC.to_le_bytes());
        blob.extend_from_slice(&32u32.to_le_bytes());
        blob.extend_from_slice(&point.unwrap_or([0; 64]));
        blob.extend_from_slice(&number);
        let mut handle = BCRYPT_KEY_HANDLE::default();
        unsafe {
            BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPRIVATE_BLOB, &mut handle, &blob, 0)
                .ok()
                .win()?;
            Self::read(handle).inspect_err(|_| {
                let _ = BCryptDestroyKey(handle);
            })
        }
    }

    unsafe fn read(handle: BCRYPT_KEY_HANDLE) -> Result<Self> {
        let mut blob = [0u8; 104];
        let mut size = 0;
        unsafe { BCryptExportKey(handle, None, BCRYPT_ECCPRIVATE_BLOB, Some(&mut blob), &mut size, 0) }.ok().win()?;
        let (mut point, mut number) = ([0; 64], [0; 32]);
        point.copy_from_slice(&blob[8..72]);
        number.copy_from_slice(&blob[72..]);
        Ok(Self { handle, point, number })
    }

    pub fn to_pem(&self) -> String {
        let der = [&PKCS8_HEAD[..], &self.number, &PKCS8_POINT, &self.point].concat();
        let text = encode_base64(&der);
        let mut pem = String::from(BEGIN);
        for line in text.as_bytes().chunks(64) {
            pem.push('\n');
            pem.extend(line.iter().map(|&b| char::from(b)));
        }
        pem + "\n" + END
    }

    /// The public half as SubjectPublicKeyInfo, which is what the app has built in.
    pub fn public_key_info(&self) -> Vec<u8> {
        [&[0x30, 0x59], P256, &[0x03, 0x42, 0x00, 0x04], &self.point].concat()
    }

    /// A DER signature over the SHA-256 of `content`.
    pub fn sign(&self, content: &[u8]) -> Result<Vec<u8>> {
        let mut raw = [0u8; 64];
        let mut size = 0;
        unsafe { BCryptSignHash(self.handle, None, &sha256(content), Some(&mut raw), &mut size, BCRYPT_FLAGS(0)) }
            .ok()
            .win()?;
        Ok(der_signature(&raw))
    }
}

/// SEQUENCE { INTEGER r, INTEGER s }, each as short as it can be and never negative.
fn der_signature(raw: &[u8; 64]) -> Vec<u8> {
    let mut body = Vec::with_capacity(72);
    for half in raw.as_chunks::<32>().0 {
        let number = &half[half.iter().take_while(|&&b| b == 0).count().min(31)..];
        let sign = usize::from(number[0] >= 0x80);
        body.extend_from_slice(&[0x02, (number.len() + sign) as u8]);
        body.extend_from_slice(&[0][..sign]);
        body.extend_from_slice(number);
    }
    let mut der = vec![0x30, body.len() as u8];
    der.append(&mut body);
    der
}

/// The private number and, when the key carries it, the public point.
fn parse_pkcs8(der: &[u8]) -> Option<([u8; 32], Option<[u8; 64]>)> {
    let (info, _) = element(der, 0x30)?;
    let (_version, rest) = element(info, 0x02)?;
    let rest = rest.strip_prefix(P256)?;
    let (key, _attributes) = element(rest, 0x04)?;

    let (key, _) = element(key, 0x30)?;
    let (_version, rest) = element(key, 0x02)?;
    let (number, mut rest) = element(rest, 0x04)?;
    // The curve again, which some programs repeat here.
    if let Some((_, after)) = element(rest, 0xA0) {
        rest = after;
    }
    let point = element(rest, 0xA1)
        .and_then(|(bits, _)| element(bits, 0x03))
        .and_then(|(bits, _)| bits.strip_prefix(&[0x00, 0x04])?.try_into().ok());
    Some((number.try_into().ok()?, point))
}

/// The content of the DER element at the start of `der`, if it has this tag, and what follows it.
fn element(der: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&length, rest) = der.strip_prefix(&[tag])?.split_first()?;
    let (length, rest) = match length {
        0..=0x7F => (usize::from(length), rest),
        0x81 => rest.split_first().map(|(&n, rest)| (usize::from(n), rest))?,
        _ => return None,
    };
    rest.split_at_checked(length)
}

pub fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = group.iter().fold(0u32, |bits, &b| bits << 8 | u32::from(b)) << (8 * (3 - group.len()));
        for i in 0..4 {
            let digit = ALPHABET[(bits >> (18 - 6 * i)) as usize & 63];
            text.push(if i <= group.len() { char::from(digit) } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostos_core::updates::release_integrity::{decode_signature, verify_checksums};
    use nostos_sys::crypto::verify_p256;

    #[test]
    fn a_key_survives_its_file_and_its_signatures_pass_the_updaters_check() {
        let key = SigningKey::generate().unwrap();
        let pem = key.to_pem();
        assert!(pem.starts_with(BEGIN) && pem.ends_with(END) && pem.lines().all(|l| l.len() <= 64));

        // As a GitHub secret may come back.
        let copy = SigningKey::from_pem(&format!("\r\n{}\r\n", pem.replace('\n', "\r\n"))).unwrap();
        let public = encode_base64(&key.public_key_info());
        assert_eq!(encode_base64(&copy.public_key_info()), public);
        for i in 0..50 {
            let content = format!("hash  file{i}");
            let file = encode_base64(&copy.sign(content.as_bytes()).unwrap());
            let signature = decode_signature(file.as_bytes());
            assert!(verify_checksums(content.as_bytes(), &signature, &public, verify_p256));
            assert!(!verify_checksums(b"another file", &signature, &public, verify_p256));
        }
    }

    #[test]
    fn a_key_without_its_public_half_gets_it_worked_out() {
        let key = SigningKey::generate().unwrap();
        let mut der = [&PKCS8_HEAD[..], &key.number].concat();
        // Shorter by the missing part, at each of the three levels.
        for (at, length) in [(2, 0x41), (28, 0x27), (30, 0x25)] {
            der[at] = length;
        }
        let pem = format!("{BEGIN}\n{}\n{END}", encode_base64(&der));
        assert_eq!(SigningKey::from_pem(&pem).unwrap().point, key.point);
    }

    #[test]
    fn anything_else_is_refused() {
        let good = SigningKey::generate().unwrap().to_pem();
        let secp256k1 = {
            let mut der = base64::decode(good[BEGIN.len()..good.len() - END.len()].trim()).unwrap();
            der[22] = 0x81;
            format!("{BEGIN}{}{END}", encode_base64(&der))
        };
        let public_only = good.replace("PRIVATE", "PUBLIC");
        for bad in ["", "key", &good[..100], &public_only, &secp256k1, &format!("{BEGIN}{END}")] {
            assert!(SigningKey::from_pem(bad).is_err());
        }
    }

    #[test]
    fn der_numbers_are_minimal_and_never_negative() {
        let mut raw = [0u8; 64];
        raw[31] = 0x7F;
        raw[32] = 0x80;
        let der = der_signature(&raw);
        assert_eq!(der[..7], [0x30, 0x26, 0x02, 0x01, 0x7F, 0x02, 0x21]);
        assert_eq!(der[7..9], [0x00, 0x80]);
        assert_eq!(der.len(), 40);
    }

    #[test]
    fn base64_is_padded() {
        for (bytes, text) in
            [(&b""[..], ""), (b"h", "aA=="), (b"hi", "aGk="), (b"hi!", "aGkh"), (&[0xFB, 0xFF], "+/8=")]
        {
            assert_eq!(encode_base64(bytes), text);
        }
    }
}
