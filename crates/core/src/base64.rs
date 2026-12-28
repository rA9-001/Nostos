//! Base64, strict: it reads keys and signatures.

/// The bytes, or `None` for anything that is not padded base64. White space is allowed.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut digits, mut padding) = (0u32, 0usize, 0usize);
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
        digits += 1;
        if digits % 4 != 1 {
            out.push((bits >> (6 - 2 * ((digits - 1) % 4))) as u8);
        }
    }
    (padding <= 2 && (digits + padding).is_multiple_of(4)).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn only_well_formed_text_decodes() {
        assert_eq!(decode("aGk=").as_deref(), Some(&b"hi"[..]));
        assert_eq!(decode("aGkh\r\n").as_deref(), Some(&b"hi!"[..]));
        assert_eq!(decode("aA==").as_deref(), Some(&b"h"[..]));
        assert_eq!(decode("+/+/").as_deref(), Some(&[0xFB, 0xFF, 0xBF][..]));
        assert_eq!(decode("").as_deref(), Some(&[][..]));
        for bad in ["aGk", "a=Gk", "a*==", "a===", "="] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }
}
