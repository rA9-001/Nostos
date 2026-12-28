use std::path::{Path, PathBuf};

use super::{ReleaseAsset, ReleaseInfo, Version, release_version, update_source};
use crate::{Cancel, Error, Result, Timestamp};

/// Refuses to fetch an asset larger than this. The size GitHub states is just text, so the read
/// itself is capped.
pub const MAX_ASSET_BYTES: u64 = 300 * 1024 * 1024;

/// Refuses an answer, a checksum file or a signature larger than this.
const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// The headers of an answer the update check reads. A [`Transport`] need not pass on others.
pub const ANSWER_HEADERS: [&str; 2] = ["X-RateLimit-Remaining", "X-RateLimit-Reset"];

pub struct HttpAnswer {
    pub status: u32,
    /// At least those in [`ANSWER_HEADERS`] that the server sent.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpAnswer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// HTTPS, which this crate leaves to the program.
pub trait Transport: Send + Sync {
    /// Any status is an answer; an error means there was none. Refuses a body over `limit`.
    fn get(&self, url: &str, headers: &[(&str, &str)], limit: usize) -> Result<HttpAnswer>;

    /// Saves a file, telling `progress` the share done (0 to 1) when the size is known. A status
    /// other than success and a file over `limit` are errors, and leave nothing behind.
    fn download(&self, url: &str, to: &Path, limit: u64, progress: &dyn Fn(f64), cancel: &Cancel) -> Result<()>;
}

/// What an update check concluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current: Version,
    pub latest: Option<ReleaseInfo>,
    /// Set when the check could not be completed.
    pub problem: Option<String>,
}

impl UpdateStatus {
    pub fn update_available(&self) -> bool {
        self.latest.as_ref().is_some_and(|l| release_version::is_newer(self.current, l.version))
    }

    pub fn failed(current: Version, problem: impl Into<String>) -> Self {
        Self { current, latest: None, problem: Some(problem.into()) }
    }
}

/// The version of the running build. 0.0.0 for one built locally.
pub fn current_version() -> Version {
    option_env!("NOSTOS_VERSION").and_then(release_version::parse).unwrap_or_default()
}

/// Asks GitHub whether there is a newer release, and downloads one when asked. Writes nothing
/// outside the folder it is given.
pub struct UpdateClient {
    transport: Box<dyn Transport>,
}

impl UpdateClient {
    pub fn new(transport: impl Transport + 'static) -> Self {
        Self { transport: Box::new(transport) }
    }

    /// Never fails: being offline is not a problem the user has to act on, so it is reported.
    pub fn check(&self) -> UpdateStatus {
        let current = current_version();
        // GitHub refuses requests that do not say who they are.
        let agent = format!("Nostos/{current}");
        let headers = [("User-Agent", agent.as_str()), ("Accept", "application/vnd.github+json")];
        let Ok(answer) = self.transport.get(update_source::LATEST_RELEASE_API, &headers, MAX_TEXT_BYTES) else {
            return UpdateStatus::failed(current, "could not reach GitHub.");
        };
        match answer.status {
            200..300 => {
                let latest = std::str::from_utf8(&answer.body).ok().and_then(|json| ReleaseInfo::parse(json).ok()?);
                match latest {
                    Some(latest) => UpdateStatus { current, latest: Some(latest), problem: None },
                    None => UpdateStatus::failed(current, "the latest release could not be read."),
                }
            }
            // The normal answer for a repository without a release.
            404 => UpdateStatus { current, latest: None, problem: None },
            status => UpdateStatus::failed(
                current,
                rate_limit_problem(&answer, Timestamp::now()).unwrap_or_else(|| format!("GitHub answered {status}.")),
            ),
        }
    }

    /// Downloads one asset into `directory` and returns its path. The name comes from the release
    /// and must be a plain file name: a download that chooses its own path can write to Startup.
    pub fn download(
        &self,
        asset: &ReleaseAsset,
        directory: &Path,
        progress: &dyn Fn(f64),
        cancel: &Cancel,
    ) -> Result<PathBuf> {
        let name = asset.name.as_str();
        if name.is_empty() || name.contains(['/', '\\', ':']) || name.chars().all(|c| c == '.') {
            return Err(Error::invalid(format!("Refusing to download an asset named '{name}'.")));
        }
        std::fs::create_dir_all(directory)?;
        let destination = directory.join(name);
        self.transport.download(&asset.download_url, &destination, MAX_ASSET_BYTES, progress, cancel)?;
        Ok(destination)
    }

    /// Fetches a small text asset, for the checksum file and its signature.
    pub fn download_bytes(&self, asset: &ReleaseAsset) -> Result<Vec<u8>> {
        if asset.size_bytes > MAX_TEXT_BYTES as u64 {
            return Err(Error::invalid(format!("'{}' is far too large to be a checksum file.", asset.name)));
        }
        let answer = self.transport.get(&asset.download_url, &[], MAX_TEXT_BYTES)?;
        match answer.status {
            200..300 => Ok(answer.body),
            status => {
                Err(Error::other(format!("'{}' could not be downloaded: the server answered {status}.", asset.name)))
            }
        }
    }
}

