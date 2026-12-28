//! Where releases come from.

use super::Version;

pub const LATEST_RELEASE_API: &str = "https://api.github.com/repos/rA9-001/Nostos/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/rA9-001/Nostos/releases";

/// The single-file portable build. What most people will be running.
pub const PORTABLE_ASSET: &str = "Nostos.exe";
pub const CHECKSUM_ASSET: &str = "SHA256SUMS.txt";
pub const SIGNATURE_ASSET: &str = "SHA256SUMS.txt.sig";

/// The full folder, including the service.
pub fn folder_asset(version: Version) -> String {
    format!("Nostos-{version}-win-x64.zip")
}
