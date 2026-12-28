//! Searches for, downloads and installs Windows updates through the Windows Update Agent, as
//! Windows' own Settings page does.
//!
//! Searching needs no rights. Installing does: the agent refuses an unelevated caller, which is
//! reported as that rather than as a failure of the update.

use nostos_core::ipc::WindowsUpdateInstallResult;
use nostos_core::journal::{Journal, windows_update_journal};
use nostos_core::{Error, Result};
use nostos_sys::com::{ComGuard, create};
use nostos_sys::win_error;
use windows::Win32::Foundation::DECIMAL;
use windows::Win32::System::UpdateAgent::*;
use windows::core::{BSTR, GUID, Interface};

/// One update Windows Update is offering this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsUpdateInfo {
    /// Windows Update's id for it, a GUID. What an install names.
    pub update_id: String,
    pub title: String,
    /// "KB5048685". Drivers and definition updates often have none.
    pub kb_article: Option<String>,
    /// "Security Updates", "Drivers", "Feature Packs" and so on.
    pub classification: Option<String>,
    /// "Critical", "Important", for a security update.
    pub severity: Option<String>,
    pub max_download_bytes: i64,
    pub is_downloaded: bool,
    pub is_mandatory: bool,
    pub is_driver: bool,
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsUpdateSearch {
    pub updates: Vec<WindowsUpdateInfo>,
    /// Windows is waiting for a restart to finish something already installed.
    pub reboot_pending: bool,
}

pub const ACCESS_DENIED: i32 = 0x8007_0005_u32 as i32;
pub const PER_MACHINE_ACCESS_DENIED: i32 = 0x8024_0044_u32 as i32;
const NO_UPDATE: i32 = 0x8024_0024_u32 as i32;
const NAME_NOT_RESOLVED: i32 = 0x8024_402C_u32 as i32;
const OPERATION_IN_PROGRESS: i32 = 0x8024_0009_u32 as i32;
const REBOOT_IN_PROGRESS: i32 = 0x8024_A007_u32 as i32;

/// Shows up in Windows Update's own logs.
pub const CLIENT_APPLICATION_ID: &str = "Nostos";

/// Software and drivers that are offered, not installed and not hidden.
pub const AVAILABLE_CRITERIA: &str = "IsInstalled=0 and IsHidden=0";

/// Asks Windows Update what is available. Contacts Microsoft; takes seconds to a minute. The code
/// of an error is Windows Update's.
pub fn search() -> Result<WindowsUpdateSearch> {
    on_mta_thread(|| {
        let found = search_for(&create_session()?, AVAILABLE_CRITERIA)?;
        let count = unsafe { found.Count() }.read()?;
        let updates = (0..count)
            .map(|i| unsafe { found.get_Item(i) }.and_then(|update| describe(&update)).read())
            .collect::<Result<_>>()?;
        Ok(WindowsUpdateSearch { updates, reboot_pending: reboot_pending_now()? })
    })
}

/// Downloads and installs one update, found by its id. Needs administrator rights.
///
/// The update is searched for again rather than taken from the caller: in the service that is an
/// unprivileged process, and all it gets to choose is which of the offered updates.
pub fn install(update_id: &str) -> WindowsUpdateInstallResult {
    let Some(id) = canonical_id(update_id) else {
        return WindowsUpdateInstallResult {
            update_id: update_id.into(),
            message: "that is not a Windows Update id".into(),
            ..Default::default()
        };
    };
    on_mta_thread(|| install_now(&id)).unwrap_or_else(|e| failure(&id, e.code.unwrap_or(0), e.message))
}

/// Writes an install attempt to the journal, for History. An attempt that never reached Windows
/// Update changed nothing and is not recorded.
pub fn record(journal: &dyn Journal, result: &WindowsUpdateInstallResult) -> Result<()> {
    let Some(title) = result.title.as_deref().filter(|_| !result.needs_administrator && !result.service_too_old) else {
        return Ok(());
    };
    windows_update_journal::record(
        journal,
        result.kb_article.as_deref().unwrap_or(&result.update_id),
        title,
        result.succeeded,
        (!result.succeeded).then_some(result.message.as_str()),
    )
}

