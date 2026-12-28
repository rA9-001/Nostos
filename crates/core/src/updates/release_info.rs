use serde::Deserialize;

use super::release_version::{self, Version};
use crate::json::null_default;
use crate::{Result, Timestamp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    /// File name as published, e.g. "Nostos.exe".
    pub name: String,
    /// Always https and always on a GitHub host.
    pub download_url: String,
    pub size_bytes: u64,
}

/// One published release, as the update check understands it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: Version,
    pub html_url: String,
    pub published_utc: Timestamp,
    /// Release notes, as markdown.
    pub notes: String,
    pub assets: Vec<ReleaseAsset>,
}

/// The part of GitHub's answer this program reads.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct GithubRelease {
    tag_name: Option<String>,
    #[serde(deserialize_with = "null_default")]
    html_url: String,
    #[serde(deserialize_with = "null_default")]
    body: String,
    draft: bool,
    prerelease: bool,
    #[serde(deserialize_with = "null_default")]
    published_at: Timestamp,
    #[serde(deserialize_with = "null_default")]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    browser_download_url: Option<String>,
    #[serde(default)]
    size: u64,
}

impl ReleaseInfo {
    pub fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|a| a.name.eq_ignore_ascii_case(name))
    }

    /// Reads GitHub's answer. `None` when it is not a finished release: `/releases/latest`
    /// excludes drafts and pre-releases, so one here means the answer is not what it claims.
    pub fn parse(json: &str) -> Result<Option<Self>> {
        let release: GithubRelease = serde_json::from_str(json)?;
        if release.draft || release.prerelease {
            return Ok(None);
        }
        let Some((tag, version)) = release.tag_name.and_then(|t| release_version::parse(&t).map(|v| (t, v))) else {
            return Ok(None);
        };
        let assets = release.assets.into_iter().filter_map(|a| {
            let download_url = a.browser_download_url.filter(|url| is_acceptable_download(url))?;
            Some(ReleaseAsset { name: a.name?, download_url, size_bytes: a.size })
        });
        Ok(Some(Self {
            assets: assets.collect(),
            tag,
            version,
            html_url: release.html_url,
            published_utc: release.published_at,
            notes: release.body,
        }))
    }
}

/// Whether a download address is one to fetch from. It is just a string in JSON from the
/// internet, and following it anywhere would let a spoofed answer aim the downloader at any
/// host. The signature is the real defence; this closes the door before it is needed.
fn is_acceptable_download(url: &str) -> bool {
    let Some(rest) = crate::text::strip_prefix_ignore_case(url, "https://") else { return false };
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    // No user name and no port: a real one has neither, and both are ways to disguise a host.
    if !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
        return false;
    }
    let host = host.to_ascii_lowercase();
    host == "github.com" || host.ends_with(".github.com") || host.ends_with(".githubusercontent.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &str = r#"{
      "tag_name": "v0.3.0",
      "html_url": "https://github.com/rA9-001/Nostos/releases/tag/v0.3.0",
      "body": "Four new ping tweaks.",
      "draft": false,
      "prerelease": false,
      "published_at": "2026-08-26T10:00:00Z",
      "author": { "login": "somebody" },
      "assets": [
        { "name": "Nostos.exe", "browser_download_url": "https://github.com/rA9-001/Nostos/releases/download/v0.3.0/Nostos.exe", "size": 29000000 },
        { "name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/rA9-001/Nostos/releases/download/v0.3.0/SHA256SUMS.txt", "size": 200 }
      ]
    }"#;

    fn parse(json: &str) -> Option<ReleaseInfo> {
        ReleaseInfo::parse(json).unwrap()
    }

    #[test]
    fn a_normal_release_is_read() {
        let release = parse(RELEASE).unwrap();
        assert_eq!((release.tag.as_str(), release.version), ("v0.3.0", Version(0, 3, 0, 0)));
        assert_eq!(release.published_utc.to_string(), "2026-08-26T10:00:00+00:00");
        assert_eq!(release.assets.len(), 2);
        assert_eq!(release.asset("nostos.exe").unwrap().size_bytes, 29_000_000);
    }

    #[test]
    fn anything_but_a_finished_release_is_refused() {
        assert_eq!(parse(&RELEASE.replace("\"draft\": false", "\"draft\": true")), None);
        assert_eq!(parse(&RELEASE.replace("\"prerelease\": false", "\"prerelease\": true")), None);
        assert_eq!(parse(&RELEASE.replace("v0.3.0\",", "v0.3.0-beta\",")), None);
        assert_eq!(parse(r#"{ "message": "Not Found" }"#), None);
        assert!(ReleaseInfo::parse("<html>").is_err());
    }

    #[test]
    fn an_asset_hosted_anywhere_but_github_is_dropped() {
        const REAL: &str = "https://github.com/rA9-001/Nostos/releases/download/v0.3.0/Nostos.exe";
        for url in [
            "https://example.invalid/Nostos.exe",
            "http://github.com/rA9-001/Nostos/releases/download/v0.3.0/Nostos.exe",
            "https://github.com@example.invalid/Nostos.exe",
            "https://github.com.example.invalid/Nostos.exe",
            "https://example.invalid\\\\.github.com/Nostos.exe",
            "https://notgithub.com/Nostos.exe",
        ] {
            let release = parse(&RELEASE.replace(REAL, url)).unwrap();
            assert_eq!(release.assets.len(), 1, "{url}");
            assert!(release.asset("Nostos.exe").is_none(), "{url}");
        }
        assert!(is_acceptable_download("https://objects.githubusercontent.com/x"));
    }
}
