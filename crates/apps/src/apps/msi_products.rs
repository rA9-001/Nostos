//! The icon Windows Installer holds for a product it installed, which is where Programs and
//! Features gets its pictures.
//!
//! An MSI carries its artwork as a property inside the package, so an MSI-installed program very
//! often has no `DisplayIcon`, no `InstallLocation` and nothing else to point an icon search at.
//! What it does have is an entry in the installer's product database, filed under a *packed*
//! product code: `{D5B1B157-0F47-4E06-9C9A-97BD8A3E6039}` is stored as
//! `751B1B5D74F060E4C9A979DBA8E30693`.

use nostos_sys::registry::{HKCU, HKLM, Hive, Key};

use super::installed_apps::icon_from;
use crate::files;

/// Machine-wide installs. Readable without elevation.
const MACHINE_PRODUCTS: &str = r"SOFTWARE\Classes\Installer\Products";
const USER_PRODUCTS: &str = r"SOFTWARE\Microsoft\Installer\Products";

/// The cached icon for an MSI product code, or `None` when it has none or the file has gone.
pub fn find_icon(product_code: Option<&str>) -> Option<String> {
    let packed = pack(product_code)?;
    icon_in(HKLM, MACHINE_PRODUCTS, &packed).or_else(|| icon_in(HKCU, USER_PRODUCTS, &packed))
}

/// A stale path has to read as "no icon", so that the search moves on to the next source.
fn icon_in(hive: Hive, products: &str, packed: &str) -> Option<String> {
    let value = Key::open(hive, &format!("{products}\\{packed}"))?.string_expanded("ProductIcon")?;
    icon_from(Some(&value)).filter(|icon| files::file_exists(icon))
}

/// A product code in the form the installer's registry files it under, or `None` if it is not a
/// GUID.
///
/// The first three fields of a GUID are stored little-endian, so each of them reverses whole; the
/// last two are stored as they are, so those swap a byte at a time. Getting this wrong produces a
/// key that does not exist, which looks exactly like a product with no icon.
pub fn pack(product_code: Option<&str>) -> Option<String> {
    let digits = guid_digits(product_code?)?;
    let reversed = [0..8, 8..12, 12..16].into_iter().flat_map(|field| digits[field].iter().rev());
    let swapped = digits[16..].as_chunks().0.iter().flat_map(|[first, second]| [second, first]);
    Some(reversed.chain(swapped).map(|&b| char::from(b)).collect())
}

/// The 32 upper-case digits of a GUID, with or without its braces.
pub(super) fn guid_digits(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    let text = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')).unwrap_or(text);
    let fields = [8, 4, 4, 4, 12];
    let mut digits = [0; 32];
    let (mut parts, mut at) = (text.split('-'), 0);
    for length in fields {
        let part = parts.next().filter(|p| p.len() == length && p.bytes().all(|b| b.is_ascii_hexdigit()))?;
        digits[at..at + length].copy_from_slice(part.to_ascii_uppercase().as_bytes());
        at += length;
    }
    parts.next().is_none().then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pairs are real, read off a machine's registry rather than worked out from the layout.
    #[test]
    fn a_product_code_packs_to_the_key_the_installer_files_it_under() {
        for (code, packed) in [
            ("{D5B1B157-0F47-4E06-9C9A-97BD8A3E6039}", "751B1B5D74F060E4C9A979DBA8E30693"),
            ("{ad8a2fa1-06e7-4b0d-927d-6e54b3d31028}", "1AF2A8DA7E60D0B429D7E6453B3D0182"),
            ("{0788B172-EA4C-4BB2-B6DE-CF425BDFA8A7}", "271B8870C4AE2BB46BEDFC24B5FD8A7A"),
        ] {
            assert_eq!(pack(Some(code)).as_deref(), Some(packed));
        }
        for other in [None, Some(""), Some("not a guid"), Some("InstallShield_{ad8a2fa1-06e7-4b0d-927d-6e54b3d31028}")]
        {
            assert_eq!(pack(other), None);
        }
    }

    #[test]
    fn a_product_windows_does_not_know_has_no_icon() {
        assert_eq!(find_icon(Some("{00000000-0000-0000-0000-000000000000}")), None);
    }
}