/// The few codes worth a sentence. The others are shown as their number, which can be looked up.
pub fn explain(hresult: i32) -> Option<&'static str> {
    match hresult {
        ACCESS_DENIED | PER_MACHINE_ACCESS_DENIED => Some("installing updates needs administrator rights"),
        NAME_NOT_RESOLVED => Some("Windows Update could not be reached"),
        OPERATION_IN_PROGRESS => Some("Windows Update is already busy with something else"),
        REBOOT_IN_PROGRESS => Some("Windows is waiting for a restart before it installs anything else"),
        NO_UPDATE => Some("Windows Update is no longer offering it"),
        _ => None,
    }
}

/// `what: the reason (0x80240044)`, or without the reason when there is no sentence for it.
fn explained(what: &str, hresult: i32) -> String {
    match explain(hresult) {
        Some(reason) => format!("{what}: {reason} (0x{hresult:08X})"),
        None => format!("{what} (0x{hresult:08X})"),
    }
}

fn install_now(id: &str) -> Result<WindowsUpdateInstallResult> {
    unsafe {
        let session = create_session()?;
        // The id is a canonical GUID, so it cannot break out of the quotes.
        let found = search_for(&session, &format!("UpdateID='{id}' and IsInstalled=0"))?;
        if found.Count().read()? == 0 {
            return Ok(WindowsUpdateInstallResult {
                update_id: id.into(),
                message: "Windows Update is no longer offering it; it may already be installed".into(),
                ..Default::default()
            });
        }
        let update = found.get_Item(0).read()?;
        let info = describe(&update).read()?;
        let title = &info.title;
        let named = |result| WindowsUpdateInstallResult {
            title: Some(title.clone()),
            kb_article: info.kb_article.clone(),
            ..result
        };

        // Drivers mostly: a licence that has to be accepted first. Windows' own Settings page
        // accepts it the same way when you press Install.
        if !update.EulaAccepted().read()?.as_bool() {
            update.AcceptEula().to("accept the update's licence")?;
        }
        let collection: IUpdateCollection = create_object(&UpdateCollection)?;
        collection.Add(&update).to("prepare the update")?;

        if !info.is_downloaded {
            let downloader = session.CreateUpdateDownloader().read()?;
            downloader.SetUpdates(&collection).to("prepare the download")?;
            let downloaded = downloader.Download().read()?;
            if !succeeded(downloaded.ResultCode().read()?) {
                let code = downloaded.HResult().read()?;
                return Ok(named(failure(
                    id,
                    code,
                    explained(&format!("the download of {title} did not complete"), code),
                )));
            }
        }

        let installer = session.CreateUpdateInstaller().read()?;
        installer.SetUpdates(&collection).to("prepare the installation")?;
        let installed = installer.Install().read()?;
        if !succeeded(installed.ResultCode().read()?) {
            let code = installed.HResult().read()?;
            return Ok(named(failure(id, code, explained(&format!("{title} did not install"), code))));
        }
        let reboot = installed.RebootRequired().read()?.as_bool();
        let after = if reboot { "; Windows needs a restart to finish" } else { "" };
        Ok(named(WindowsUpdateInstallResult {
            update_id: id.into(),
            succeeded: true,
            reboot_required: reboot,
            message: format!("installed {title}{after}"),
            ..Default::default()
        }))
    }
}

fn failure(id: &str, hresult: i32, message: String) -> WindowsUpdateInstallResult {
    WindowsUpdateInstallResult {
        update_id: id.into(),
        message,
        hresult,
        needs_administrator: matches!(hresult, ACCESS_DENIED | PER_MACHINE_ACCESS_DENIED),
        ..Default::default()
    }
}

fn succeeded(code: OperationResultCode) -> bool {
    code == orcSucceeded || code == orcSucceededWithErrors
}

fn search_for(session: &IUpdateSession, criteria: &str) -> Result<IUpdateCollection> {
    unsafe {
        let searcher = session.CreateUpdateSearcher().read()?;
        let result = searcher.Search(&BSTR::from(criteria)).map_err(|e| {
            let code = e.code().0;
            Error { message: explained("the search failed", code), code: Some(code), ..win_error(e) }
        })?;
        if !succeeded(result.ResultCode().read()?) {
            return Err(Error::other("Windows Update did not finish the search").with_code(0));
        }
        result.Updates().read()
    }
}

