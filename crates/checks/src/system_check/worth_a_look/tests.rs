use super::*;
use crate::test::*;

fn now() -> Timestamp {
    at("2026-12-17T12:00:00Z")
}

fn item(kind: LookKind, name: &str, bytes: i64, days_ago: u32) -> LookCandidate {
    LookCandidate {
        kind,
        name: name.into(),
        path: format!(r"C:\D\{name}"),
        bytes,
        last_used_utc: Some(now() - days_ago * DAY),
        id: None,
        about: None,
    }
}

fn names(items: &[LookCandidate]) -> Vec<&str> {
    items.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn only_old_large_installers_and_long_unplayed_large_games_are_worth_a_look() {
    let picked = pick(
        [
            item(LookKind::Installer, "setup.exe", 200 * MB, 60),
            item(LookKind::Installer, "SETUP.EXE", 200 * MB, 60),
            item(LookKind::Installer, "fresh.exe", 200 * MB, 2),
            item(LookKind::Installer, "tiny.msi", 2 * MB, 60),
            item(LookKind::Installer, "notes.pdf", 900 * MB, 60),
            item(LookKind::Game, "Old Game", 60 * GB, 200),
            item(LookKind::Game, "Played Game", 80 * GB, 5),
            item(LookKind::Game, "Small Game", GB, 400),
        ],
        now(),
    );
    assert_eq!(names(&picked), ["Old Game", "setup.exe"]);
}

#[test]
fn a_numbered_copy_is_traced_to_its_original() {
    for (name, original) in [
        ("setup (1).exe", Some("setup.exe")),
        ("Docker Desktop Installer (12).exe", Some("Docker Desktop Installer.exe")),
        ("setup (1) (2).exe", Some("setup (1).exe")),
        ("LICENSE (3)", Some("LICENSE")),
        ("tool v1.2 (3)", Some("tool v1.2")),
        ("notes (draft).txt", None),
        ("photo (1234).jpg", None),
        (" (1).exe", None),
        ("setup.exe", None),
    ] {
        assert_eq!(original_of(name).as_deref(), original, "{name}");
    }
}

fn download(name: &str, megabytes: i64, days_ago: u32, product: Option<&str>) -> DownloadFile {
    DownloadFile {
        name: name.into(),
        path: format!(r"C:\D\{name}"),
        bytes: megabytes * MB,
        added_utc: now() - days_ago * DAY,
        product: product.map(Into::into),
    }
}

#[test]
fn each_download_gets_the_most_certain_reason_it_can_go() {
    use LookKind::*;
    let (files, expected): (Vec<_>, Vec<_>) = [
        (
            download("Docker Desktop Installer.exe", 540, 100, Some("Docker Desktop")),
            (Installed, Some("Docker Desktop")),
        ),
        (
            download("Docker Desktop Installer (1).exe", 540, 100, Some("Docker Desktop")),
            (Duplicate, Some("Docker Desktop Installer.exe")),
        ),
        (
            download("VSCodeUserSetup-x64-1.117.0.exe", 150, 10, Some("Visual Studio Code")),
            (Installed, Some("Microsoft Visual Studio Code (User)")),
        ),
        (download("LibreOffice_26.8.0_Win_x86-64.msi", 357, 10, None), (Installed, Some("LibreOffice 26.8.0.1"))),
        (download("tools.zip", 80, 1, None), (Unpacked, Some("tools"))),
        // An archive of one's own is not an installer: only large and months old does it count.
        (download("clips.zip", 80, 100, None), (LargeDownload, None)),
        (download("OllamaSetup.exe", 1300, 100, Some("Ollama")), (Installer, None)),
        (download("holiday.mp4", 2048, 100, None), (LargeDownload, None)),
        (download("setup.exe", 30, 1, Some("Setup")), (Installer, None)),
    ]
    .into_iter()
    .unzip();
    let installed =
        ["Docker Desktop", "Microsoft Visual Studio Code (User)", "LibreOffice 26.8.0.1", "Steam"].map(String::from);

    let found = from_downloads(&files, &["Tools".into()], &installed);
    assert_eq!(found.iter().map(|c| (c.kind, c.about.as_deref())).collect::<Vec<_>>(), expected);

    // A plain "setup.exe" from yesterday is not old enough to be worth a look yet.
    let picked = pick(found, now());
    assert_eq!(picked.len(), 7);
    assert!(!names(&picked).contains(&"setup.exe"));
}

#[test]
fn a_copy_that_differs_from_its_original_is_not_called_a_copy() {
    let files = [download("report.pdf", 5, 0, None), download("report (1).pdf", 6, 0, None)];
    assert!(from_downloads(&files, &[], &[]).iter().all(|c| c.kind == LookKind::LargeDownload));
}

#[test]
fn what_each_kind_may_be_removed_by() {
    use LookKind::*;
    for (kind, bin, sure, windows) in [
        (Duplicate, true, true, false),
        (Installed, true, true, false),
        (Unpacked, true, true, false),
        (LargeDownload, true, false, false),
        (Installer, true, false, false),
        (Game, false, false, false),
        (UnusedProgram, false, false, false),
        // An installer running as administrator unpacked it, so Explorer deletes it, asking for rights.
        (DriverLeftover, false, false, false),
        (WindowsOld, false, false, true),
        (MemoryDump, false, false, true),
    ] {
        let c = item(kind, "x", GB, 0);
        assert_eq!((c.goes_to_bin(), c.is_sure(), c.needs_windows_cleanup()), (bin, sure, windows), "{kind:?}");
    }
}

// ---------------------------------------------------------------- unused programs

fn program(name: &str, exe: &str) -> ProgramUse {
    ProgramUse {
        id: format!("machine:{name}"),
        name: name.into(),
        bytes: 2 * GB,
        exes: vec![exe.into()],
        installed_on: Some(DateOnly::new(2025, 1, 1)),
    }
}

/// These runs among enough others for a real Prefetch record.
fn runs(known: &[(&str, u32)]) -> Vec<(String, Timestamp)> {
    let mut list: Vec<_> = known.iter().map(|(exe, days)| (exe.to_string(), now() - *days * DAY)).collect();
    list.extend((list.len()..MIN_RUNS).map(|i| (format!("FILLER{i}.EXE"), now() - 300 * DAY)));
    list
}

#[test]
fn a_program_is_unused_by_its_last_run_or_by_its_absence_from_a_long_record() {
    let programs = [
        program("Blender", "blender.exe"),
        program("Daily Tool", "tool.exe"),
        program("Never Opened", "never.exe"),
        program("Microsoft Visual C++ 2015 Redistributable", "x.exe"),
        ProgramUse { installed_on: Some(DateOnly::new(2026, 12, 1)), ..program("Brand New", "new.exe") },
    ];
    let found = unused(&programs, &runs(&[("BLENDER.EXE", 250), ("TOOL.EXE", 1)]));

    let about: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.about.as_deref(), c.last_used_utc)).collect();
    let days = |count: u32| Some(now() - count * DAY);
    assert_eq!(
        about,
        [
            ("Blender", Some("ran"), days(250)),
            ("Daily Tool", Some("ran"), days(1)),
            ("Never Opened", Some("before"), days(300))
        ]
    );
    assert_eq!(names(&pick(found, now())), ["Blender", "Never Opened"]);
}

#[test]
fn a_long_program_name_matches_the_name_prefetch_cut_short() {
    let name = "ThisLauncherHasAVeryLongName.exe";
    let found = unused(&[program("Long", name)], &runs(&[(&name.to_uppercase()[..29], 1)]));
    assert_eq!((found[0].about.as_deref(), found[0].last_used_utc), (Some("ran"), Some(now() - DAY)));
}

#[test]
fn without_a_real_prefetch_record_no_program_is_called_unused() {
    assert!(unused(&[program("Blender", "blender.exe")], &[("OTHER.EXE".into(), now() - 400 * DAY)]).is_empty());
}
