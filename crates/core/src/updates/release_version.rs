//! Parsing and comparing the versions in release tags.

use std::fmt;

use super::ReleaseInfo;

/// Major, minor, build, revision. Shown as the first three: "0.5.0".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub u32, pub u32, pub u32, pub u32);

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// "v1.2.3" as a version, `None` if it is not one. Parts that are left out count as zero.
///
/// "v1.2.3-beta" is refused rather than cut short: taken for 1.2.3 it would be offered to people
/// as finished, and then keep them from the version that is.
pub fn parse(tag: &str) -> Option<Version> {
    let text = tag.trim();
    let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
    let mut parts = [0; 4];
    let mut count = 0;
    for part in text.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *parts.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    (count >= 2).then_some(Version(parts[0], parts[1], parts[2], parts[3]))
}

pub fn is_newer(current: Version, candidate: Version) -> bool {
    candidate > current
}

/// Why the service will not install `requested` over itself, or `None` when it will: only when
/// the latest release is exactly that version and newer than what is installed. The caller names
/// a version and nothing else, so a request can never be a downgrade.
pub fn refusal_for(installed: Version, latest: Option<&ReleaseInfo>, requested: Option<&str>) -> Option<String> {
    let Some(latest) = latest.map(|l| l.version) else {
        return Some("there is no release to install".into());
    };
    if !is_newer(installed, latest) {
        return Some(format!("the latest release, {latest}, is not newer than this installation ({installed})"));
    }
    if requested.and_then(parse) != Some(latest) {
        return Some(format!("the latest release is {latest}, not {}", requested.unwrap_or_default()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_versions_parse() {
        for (tag, version) in [
            ("v1.2.3", Version(1, 2, 3, 0)),
            ("1.2.3", Version(1, 2, 3, 0)),
            (" V0.1.0 ", Version(0, 1, 0, 0)),
            ("v1.2", Version(1, 2, 0, 0)),
            ("1.2.3.4", Version(1, 2, 3, 4)),
        ] {
            assert_eq!(parse(tag), Some(version), "{tag}");
        }
        for tag in ["v1.2.3-beta", "v1.2.3-rc1", "nightly", "", "v", "1", "1..2", "1.2.3.4.5", "1.99999999999"] {
            assert_eq!(parse(tag), None, "{tag}");
        }
    }

    #[test]
    fn only_a_higher_version_counts_as_an_update() {
        let current = Version(0, 2, 0, 0);
        assert!(is_newer(current, Version(0, 2, 1, 0)));
        assert!(is_newer(current, Version(1, 0, 0, 0)));
        assert!(!is_newer(current, current));
        assert!(!is_newer(current, Version(0, 1, 9, 0)));
    }

    #[test]
    fn the_service_installs_only_the_newest_release_and_only_when_it_is_newer() {
        let latest = |version: &str| ReleaseInfo { version: parse(version).unwrap(), ..Default::default() };
        let installed = Version(0, 4, 0, 0);
        let refusal = |installed, version, requested| refusal_for(installed, Some(&latest(version)), requested);

        assert_eq!(refusal(installed, "0.5.0", Some("0.5.0")), None);
        assert_eq!(refusal(installed, "0.5.0", Some("v0.5.0")), None);

        // No reinstall and no downgrade, whatever is asked for.
        assert!(refusal(installed, "0.4.0", Some("0.4.0")).is_some());
        assert!(refusal(Version(0, 6, 0, 0), "0.5.0", Some("0.5.0")).is_some());

        // Not the version offered.
        assert_eq!(refusal(installed, "0.6.0", Some("0.5.0")).unwrap(), "the latest release is 0.6.0, not 0.5.0");
        assert!(refusal(installed, "0.5.0", Some("0.5.0-beta")).is_some());
        assert!(refusal(installed, "0.5.0", None).is_some());
        assert!(refusal_for(installed, None, Some("0.5.0")).is_some());
    }
}