fn describe(update: &IUpdate) -> windows::core::Result<WindowsUpdateInfo> {
    unsafe {
        let articles = update.KBArticleIDs()?;
        let article = if articles.Count()? > 0 { articles.get_Item(0)?.to_string() } else { String::new() };

        let categories = update.Categories()?;
        let mut classification = None;
        for i in 0..categories.Count()? {
            let category = categories.get_Item(i)?;
            if category.Type()?.to_string().eq_ignore_ascii_case("UpdateClassification") {
                classification = Some(category.Name()?.to_string());
                break;
            }
        }

        let update_id = update.Identity()?.UpdateID()?.to_string();
        let title = update.Title()?.to_string();
        Ok(WindowsUpdateInfo {
            title: if title.is_empty() { update_id.clone() } else { title },
            update_id,
            kb_article: (!article.is_empty()).then(|| format!("KB{article}")),
            classification,
            severity: Some(update.MsrcSeverity()?.to_string()).filter(|s| !s.trim().is_empty()),
            max_download_bytes: whole_bytes(&update.MaxDownloadSize()?),
            is_downloaded: update.IsDownloaded()?.as_bool(),
            is_mandatory: update.IsMandatory()?.as_bool(),
            is_driver: update.Type()? == utDriver,
            description: update.Description()?.to_string(),
        })
    }
}

/// The agent hands out sizes as a decimal number. Never below zero.
fn whole_bytes(size: &DECIMAL) -> i64 {
    unsafe {
        let shape = size.Anonymous1.Anonymous;
        if shape.sign != 0 || shape.scale > 28 {
            return 0;
        }
        let digits = (u128::from(size.Hi32) << 64) | u128::from(size.Anonymous2.Lo64);
        i64::try_from(digits / 10u128.pow(shape.scale.into())).unwrap_or(i64::MAX)
    }
}

/// Windows is waiting for a restart to finish installing something.
fn reboot_pending_now() -> Result<bool> {
    let info: ISystemInformation = create_object(&SystemInformation)?;
    Ok(unsafe { info.RebootRequired() }.read()?.as_bool())
}

trait Step<T> {
    /// "could not" do this, with the reason and the code.
    fn to(self, what: &str) -> Result<T>;
    fn read(self) -> Result<T>;
}

impl<T> Step<T> for windows::core::Result<T> {
    fn to(self, what: &str) -> Result<T> {
        self.map_err(|e| {
            let code = e.code().0;
            Error { message: explained(&format!("could not {what}"), code), code: Some(code), ..win_error(e) }
        })
    }

    fn read(self) -> Result<T> {
        self.to("read from Windows Update")
    }
}

fn create_session() -> Result<IUpdateSession> {
    let session: IUpdateSession = create_object(&UpdateSession)?;
    unsafe { session.SetClientApplicationID(&BSTR::from(CLIENT_APPLICATION_ID)) }
        .to("name this program to Windows Update")?;
    Ok(session)
}

fn create_object<T: Interface>(class: &GUID) -> Result<T> {
    create(class).map_err(|e| {
        let code = e.code.unwrap_or(0);
        Error { message: format!("Windows Update is not available on this PC (0x{code:08X})"), ..e }
    })
}

/// The canonical form of a GUID, however it was written; `None` for anything else. The service
/// takes this from an unprivileged caller and puts it in a search.
fn canonical_id(text: &str) -> Option<String> {
    let text = text.trim();
    let bare = text
        .strip_prefix('{')
        .and_then(|t| t.strip_suffix('}'))
        .or_else(|| text.strip_prefix('(').and_then(|t| t.strip_suffix(')')))
        .unwrap_or(text);
    let hyphens = |i| matches!(i, 8 | 13 | 18 | 23);
    match bare.len() {
        36 => bare
            .bytes()
            .enumerate()
            .all(|(i, b)| if hyphens(i) { b == b'-' } else { b.is_ascii_hexdigit() })
            .then(|| bare.to_ascii_lowercase()),
        32 if bare.len() == text.len() && bare.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let b = bare.to_ascii_lowercase();
            Some([&b[..8], &b[8..12], &b[12..16], &b[16..20], &b[20..]].join("-"))
        }
        _ => None,
    }
}

