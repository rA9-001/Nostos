//! The whole daemon, over a pipe of its own, driven by the client the app uses.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use nostos_core::engine::TweakRegistry;
use nostos_core::journal::JournalAction;
use nostos_core::tweak::{Options, Tweak, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{categories, id};
use nostos_sys::from_pwstr;
use windows::Win32::Foundation::{HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::core::{Owned, PWSTR};

use super::*;
use crate::test::{self, Lines, TestFolder};

const TIMEOUT: Duration = Duration::from_secs(5);

/// A switch in memory.
struct Switch {
    meta: TweakMetadata,
    on: Arc<AtomicBool>,
    /// Reading waits here, once for each message.
    held: Option<Mutex<mpsc::Receiver<()>>>,
}

fn switch(id: &str) -> Switch {
    let meta = TweakMetadata {
        id: id.into(),
        title: format!("Title of {id}"),
        summary: "Grüße".into(),
        category: categories::PERFORMANCE,
        requires_elevation: false,
        ..Default::default()
    };
    Switch { meta, on: Arc::default(), held: None }
}

impl Tweak for Switch {
    fn metadata(&self) -> &TweakMetadata {
        &self.meta
    }

    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        if let Some(held) = &self.held {
            let _ = held.lock().unwrap().recv_timeout(TIMEOUT);
        }
        let on = self.on.load(Ordering::SeqCst);
        Ok(TweakState::new(on, if on { "on" } else { "off" }))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        Ok(TweakSnapshot::create(&self.meta.id, self.on.load(Ordering::SeqCst).into()))
    }

    fn apply(&self, _: &TweakContext) -> Result<()> {
        self.on.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, _: &TweakContext) -> Result<()> {
        self.on.store(snapshot.data.as_bool().unwrap(), Ordering::SeqCst);
        Ok(())
    }

    fn verify(&self, _: &TweakContext) -> Result<bool> {
        Ok(self.on.load(Ordering::SeqCst))
    }
}

/// A daemon at work, with its own pipe and its own folder.
struct Running {
    pipe: String,
    lines: Lines,
    folder: TestFolder,
    stopping: Cancel,
    thread: Option<thread::JoinHandle<Result<()>>>,
}

fn start(name: &str, tweaks: Vec<Switch>) -> Running {
    start_with(name, tweaks, |_| {})
}

fn start_with(name: &str, tweaks: Vec<Switch>, change: impl FnOnce(&mut OptimizerDaemon)) -> Running {
    let folder = test::folder(name);
    let lines = Lines::default();
    let log = lines.log();
    let journal: Arc<dyn Journal> = Arc::new(JsonlJournal::new(folder.join("journal.jsonl"), log.clone()));
    let tweaks = tweaks.into_iter().map(|t| Arc::new(t) as Arc<dyn Tweak>).collect();
    let mut daemon = OptimizerDaemon {
        configuration: ServiceConfiguration::default(),
        engine: TweakEngine::new(TweakRegistry::new(tweaks).unwrap(), journal.clone()).with_log(log.clone()),
        log,
        journal,
        profiles: folder.join("profiles"),
        is_system: false,
        changing: Mutex::new(()),
        updating: Mutex::new(()),
        verbose: true,
    };
    change(&mut daemon);
    let (pipe, stopping) = (format!("NostosTests.{}", id::new_id()), Cancel::new());
    let thread = {
        let (pipe, stopping) = (pipe.clone(), stopping.clone());
        thread::spawn(move || daemon.run(&pipe, &stopping))
    };
    Running { pipe, lines, folder, stopping, thread: Some(thread) }
}

impl Running {
    fn client(&self) -> OptimizerClient {
        OptimizerClient::connect_to(&self.pipe, TIMEOUT).unwrap()
    }

    /// The pipe without the client's manners.
    fn raw(&self) -> File {
        let until = Instant::now() + TIMEOUT;
        loop {
            match File::options().read(true).write(true).open(format!(r"\\.\pipe\{}", self.pipe)) {
                Ok(file) => return file,
                Err(e) if Instant::now() > until => panic!("{e}"),
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    fn logs(&self, text: &str) {
        let until = Instant::now() + TIMEOUT;
        while !self.lines.has(text) {
            assert!(Instant::now() < until, "never logged: {text}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Returns how long the daemon took to stop.
    fn stop(&mut self) -> Duration {
        let begun = Instant::now();
        self.stopping.cancel();
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap().unwrap();
        }
        begun.elapsed()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

fn change(ids: &[&str]) -> ChangeRequest {
    ChangeRequest { tweak_ids: ids.iter().map(|id| id.to_string()).collect(), ..Default::default() }
}

/// Sends text as it is and reads one answer.
fn ask(pipe: &mut BufReader<File>, text: &[u8]) -> IpcResponse {
    pipe.get_mut().write_all(text).unwrap();
    let mut answer = String::new();
    pipe.read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).unwrap_or_else(|e| panic!("{e}: {answer:?}"))
}

#[test]
fn a_tweak_goes_on_and_off_over_the_pipe() {
    let tweak = switch("a.switch");
    let on = tweak.on.clone();
    let mut daemon = start("round trip", vec![tweak, switch("b.other")]);
    let client = daemon.client();

    let ping = client.ping().unwrap();
    assert_eq!((ping.catalog_size, ping.outstanding_changes, ping.process_id), (2, 0, std::process::id()));
    assert_eq!(ping.service_version, current_version().to_string());

    let all = client.status(&change(&[])).unwrap();
    assert_eq!(all.iter().map(|s| s.tweak.id.as_str()).collect::<Vec<_>>(), ["a.switch", "b.other"]);
    assert_eq!((all[0].tweak.summary.as_str(), all[0].state_description.as_str()), ("Grüße", "off"));

    let dry = client.apply(&ChangeRequest { dry_run: true, ..change(&["a.switch"]) }).unwrap();
    assert_eq!(dry[0].outcome, Outcome::Skipped);
    assert!(!on.load(Ordering::SeqCst));

    let applied = client.apply(&ChangeRequest { origin: "test".into(), ..change(&["a.switch"]) }).unwrap();
    assert_eq!((applied.len(), applied[0].outcome), (1, Outcome::Applied));
    assert!(on.load(Ordering::SeqCst));
    let one = client.status(&change(&["a.switch"])).unwrap();
    assert!(one.len() == 1 && one[0].is_applied && one[0].is_managed_by_us);
    assert_eq!(client.ping().unwrap().outstanding_changes, 1);

    let journal = client.journal(1).unwrap();
    assert_eq!((journal.len(), journal[0].action.as_str()), (1, "ApplyCommitted"));
    assert_eq!((journal[0].tweak_id.as_str(), journal[0].origin.as_str()), ("a.switch", "test"));

    let reverted = client.revert(&ChangeRequest { all: true, ..Default::default() }).unwrap();
    assert_eq!((reverted.len(), reverted[0].outcome), (1, Outcome::Reverted));
    assert!(!on.load(Ordering::SeqCst));
    assert_eq!(client.revert(&change(&["a.switch"])).unwrap()[0].outcome, Outcome::NothingToRevert);

    daemon.stop();
    assert!(daemon.lines.has("Info starting v0.0.0, catalog has 2 tweaks"));
    assert!(daemon.lines.has(&format!("Info running as {}", security::current_account())));
    assert!(daemon.lines.has(&format!("Debug pipe: {} -> apply", security::current_account())));
    assert!(daemon.lines.has("Info stopped"));
    // Nothing works any more, and the client can tell.
    assert!(client.ping().is_err());
}

#[test]
fn what_belongs_to_the_user_is_left_to_the_app() {
    let mut mine = switch("user.thing");
    mine.meta.scope = TweakScope::User;
    let on = mine.on.clone();
    let daemon = start_with("refusals", vec![switch("machine.thing"), mine], |d| d.is_system = true);
    let client = daemon.client();

    let results = client.apply(&change(&["machine.thing", "user.thing", "nvidia:Base:00A06946"])).unwrap();
    let find = |id: &str| results.iter().find(|r| r.tweak_id == id).unwrap();
    assert_eq!(find("machine.thing").outcome, Outcome::Applied);
    assert_eq!(
        (find("user.thing").outcome, find("user.thing").message.as_str()),
        (Outcome::Skipped, USER_SCOPED_REFUSAL)
    );
    assert!(!on.load(Ordering::SeqCst));
    assert_eq!(find("nvidia:Base:00A06946").message, DRIVER_CHANGES_REFUSAL);
    assert_eq!(client.revert(&change(&["nvidia:Base:00A06946"])).unwrap()[0].message, DRIVER_CHANGES_REFUSAL);
}

/// SYSTEM has settings of its own under the same names. Undoing the user's there would write the
/// prior value to the wrong account and call it done.
#[test]
fn what_the_user_changed_is_neither_repaired_nor_undone_as_system() {
    let folder = test::folder("user journal");
    let journal: Arc<dyn Journal> = Arc::new(JsonlJournal::new(folder.join("journal.jsonl"), Log::default()));
    let mut users = switch("user.thing");
    users.meta.scope = TweakScope::User;
    let (users, machines) = (Arc::new(users), Arc::new(switch("machine.thing")));
    let tweaks: Vec<Arc<dyn Tweak>> = vec![users.clone(), machines.clone()];
    let engine = || TweakEngine::new(TweakRegistry::new(tweaks.clone()).unwrap(), journal.clone());
    let both = ["user.thing", "machine.thing"].map(|id| TweakSelection::with_options(id, Options::new()));
    engine().apply_many(&both, &TweakContext::default(), "gui", None, &Cancel::new()).unwrap();
    // What SYSTEM sees: its own settings, where nothing was ever changed.
    users.on.store(false, Ordering::SeqCst);
    machines.on.store(false, Ordering::SeqCst);

    let daemon = start_with("user changes", Vec::new(), |daemon| {
        (daemon.engine, daemon.journal) = (engine(), journal.clone());
        daemon.is_system = true;
    });
    daemon.logs("Warn reconcile: machine.thing had drifted, re-applied: ");
    assert!(machines.on.load(Ordering::SeqCst) && !users.on.load(Ordering::SeqCst));

    let client = daemon.client();
    assert_eq!(client.revert(&change(&["user.thing"])).unwrap()[0].message, USER_SCOPED_REFUSAL);
    let undone = client.revert(&ChangeRequest { all: true, ..change(&[]) }).unwrap();
    let undone: Vec<_> = undone.iter().map(|r| (r.tweak_id.as_str(), r.outcome)).collect();
    assert_eq!(undone, [("machine.thing", Outcome::Reverted)]);
    // Still there for the app to undo.
    assert!(journal.get_outstanding().unwrap().get("user.thing").is_some());
}

#[test]
fn a_profile_is_applied_by_name() {
    let daemon = start("profiles", vec![switch("a.switch"), switch("b.other")]);
    let client = daemon.client();
    assert_eq!(client.profiles().unwrap(), []);
    std::fs::create_dir(daemon.folder.join("profiles")).unwrap();
    let text = r#"{"name": "Calm", "description": "Less", "tweaks": [{"tweakId": "b.other"}]}"#;
    std::fs::write(daemon.folder.join(r"profiles\calm.json"), text).unwrap();

    let listed = client.profiles().unwrap();
    assert_eq!((listed.len(), listed[0].tweak_count, listed[0].name.as_str()), (1, 1, "Calm"));
    let applied = client.apply_profile(&ApplyProfileRequest { name: "CALM".into(), dry_run: false }).unwrap();
    assert_eq!((applied[0].tweak_id.as_str(), applied[0].outcome), ("b.other", Outcome::Applied));
    assert_eq!(client.journal(30).unwrap()[0].origin, "profile:Calm");
    let missing = client.apply_profile(&ApplyProfileRequest { name: "none".into(), dry_run: false }).unwrap_err();
    assert!(missing.message.starts_with("No profile named 'none' in "), "{missing}");
}

/// Everything here is refused before it could change anything on this PC.
#[test]
fn commands_that_name_nothing_real_do_nothing() {
    let daemon = start_with("nothing real", vec![switch("a.switch")], |d| d.is_system = true);
    let client = daemon.client();
    let startup = client.startup_set(&StartupSetRequest { id: "machine-run:none of these".into(), enabled: false });
    let startup = startup.unwrap();
    assert!(!startup.ok && startup.message.starts_with("no startup entry with that id;"), "{startup:?}");

    let repair = |step: &str, adapter: Option<&str>| {
        let request = NetworkRepairRequest { step: step.into(), adapter: adapter.map(Into::into) };
        client.network_repair(&request).unwrap()
    };
    let unknown = repair("Nonsense", None);
    assert!(!unknown.ok && unknown.message == "unknown repair" && unknown.step == "Nonsense");
    let nowhere = repair("RestartAdapter", Some("no \" such & adapter"));
    assert!(!nowhere.ok && nowhere.message == "no such network adapter");
    assert!(
        daemon.lines.has("Info network repair: RestartAdapter on no \" such & adapter: failed no such network adapter")
    );

    let update = WindowsUpdateInstallRequest { update_id: "' OR 1=1".into() };
    let update = client.windows_update_install(&update).unwrap();
    assert!(!update.succeeded && update.message == "that is not a Windows Update id");

    // The program that runs this test is no installation.
    let itself = client.self_update(&SelfUpdateRequest { version: "99.0.0".into() }).unwrap();
    assert!(!itself.started && itself.message.starts_with("this service is not running from"), "{itself:?}");
    assert_eq!(client.journal(30).unwrap(), []);
}

#[test]
fn a_bad_request_gets_an_answer_and_the_connection_goes_on() {
    let daemon = start("bad requests", vec![switch("a.switch")]);
    let mut pipe = BufReader::new(daemon.raw());
    let deep =
        format!("{{\"Id\":\"d\",\"Command\":\"status\",\"Payload\":{}{}}}\n", "[".repeat(9000), "]".repeat(9000));
    for (text, id, error) in [
        (&b"\n"[..], "unknown", ""),
        (b"null\r\n", "unknown", "empty request"),
        (b"{\"Id\":\n", "unknown", ""),
        (b"\xFF\xFE\x00\n", "unknown", ""),
        (b"{\"Id\":\"\xC3\x28\",\"Command\":\"ping\"}\n", "unknown", ""),
        (b"{\"Id\":\"1\",\"Command\":\"format-c\"}\n", "1", "unknown command 'format-c'"),
        (b"{\"Id\":\"2\",\"Command\":\"apply\"}\n", "2", "'apply' requires a payload."),
        (b"{\"Id\":\"3\",\"Command\":\"apply\",\"Payload\":null}\n", "3", "'apply' requires a payload."),
        (b"{\"Id\":\"4\",\"Command\":\"apply\",\"Payload\":[1,2]}\n", "4", ""),
        (b"{\"Id\":\"5\",\"Command\":\"status\",\"Payload\":{\"TweakIds\":[\"gone\"]}}\n", "5", ""),
        (deep.as_bytes(), "d", ""),
    ] {
        let answer = ask(&mut pipe, text);
        let said = answer.error.clone().unwrap_or_default();
        assert!(!answer.ok && !said.is_empty() && answer.id == id, "{answer:?}");
        assert!(error.is_empty() || said == error, "{said}");
        assert!(daemon.lines.has(&format!("Warn pipe: request failed: {said}")) || said.starts_with("unknown command"));
    }

    // Two in one write, the way a hurried program sends them, with a mark at the front, and the
    // spelling most programs use.
    let two = b"\xEF\xBB\xBF{\"id\":\"6\",\"command\":\"ping\"}\r\n{\"Id\":\"7\",\"Command\":\"ping\"}\n";
    assert!(ask(&mut pipe, two).id == "6" && ask(&mut pipe, b"").id == "7");

    // In pieces.
    pipe.get_mut().write_all(b"{\"Id\":\"8\",\"Com").unwrap();
    thread::sleep(Duration::from_millis(20));
    assert!(ask(&mut pipe, b"mand\":\"ping\"}\n").ok);
}

#[test]
fn a_request_has_a_size_and_its_sender_is_hung_up_on() {
    let daemon = start("too large", vec![switch("a.switch")]);
    // As large as may be: refused for what it says, not for its size.
    let mut pipe = BufReader::new(daemon.raw());
    let mut large = vec![b'x'; MAX_REQUEST_BYTES];
    large.push(b'\n');
    assert_eq!(ask(&mut pipe, &large).id, "unknown");

    // One more, and it does not wait for the end of the line. The clients stay and hold on.
    let held: Vec<_> = (0..6)
        .map(|_| {
            let mut pipe = daemon.raw();
            let _ = pipe.write_all(&vec![b'x'; MAX_REQUEST_BYTES + 1]);
            assert!(!matches!(pipe.read(&mut [0; 16]), Ok(1..)));
            pipe
        })
        .collect();
    daemon.logs(&format!(": request exceeded {MAX_REQUEST_BYTES} bytes and was refused"));
    assert!(daemon.client().ping().is_ok());
    drop(held);
}

#[test]
fn slow_and_silent_clients_keep_nobody_waiting() {
    let mut slow = switch("slow.one");
    let (release, held) = mpsc::channel();
    slow.held = Some(Mutex::new(held));
    let mut daemon = start("several", vec![slow, switch("a.switch")]);

    let silent = daemon.raw();
    let busy = daemon.client();
    let waiting = thread::spawn(move || busy.status(&change(&["slow.one"])));
    daemon.logs("-> status");
    let quick = daemon.client();
    let fourth = daemon.client();
    assert_eq!(quick.apply(&change(&["a.switch"])).unwrap()[0].outcome, Outcome::Applied);
    assert!(fourth.ping().is_ok());

    // All places are taken now. The next client gets one as soon as somebody leaves.
    let refused = OptimizerClient::connect_to(&daemon.pipe, Duration::from_millis(50));
    assert!(refused.is_err());
    let next = thread::spawn({
        let pipe = daemon.pipe.clone();
        move || OptimizerClient::connect_to(&pipe, TIMEOUT).unwrap().ping().is_ok()
    });
    thread::sleep(Duration::from_millis(30));
    drop(fourth);
    assert!(next.join().unwrap());

    release.send(()).unwrap();
    assert_eq!(waiting.join().unwrap().unwrap()[0].state_description, "off");
    // The silent one is still there, and does not hold up the end.
    assert!(daemon.stop() < Duration::from_secs(1));
    drop(silent);
}

#[test]
fn a_client_that_asks_and_never_listens_does_not_hold_up_the_end() {
    let many = (0..200).map(|n| switch(&format!("switch.{n}"))).collect();
    let mut daemon = start("deaf", many);
    let mut deaf = daemon.raw();
    for n in 0..3 {
        deaf.write_all(format!("{{\"Id\":\"{n}\",\"Command\":\"status\"}}\n").as_bytes()).unwrap();
    }
    daemon.logs("-> status");
    let gone = daemon.raw();
    drop(gone);
    assert!(daemon.client().ping().is_ok());
    thread::sleep(Duration::from_millis(50));
    assert!(daemon.stop() < Duration::from_secs(1));
}

#[test]
fn what_windows_reset_is_put_back_at_the_start() {
    let folder = test::folder("drift journal");
    let journal = JsonlJournal::new(folder.join("journal.jsonl"), Log::default());
    let context = TweakContext { options: Options::new(), ..Default::default() };
    let entry = |action| nostos_core::journal::JournalEntry::create("a.switch", action, &context, "manual");
    let snapshot = Some(TweakSnapshot::create("a.switch", false.into()));
    journal.append(&nostos_core::journal::JournalEntry { snapshot, ..entry(JournalAction::ApplyIntent) }).unwrap();
    journal.append(&entry(JournalAction::ApplyCommitted)).unwrap();

    let tweak = switch("a.switch");
    let on = tweak.on.clone();
    let daemon = start_with("drift", vec![tweak], |daemon| {
        let journal: Arc<dyn Journal> = Arc::new(journal);
        let tweaks = daemon.engine.registry.all().to_vec();
        daemon.engine = TweakEngine::new(TweakRegistry::new(tweaks).unwrap(), journal.clone());
        daemon.journal = journal;
    });
    daemon.logs("Warn reconcile: a.switch had drifted, re-applied: ");
    assert!(on.load(Ordering::SeqCst));
}

fn access_rules(pipe: &File) -> String {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut text = PWSTR::null();
    unsafe {
        let (handle, what) = (HANDLE(pipe.as_raw_handle()), DACL_SECURITY_INFORMATION);
        GetSecurityInfo(handle, SE_KERNEL_OBJECT, what, None, None, None, None, Some(&mut descriptor)).ok().unwrap();
        let descriptor = Owned::new(HLOCAL(descriptor.0));
        let descriptor = PSECURITY_DESCRIPTOR(descriptor.0);
        ConvertSecurityDescriptorToStringSecurityDescriptorW(descriptor, SDDL_REVISION_1, what, &mut text, None)
            .unwrap();
        let text = Owned::new(HLOCAL(text.0.cast()));
        from_pwstr(PWSTR(text.0.cast()))
    }
}

#[test]
fn only_the_accounts_named_may_open_the_pipe_and_only_from_this_pc() {
    let somebody = "S-1-5-21-1111111111-2222222222-3333333333-1001";
    let daemon = start_with("access", vec![switch("a.switch")], |daemon| {
        daemon.configuration.allowed_sids = vec!["S-1-5-32-bad)(A;;FA;;;WD".into(), somebody.into()];
    });
    let own = ServiceConfiguration::current_user_sid().unwrap();
    // The built-in administrator, which CI runs as: Windows has two letters for that one.
    let own = if own.ends_with("-500") { "LA".into() } else { own };
    let expected = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{own})(A;;0x12019b;;;{somebody})");
    assert_eq!(access_rules(&daemon.raw()), expected);
    assert!(daemon.lines.has("Warn ignoring malformed SID in service.json: 'S-1-5-32-bad)(A;;FA;;;WD'"));

    // The same pipe by way of the network.
    assert!(File::options().read(true).write(true).open(format!(r"\\127.0.0.1\pipe\{}", daemon.pipe)).is_err());
    assert!(daemon.client().ping().is_ok());
}

#[test]
fn a_pipe_name_that_is_taken_is_not_shared() {
    let first = start("name taken", vec![switch("a.switch")]);
    assert!(first.client().ping().is_ok());
    let lines = Lines::default();
    let second = ControlPipeServer::new(&first.pipe, &ServiceConfiguration::default(), lines.log(), false).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| second.run(&|_| Err(Error::other("never asked"))));
        let until = Instant::now() + TIMEOUT;
        while !lines.has("Warn pipe listener 0: ") {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..8 {
            assert!(first.client().ping().is_ok());
        }
        second.stop();
    });
}

#[test]
fn the_prefetch_folder_tells_when_a_program_last_ran() {
    let folder = test::folder("prefetch");
    let at = |days: u64| std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
    for (name, days) in [
        ("STEAM.EXE-1A2B3C4D.pf", 9),
        ("STEAM.EXE-99999999.pf", 2),
        ("Steam.exe-00000000.PF", 5),
        ("MY-GAME.EXE-1A2B3C4D.pf", 1),
        ("-1A2B3C4D.pf", 1),
        ("NODASH.pf", 1),
        ("ReadyBoot-1.etl", 1),
    ] {
        File::create(folder.join(name)).unwrap().set_modified(at(days)).unwrap();
    }
    let runs = program_runs(&folder);
    let names: Vec<_> = runs.iter().map(|run| run.exe.to_uppercase()).collect();
    assert_eq!(names, ["MY-GAME.EXE", "STEAM.EXE"]);
    let age = Timestamp::now().since(runs[1].last_run_utc).as_secs();
    assert!((2 * 86_400..2 * 86_400 + 60).contains(&age), "{age}");
    assert_eq!(program_runs(&folder.join("none")), []);
}