/// Says that the hourly limit is used up and when that ends, or `None` if that is not it.
///
/// GitHub allows 60 anonymous requests an hour per address, shared by everyone behind it, so
/// people reach this through no fault of their own, and "answered 403" would tell them nothing.
fn rate_limit_problem(answer: &HttpAnswer, now: Timestamp) -> Option<String> {
    let number = |name| answer.header(name).and_then(|v| v.trim().parse::<i64>().ok());
    let [remaining, reset] = ANSWER_HEADERS;
    if number(remaining)? > 0 {
        return None;
    }
    let wait = match number(reset) {
        // Rounded up: a minute early only means being refused again.
        Some(reset) => {
            let seconds = reset.saturating_sub(now.unix_seconds()).max(0) as u64;
            format!("It resets in about {} minutes.", seconds.div_ceil(60).max(1))
        }
        None => "Try again later.".into(),
    };
    Some(format!(
        "GitHub's hourly limit for this network is used up. {wait} This is shared by everyone on your connection \
         and has nothing to do with your PC."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::TempDir;

    fn answer(status: u32, headers: &[(&str, String)], body: &str) -> HttpAnswer {
        let headers = headers.iter().map(|(n, v)| (n.to_string(), v.clone())).collect();
        HttpAnswer { status, headers, body: body.into() }
    }

    /// Answers every request the same way.
    struct Canned(Option<(u32, &'static str)>);

    impl Transport for Canned {
        fn get(&self, _: &str, _: &[(&str, &str)], _: usize) -> Result<HttpAnswer> {
            let (status, body) = self.0.ok_or_else(|| Error::other("offline"))?;
            Ok(answer(status, &[], body))
        }

        fn download(&self, _: &str, to: &Path, _: u64, progress: &dyn Fn(f64), _: &Cancel) -> Result<()> {
            progress(1.0);
            Ok(std::fs::write(to, "x")?)
        }
    }

    #[test]
    fn a_check_reports_what_it_found_and_never_fails() {
        let check = |canned| UpdateClient::new(Canned(canned)).check();

        let found = check(Some((200, r#"{ "tag_name": "v99.0.0" }"#)));
        assert!(found.update_available());
        assert_eq!(found.problem, None);

        let none = check(Some((404, "")));
        assert_eq!((none.latest, none.problem), (None, None));

        for (canned, problem) in [
            (None, "could not reach GitHub."),
            (Some((200, "<html>")), "the latest release could not be read."),
            (Some((200, r#"{ "tag_name": "nightly" }"#)), "the latest release could not be read."),
            (Some((500, "")), "GitHub answered 500."),
        ] {
            let status = check(canned);
            assert_eq!(status.problem.as_deref(), Some(problem));
            assert!(!status.update_available());
        }
    }

    #[test]
    fn a_download_cannot_choose_its_own_path() {
        let dir = TempDir::new();
        let client = UpdateClient::new(Canned(Some((200, "sums"))));
        let asset = |name: &str| ReleaseAsset { name: name.into(), download_url: String::new(), size_bytes: 1 };
        let download = |name| client.download(&asset(name), dir.path(), &|_| {}, &Cancel::new());

        assert_eq!(download("Nostos.exe").unwrap(), dir.path().join("Nostos.exe"));
        for name in ["", "..", "../x.exe", "..\\x.exe", "C:\\x.exe", "x.exe:stream", "a/b"] {
            assert!(download(name).is_err(), "{name}");
        }

        assert_eq!(client.download_bytes(&asset("SHA256SUMS.txt")).unwrap(), b"sums");
        let huge = ReleaseAsset { size_bytes: 2 * 1024 * 1024, ..asset("SHA256SUMS.txt") };
        assert!(client.download_bytes(&huge).is_err());
    }

    #[test]
    fn a_used_up_quota_is_named_and_dated() {
        let now = Timestamp::from_unix_seconds(1_800_000_000);
        let problem = |remaining: Option<&str>, reset_in: Option<i64>| {
            let mut headers = Vec::new();
            headers.extend(remaining.map(|v| ("x-ratelimit-remaining", v.to_string())));
            headers.extend(reset_in.map(|s| ("x-ratelimit-reset", (now.unix_seconds() + s).to_string())));
            rate_limit_problem(&answer(403, &headers, ""), now)
        };

        let message = problem(Some("0"), Some(20 * 60 + 1)).unwrap();
        assert!(message.contains("21 minutes") && message.contains("shared by everyone on your connection"));
        assert!(problem(Some("0"), None).unwrap().contains("Try again later"));
        // Never "in about -3 minutes".
        assert!(problem(Some("0"), Some(-180)).unwrap().contains("about 1 minutes"));

        // Anything else falls back to the status code.
        assert_eq!(problem(None, None), None);
        assert_eq!(problem(Some("42"), Some(60)), None);
    }
}