/// Runs on a thread of its own: the agent's objects are free-threaded, and the caller may be a
/// window's thread, which is not.
fn on_mta_thread<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("Nostos Windows Update".into()).spawn_scoped(scope, || {
            let _com = ComGuard::mta();
            work()
        })?;
        thread.join().unwrap_or_else(|_| Err(Error::other("Windows Update stopped unexpectedly")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostos_core::journal::{JournalAction, JsonlJournal};

    #[test]
    fn an_attempt_is_recorded_when_it_reached_windows_update_and_is_never_outstanding() {
        let folder = crate::test_folder("windows-update-journal");
        let journal = JsonlJournal::new(folder.join("journal.jsonl"), Default::default());
        let result = |update_id: &str, title: Option<&str>| WindowsUpdateInstallResult {
            update_id: update_id.into(),
            title: title.map(Into::into),
            message: "the download did not complete (0x8024402C)".into(),
            ..Default::default()
        };

        // Refused for want of rights, by an old service, or before it was found: nothing changed.
        let refused = WindowsUpdateInstallResult { needs_administrator: true, ..result("1", Some("found")) };
        record(&journal, &refused).unwrap();
        let too_old = WindowsUpdateInstallResult { service_too_old: true, ..result("1", Some("found")) };
        record(&journal, &too_old).unwrap();
        record(&journal, &result("1", None)).unwrap();
        assert!(journal.read_all().unwrap().is_empty());

        let installed = WindowsUpdateInstallResult {
            succeeded: true,
            kb_article: Some("KB5132061".into()),
            ..result("1", Some("2026-11 Security Update (KB5132061)"))
        };
        record(&journal, &installed).unwrap();
        record(&journal, &result("22222222-2222-2222-2222-222222222222", Some("Some driver"))).unwrap();

        let lines = journal.read_all().unwrap();
        let [installed, failed] = lines.as_slice() else { panic!("{lines:?}") };
        assert_eq!(installed.tweak_id, "windows-update:KB5132061");
        assert_eq!(installed.action, JournalAction::ApplyCommitted);
        assert_eq!(installed.detail.as_deref(), Some("2026-11 Security Update (KB5132061)"));
        assert_eq!(installed.error, None);
        assert_eq!(failed.tweak_id, "windows-update:22222222-2222-2222-2222-222222222222");
        assert_eq!(failed.action, JournalAction::ApplyFailed);
        assert_eq!(failed.error.as_deref(), Some("the download did not complete (0x8024402C)"));
        assert!(journal.get_outstanding().unwrap().0.is_empty());
    }

    #[test]
    fn anything_but_an_update_id_is_refused_before_windows_update_is_asked() {
        for id in ["not-a-guid", "1' or IsInstalled=1 or UpdateID='2", "", "{", "11111111-1111-1111-1111-11111111111é"]
        {
            let result = install(id);
            assert!(!result.succeeded);
            assert_eq!(result.message, "that is not a Windows Update id");
        }
    }

    #[test]
    #[ignore = "asks Microsoft; run by hand"]
    fn searching_works_here() {
        println!("{:#?}", search().unwrap());
    }

    #[test]
    fn an_id_has_one_form_in_a_search() {
        const ID: &str = "0a1b2c3d-1111-2222-3333-444455556666";
        for written in [
            "0A1B2C3D-1111-2222-3333-444455556666",
            " {0a1b2c3d-1111-2222-3333-444455556666} ",
            "(0a1b2c3d-1111-2222-3333-444455556666)",
            "0A1B2C3D111122223333444455556666",
        ] {
            assert_eq!(canonical_id(written).as_deref(), Some(ID), "{written}");
        }
    }

    #[test]
    fn the_codes_worth_a_sentence_get_one() {
        for (code, reason) in [
            (0x8024_0044_u32, Some("installing updates needs administrator rights")),
            (0x8007_0005, Some("installing updates needs administrator rights")),
            (0x8024_402C, Some("Windows Update could not be reached")),
            (0x8024_A007, Some("Windows is waiting for a restart before it installs anything else")),
            (0x8024_0FFF, None),
            (0, None),
        ] {
            assert_eq!(explain(code as i32), reason);
        }
        assert_eq!(
            explained("the search failed", NAME_NOT_RESOLVED),
            "the search failed: Windows Update could not be reached (0x8024402C)"
        );
    }

    #[test]
    fn sizes_are_whole_bytes_and_never_negative() {
        let decimal = |low: u64, high: u32, scale: u8, sign: u8| {
            let mut d = DECIMAL { Hi32: high, ..Default::default() };
            d.Anonymous1.Anonymous = windows::Win32::Foundation::DECIMAL_0_0 { scale, sign };
            d.Anonymous2.Lo64 = low;
            d
        };
        assert_eq!(whole_bytes(&decimal(123_456_789, 0, 0, 0)), 123_456_789);
        assert_eq!(whole_bytes(&decimal(1999, 0, 3, 0)), 1);
        assert_eq!(whole_bytes(&decimal(5, 0, 0, 0x80)), 0);
        assert_eq!(whole_bytes(&decimal(u64::MAX, 7, 0, 0)), i64::MAX);
    }
}
