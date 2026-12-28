use std::cell::RefCell;

use nostos_core::updates::release_version::Version;

use super::*;
use crate::test::{self, Lines};

fn write(folder: &Path, name: &str, content: &[u8]) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// Every file in a folder with its content, by name.
fn contents(folder: &Path) -> Vec<(String, String)> {
    let mut found: Vec<_> = files_in(folder)
        .unwrap()
        .into_iter()
        .map(|file| {
            let content = std::fs::read(folder.join(&file.name)).unwrap();
            (file.name.to_string_lossy().into_owned(), String::from_utf8_lossy(&content).into_owned())
        })
        .collect();
    found.sort();
    found
}

fn pairs(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files.iter().map(|(name, content)| (name.to_string(), content.to_string())).collect()
}

/// A service that only remembers what it was asked, and fails when told to.
struct Pretend {
    running: bool,
    fails: &'static str,
    asked: RefCell<Vec<String>>,
}

impl Pretend {
    fn new(running: bool, fails: &'static str) -> Self {
        Self { running, fails, asked: RefCell::default() }
    }

    fn ask(&self, what: String) -> Result<()> {
        let fails = !self.fails.is_empty() && what.starts_with(self.fails);
        // Once: the old build starts again.
        let before = self.asked.borrow().contains(&what);
        self.asked.borrow_mut().push(what);
        if fails && !before { Err(Error::other("as told")) } else { Ok(()) }
    }
}

impl ServiceControl for Pretend {
    fn is_running(&self) -> bool {
        self.running
    }

    fn stop(&self) -> Result<()> {
        self.ask("stop".into())
    }

    fn register(&self, executable: &Path) -> Result<()> {
        // At this point the new build has to be there already.
        self.ask(format!("register {}", std::fs::read_to_string(executable).unwrap()))
    }

    fn start(&self) -> Result<()> {
        self.ask("start".into())
    }
}

#[test]
fn a_new_build_takes_the_place_of_the_old_one() {
    let (staged, target) = (test::folder("update-staged"), test::folder("update-target"));
    write(&staged, SERVICE_EXE, b"new service");
    write(&staged, r"profiles\deep\security.json", b"new profile");
    write(&target, SERVICE_EXE, b"old service");
    write(&target, "Nostos.Service.exe.old", b"older service");
    write(&target, "readme.txt", b"stays");

    let files = files_in(&staged).unwrap();
    assert!(is_build(&files, &target));
    let (service, lines) = (Pretend::new(true, ""), Lines::default());
    install(&files, &target, &service, &lines.log()).unwrap();
    assert_eq!(*service.asked.borrow(), ["stop", "register new service", "start"]);
    let expected =
        [(SERVICE_EXE, "new service"), (r"profiles\deep\security.json", "new profile"), ("readme.txt", "stays")];
    assert_eq!(contents(&target), pairs(&expected));
    assert!(lines.has("Info apply-update: replaced 2 file(s) in "));

    // One that did not run is not started either.
    let service = Pretend::new(false, "");
    install(&files, &target, &service, &Log::default()).unwrap();
    assert_eq!(*service.asked.borrow(), ["register new service"]);
}

#[test]
fn a_program_that_still_runs_is_no_obstacle() {
    let (staged, target) = (test::folder("update-running-staged"), test::folder("update-running"));
    let ping = folders::system32().join("ping.exe");
    let run = |program: &Path| {
        let mut command = std::process::Command::new(program);
        command.args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
    };
    write(&staged, SERVICE_EXE, b"new");
    std::fs::copy(&ping, target.join(SERVICE_EXE)).unwrap();
    std::fs::copy(&ping, target.join("Nostos.Service.exe.old")).unwrap();
    // The build of now, and one that an earlier update could not delete.
    let mut running = [run(&target.join(SERVICE_EXE)), run(&target.join("Nostos.Service.exe.old"))];

    let result = install(&files_in(&staged).unwrap(), &target, &Pretend::new(true, ""), &Log::default());
    let alive = running.iter_mut().all(|process| process.try_wait().unwrap().is_none());
    for process in &mut running {
        process.kill().unwrap();
        process.wait().unwrap();
    }
    result.unwrap();
    assert!(alive);
    let names: Vec<_> = contents(&target).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, [SERVICE_EXE, "Nostos.Service.exe.2.old", "Nostos.Service.exe.old"]);
    assert_eq!(std::fs::read(target.join(SERVICE_EXE)).unwrap(), b"new");
}

