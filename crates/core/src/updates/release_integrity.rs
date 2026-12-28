//! Decides whether a downloaded file is the one the maintainer published.
//!
//! A release carries `SHA256SUMS.txt` with every asset's hash and `SHA256SUMS.txt.sig`, an ECDSA
//! P-256 signature over that file's exact bytes. To install, the signature must verify against
//! the key below and the asset's hash must match its line. Everything fails closed: no signature,
//! a bad one, or an asset missing from the list all refuse the update, because that is the state
//! an attacker arranges. See docs/releasing.md.

use crate::base64;

/// Public half of the release signing key, as base64 SubjectPublicKeyInfo. Permanent: every
/// older build refuses releases signed with another one.
pub const SIGNING_PUBLIC_KEY_BASE64: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEb8iT+A+DxH9B5Dr7mAQ0AeNAUAqZ/IN3KpXnnAYjSdOvQxWE8ku/BDferwiJXia2F4dX6B91FiMaXs3TJMZKIg==";

/// Checks a DER signature: key as SubjectPublicKeyInfo, message, signature. In the program this
/// is `nostos_sys::crypto::verify_p256`.
pub type VerifySignature = fn(&[u8], &[u8], &[u8]) -> bool;

/// Verifies the signature over the checksum file's raw bytes, against
/// [`SIGNING_PUBLIC_KEY_BASE64`] outside of tests. A malformed key is a failed check.
pub fn verify_checksums(
    checksum_file: &[u8],
    signature: &[u8],
    public_key_base64: &str,
    verify: VerifySignature,
) -> bool {
    match base64::decode(public_key_base64) {
        Some(key) if !key.is_empty() && !signature.is_empty() => verify(&key, checksum_file, signature),
        _ => false,
    }
}

/// One file's hash in a signed `SHA256SUMS.txt`, in lower case.
///
/// The format is `sha256sum`'s: a hex digest, white space, the name, perhaps with a `*` for
/// binary mode. Names compare without case, as Windows file names do.
pub fn expected_hash(checksum_file: &str, file_name: &str) -> Option<String> {
    checksum_file.lines().map(str::trim).filter(|line| !line.starts_with('#')).find_map(|line| {
        let (digest, name) = line.split_once(' ')?;
        let good = digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit());
        let name = name.trim_start_matches([' ', '*']);
        (good && name.eq_ignore_ascii_case(file_name)).then(|| digest.to_ascii_lowercase())
    })
}

/// The bytes in a `.sig` file, which holds base64 text. Empty when it does not, and an empty
/// signature never verifies.
pub fn decode_signature(signature_file: &[u8]) -> Vec<u8> {
    std::str::from_utf8(signature_file).ok().and_then(base64::decode).unwrap_or_default()
}

/// Whole and exact, never a prefix; the case of the digits does not matter.
pub fn hashes_match(expected: &str, actual: &str) -> bool {
    expected.eq_ignore_ascii_case(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const SUMS: &str = "# comment\n\
        e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  Nostos.exe\r\n\
        short  short.exe\n\
        5891B5B522D5DF086D0FF0B110FBD9D21BB4FC7163AF34D08286A2E846F6BE03 *Nostos-0.3.0-win-x64.zip\n";

    #[test]
    fn a_hash_is_found_by_name_and_an_unlisted_file_has_none() {
        assert_eq!(expected_hash(SUMS, "Nostos.exe").as_deref(), Some(DIGEST));
        assert_eq!(expected_hash(SUMS, "nostos.EXE").as_deref(), Some(DIGEST));
        let zip = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
        assert_eq!(expected_hash(SUMS, "Nostos-0.3.0-win-x64.zip").as_deref(), Some(zip));
        // What an added payload would look like: in the release, not in the signed list.
        for name in ["extra-tool.exe", "short.exe", ""] {
            assert_eq!(expected_hash(SUMS, name), None, "{name}");
        }
    }

    #[test]
    fn hashes_compare_without_case_but_never_by_prefix() {
        assert!(hashes_match(DIGEST, &DIGEST.to_uppercase()));
        assert!(!hashes_match(DIGEST, &DIGEST[..63]));
        assert!(!hashes_match(DIGEST, ""));
    }

    #[test]
    fn the_key_in_this_build_is_a_p256_public_key() {
        let key = base64::decode(SIGNING_PUBLIC_KEY_BASE64).unwrap();
        // SubjectPublicKeyInfo for prime256v1: a fixed header, then an uncompressed point.
        assert_eq!((key.len(), key[0], key[26]), (91, 0x30, 4));
    }

    #[test]
    fn nothing_verifies_without_a_key_and_a_signature() {
        let yes: VerifySignature = |_, _, _| true;
        let sums = SUMS.as_bytes();
        assert!(verify_checksums(sums, &[1], SIGNING_PUBLIC_KEY_BASE64, yes));
        assert!(!verify_checksums(sums, &[], SIGNING_PUBLIC_KEY_BASE64, yes));
        assert!(!verify_checksums(sums, &[1], "", yes));
        assert!(!verify_checksums(sums, &[1], "not base64 at all", yes));
        assert!(!verify_checksums(sums, &[1], SIGNING_PUBLIC_KEY_BASE64, |_, _, _| false));

        assert_eq!(decode_signature(b"AQID\r\n"), [1, 2, 3]);
        assert!(decode_signature(b"<html>404 Not Found</html>").is_empty());
    }
}