#[test]
fn a_failed_update_leaves_the_old_build_running() {
    let old = [(SERVICE_EXE, "old service"), ("readme.txt", "old readme")];
    for (fails, asked) in [
        ("stop", &["stop", "start"][..]),
        ("register", &["stop", "register new service", "start"]),
        ("start", &["stop", "register new service", "start", "start"]),
    ] {
        let (staged, target) = (test::folder("update-fails-staged"), test::folder("update-fails"));
        for (name, content) in old {
            write(&target, name, content.as_bytes());
        }
        write(&staged, SERVICE_EXE, b"new service");
        write(&staged, "readme.txt", b"new readme");
        write(&staged, "added.txt", b"new file");
        let service = Pretend::new(true, fails);
        let failed = install(&files_in(&staged).unwrap(), &target, &service, &Log::default());
        assert_eq!(failed.unwrap_err().message, "as told");
        assert_eq!(*service.asked.borrow(), asked);
        assert_eq!(contents(&target), pairs(&old), "{fails}");
    }

    // A file that cannot be written is noticed before the service is touched.
    let target = test::folder("update-fails-early");
    write(&target, SERVICE_EXE, b"old service");
    let missing = [
        NewFile { name: SERVICE_EXE.into(), content: Content::Bytes(b"new".into()) },
        NewFile { name: "gone.txt".into(), content: Content::File(target.join("no such file")) },
    ];
    let service = Pretend::new(true, "");
    assert!(install(&missing, &target, &service, &Log::default()).is_err());
    assert!(service.asked.borrow().is_empty());
    assert_eq!(contents(&target), pairs(&[(SERVICE_EXE, "old service")]));
}

#[test]
fn half_a_build_is_not_an_update() {
    let target = test::folder("update-shape");
    let file = |name: &str| NewFile { name: name.into(), content: Content::Bytes(Vec::new()) };
    assert!(is_build(&[file(SERVICE_EXE)], &target));
    assert!(!is_build(&[file(APP_EXE), file(r"bin\Nostos.Service.exe")], &target));
    write(&target, APP_EXE, b"app");
    assert!(!is_build(&[file(SERVICE_EXE)], &target));
    assert!(is_build(&[file(SERVICE_EXE), file(APP_EXE)], &target));
}

/// Made for this test with the release tool. The private key is gone.
const PUBLIC_KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAESAoad3LKdM6bc/CUbpe/8l+bJRn8/3rQV/FCBoeXFA/hSC06pkOmsmp21BTmU/r6yYnsErUsef2mYiCFGwtZpA==";
/// The hash of [`archive`].
const SUMS: &[u8] = b"d96547d7b714d545e68d8ccd8c9c8880c201317f2a2a91b4adfd4319dc114ecf  Nostos-9.0.0-win-x64.zip\n";
const SIGNATURE: &[u8] =
    b"MEYCIQD/cPSJjJxCTDC0IDtg7r1YX1R/k6w1swXHpniGa+MpzgIhAPewW9piEKEXWEIS3502pjJdY3K5iCDBrFcvNEhJI8Nd";

fn archive() -> Vec<u8> {
    zip::write(&[(SERVICE_EXE, b"new service"), (APP_EXE, b"new app"), ("profiles/a.json", b"{}")])
}

#[test]
fn what_a_user_could_have_changed_is_only_installed_with_the_release_keys_signature() {
    let folder = test::folder("update-signed");
    let name = "Nostos-9.0.0-win-x64.zip";
    let hand_over = |sums: &[u8], signature: &[u8], archive: &[u8]| {
        for (name, content) in [(CHECKSUM_ASSET, sums), (SIGNATURE_ASSET, signature), (name, archive)] {
            write(&folder, name, content);
        }
        // Lies beside it, the way updates used to be handed over.
        write(&folder, SERVICE_EXE, b"somebody else's service");
    };
    let read = |installed: Version| signed_files(&folder, PUBLIC_KEY, installed).unwrap();
    let old = Version(0, 9, 0, 0);

    hand_over(SUMS, SIGNATURE, &archive());
    let target = test::folder("update-signed-target");
    let Ok(files) = read(old) else { panic!("refused") };
    install(&files, &target, &Pretend::new(false, ""), &Log::default()).unwrap();
    let expected = [(APP_EXE, "new app"), (SERVICE_EXE, "new service"), (r"profiles\a.json", "{}")];
    let mut expected = pairs(&expected);
    expected.sort();
    assert_eq!(contents(&target), expected);

    let refusal = |installed| read(installed).err().unwrap();
    assert_eq!(refusal(Version(9, 0, 0, 0)), "9.0.0 is not newer than this installation (9.0.0)");
    hand_over(SUMS, SIGNATURE, b"another archive");
    assert_eq!(refusal(old), "'Nostos-9.0.0-win-x64.zip' does not match its signed hash");
    let other_sums = String::from_utf8_lossy(SUMS).replace("9.0.0", "9.0.1");
    for (sums, signature) in [(other_sums.as_bytes(), SIGNATURE), (SUMS, &b"AAAA"[..]), (SUMS, b""), (b"", SIGNATURE)] {
        hand_over(sums, signature, &archive());
        assert!(refusal(old).ends_with("is not signed by the key this build trusts"));
    }
}

#[test]
fn a_file_outside_the_installation_is_never_written() {
    let target = test::folder("update-outside");
    for name in [r"..\evil.txt", r"C:\evil.txt", "../evil.txt"] {
        let files = [NewFile { name: name.into(), content: Content::Bytes(b"x".into()) }];
        let error = install(&files, &target, &Pretend::new(false, ""), &Log::default()).unwrap_err();
        assert!(error.message.ends_with("points outside the installation."), "{error}");
        assert!(contents(&target).is_empty());
    }
}
