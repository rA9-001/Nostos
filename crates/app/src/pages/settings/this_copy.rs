//! Which copy of Nostos this is, and which one the service belongs to.

use std::path::{Path, PathBuf};

use nostos_core::paths;
use nostos_core::updates::{Version, current_version, release_version};
use nostos_sys::version::FileVersion;
use nostos_sys::{paths as places, process};
use nostos_system::service_control::service_installer::{self, ServiceState};
use nostos_system::updates::update_installer::{InstallKind, UpdateInstaller};

use super::block;
use crate::kit::*;
use crate::startup::embedded_service;
use crate::updating::is_development;

/// A version and the commit it was built from.
#[derive(Clone, Debug, PartialEq)]
struct Build {
    version: Version,
    commit: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// One file with the service inside.
    Single,
    /// A folder with the service beside the program.
    Folder,
    /// Neither: a build that comes without a service.
    Bare,
}

#[derive(Clone, Debug, PartialEq)]
struct Service {
    state: ServiceState,
    path: Option<PathBuf>,
    build: Option<Build>,
    /// Windows would start a file that is no longer there.
    file_is_missing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThisCopy {
    build: Build,
    exe: PathBuf,
    kind: Kind,
    portable: bool,
    data: PathBuf,
    service: Service,
}

impl Build {
    /// "0.4.0+454abefa7e00b301…", as the build writes it into the file.
    fn parse(text: &str) -> Option<Self> {
        let (version, commit) = text.trim().split_once('+').unwrap_or((text.trim(), ""));
        let version = release_version::parse(version.split('-').next()?)?;
        let commit = commit.get(..7).unwrap_or(commit);
        Some(Self { version, commit: (!commit.is_empty()).then(|| commit.into()) })
    }

    fn of(file: &Path) -> Option<Self> {
        Self::parse(&FileVersion::read(file)?.string("ProductVersion")?)
    }

    fn text(&self) -> String {
        match &self.commit {
            Some(commit) => format!("{} ({commit})", self.version),
            None => self.version.to_string(),
        }
    }

    /// Two builds made on somebody's own PC both have no version; their commits tell them apart.
    fn differs_from(&self, other: &Self) -> bool {
        let commits_differ = self.commit.is_some() && other.commit.is_some() && self.commit != other.commit;
        self.version != other.version || (is_development(self.version) && commits_differ)
    }
}

/// Asks Windows, so it runs in the background.
pub fn read() -> ThisCopy {
    let exe = places::current_exe();
    let kind = match UpdateInstaller::kind() {
        InstallKind::Folder => Kind::Folder,
        InstallKind::SingleFile if embedded_service::is_carried() => Kind::Single,
        InstallKind::SingleFile => Kind::Bare,
    };
    let state = service_installer::query_state();
    let path = if state == ServiceState::NotInstalled { None } else { service_installer::query_binary_path() };
    ThisCopy {
        build: Build::of(&exe).unwrap_or(Build { version: current_version(), commit: None }),
        exe,
        kind,
        portable: paths::is_portable(),
        data: paths::root().into(),
        service: Service {
            state,
            build: path.as_deref().and_then(Build::of),
            file_is_missing: path.as_ref().is_some_and(|p| !p.is_file()),
            path,
        },
    }
}

impl ThisCopy {
    fn version_text(&self) -> String {
        match is_development(self.build.version) {
            true => tf!("about.version.dev", self.build.commit.as_deref().unwrap_or("?")),
            false => self.build.text(),
        }
    }

    fn kind_text(&self) -> String {
        let kind = match self.kind {
            Kind::Single => t("about.kind.single"),
            Kind::Folder => t("about.kind.folder"),
            Kind::Bare => t("about.kind.folder.bare"),
        };
        if self.portable { tf!("about.kind.portable", kind) } else { kind.into() }
    }

    fn service_text(&self) -> String {
        let state = match self.service.state {
            ServiceState::NotInstalled if self.kind == Kind::Single && !self.portable => {
                return t("about.service.none.single").into();
            }
            ServiceState::NotInstalled => return t("about.service.none").into(),
            ServiceState::Running => t("about.service.state.running"),
            ServiceState::Stopped => t("about.service.state.stopped"),
            ServiceState::Starting | ServiceState::Stopping => t("about.service.state.changing"),
            ServiceState::Unknown => t("about.service.state.unknown"),
        };
        let build = self.service.build.as_ref().map_or_else(|| t("about.service.version.unknown").into(), Build::text);
        let words = tf!("about.service.installed", build, state);
        if self.portable { format!("{words} {}", t("about.service.portable")) } else { words }
    }

    /// What is wrong between this copy and the service, the worst of it first.
    fn warning(&self) -> Option<String> {
        let path = self.service.path.as_deref()?;
        if self.service.file_is_missing {
            return Some(tf!("about.service.orphaned", path.display().to_string()));
        }
        if self.portable {
            return None;
        }
        if let Some(theirs) = self.service.build.as_ref().filter(|b| b.differs_from(&self.build)) {
            return Some(tf!("about.service.mismatch", theirs.text(), self.build.text()));
        }
        // A single file puts its service into Program Files, so only a folder can be another copy.
        let folder = path.parent()?;
        let elsewhere = self.kind != Kind::Single && !places::same(folder, self.exe.parent()?);
        elsewhere.then(|| tf!("about.service.othercopy", folder.display().to_string()))
    }
}

pub fn view<'a>(copy: &'a ThisCopy) -> El<'a> {
    let line = |label: &'static str, value: El<'a>| {
        let label = muted(t(label)).w(150.0).wrapped();
        row().align(Align::Start).gap(12.0).child(label).child(value.wrapped().grow())
    };
    // The smaller letters sit on the line of the label beside them.
    let small = |words: El<'a>| words.mono().size(FONT_DETAIL).margin(0.0, 2.0, 0.0, 0.0);
    let place = |key: &str, path: &Path| small(select_text(key, path.display().to_string()));
    let service = col()
        .gap(4.0)
        .child(text(copy.service_text()).wrapped())
        .with(copy.service.path.as_deref(), |path| place("service-path", path).color(FAINT));
    block(12.0)
        .child(section(t("about.heading")))
        .child(line("about.version", small(text(copy.version_text())).semibold()))
        .child(line("about.kind", text(copy.kind_text())))
        .child(line("about.location", place("copy-path", &copy.exe)).with(copy.exe.parent(), open_button))
        .child(line("about.data", place("data-path", &copy.data)).child(open_button(&copy.data)))
        .child(line("about.service", service).with(copy.service.path.as_deref().and_then(Path::parent), open_button))
        .with(copy.warning(), |words| {
            banner(Tone::Warn).margin(0.0, 0.0, 0.0, 0.0).child(muted(words).wrapped().grow())
        })
}

fn open_button<'a>(folder: &Path) -> El<'a> {
    let folder = folder.to_path_buf();
    compact(ghost(t("about.open"))).on_click(move |app, _| {
        if app.live && folder.is_dir() {
            let _ = process::open(&folder.to_string_lossy());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(text: &str) -> Build {
        Build::parse(text).unwrap()
    }

    /// A folder with a matching service that runs.
    fn installed() -> ThisCopy {
        ThisCopy {
            build: build("0.4.0+454abefa7e"),
            exe: r"C:\Games\Nostos\Nostos.exe".into(),
            kind: Kind::Folder,
            portable: false,
            data: r"C:\ProgramData\Nostos".into(),
            service: Service {
                state: ServiceState::Running,
                path: Some(r"C:\Games\Nostos\Nostos.Service.exe".into()),
                build: Some(build("0.4.0+454abefa7e")),
                file_is_missing: false,
            },
        }
    }

    fn without_service() -> Service {
        Service { state: ServiceState::NotInstalled, path: None, build: None, file_is_missing: false }
    }

    #[test]
    fn a_file_version_is_read_with_its_commit() {
        for (text, expected) in [
            ("0.4.0+454abefa7e00b301d6b4a3d45494b5c08a720d88", "0.4.0 (454abef)"),
            ("0.4.0", "0.4.0"),
            ("1.2.3-beta+abc", "1.2.3 (abc)"),
            ("1.2", "1.2.0"),
        ] {
            assert_eq!(build(text).text(), expected);
        }
        assert_eq!(Build::parse(""), None);
        assert_eq!(Build::parse("not a version"), None);
    }

    #[test]
    fn a_development_build_says_so_with_its_commit() {
        let copy = ThisCopy { build: build("0.0.0+76ac7f52"), ..installed() };
        assert_eq!(copy.version_text(), tf!("about.version.dev", "76ac7f5"));
        assert_eq!(installed().version_text(), "0.4.0 (454abef)");
    }

    #[test]
    fn the_kind_says_whether_it_is_one_file_and_whether_it_is_portable() {
        assert_eq!(installed().kind_text(), t("about.kind.folder"));
        let single = ThisCopy { kind: Kind::Single, service: without_service(), ..installed() };
        assert_eq!(single.service_text(), t("about.service.none.single"));
        let portable = ThisCopy { portable: true, ..single };
        assert_eq!(portable.kind_text(), tf!("about.kind.portable", t("about.kind.single")));
        assert_eq!(portable.service_text(), t("about.service.none"));
        assert_eq!(portable.warning(), None);
    }

    #[test]
    fn a_matching_service_is_described_without_a_warning() {
        let copy = installed();
        let expected = tf!("about.service.installed", "0.4.0 (454abef)", t("about.service.state.running"));
        assert_eq!(copy.service_text(), expected);
        assert_eq!(copy.warning(), None);
    }

    #[test]
    fn a_service_of_another_build_is_called_out_unless_this_copy_does_not_use_it() {
        let mut copy = installed();
        copy.service.build = Some(build("0.3.0+df18d11"));
        let words = tf!("about.service.mismatch", "0.3.0 (df18d11)", "0.4.0 (454abef)");
        assert_eq!(copy.warning(), Some(words));
        copy.portable = true;
        assert_eq!(copy.warning(), None);
        assert!(copy.service_text().ends_with(t("about.service.portable")));
    }

    #[test]
    fn two_development_builds_differ_by_their_commit() {
        let mut copy = ThisCopy { build: build("0.0.0+aaaaaaa1"), ..installed() };
        copy.service.build = Some(build("0.0.0+76ac7f52"));
        assert!(copy.warning().unwrap().contains("0.0.0 (76ac7f5)"));
        copy.service.build = Some(copy.build.clone());
        assert_eq!(copy.warning(), None);
        copy.service.build = Some(build("0.0.0"));
        assert_eq!(copy.warning(), None, "nothing is known of that one");
    }

    #[test]
    fn a_service_from_elsewhere_is_named_and_one_that_is_gone_matters_most() {
        let mut copy = installed();
        copy.service.path = Some(r"D:\Other\Nostos.Service.exe".into());
        assert_eq!(copy.warning(), Some(tf!("about.service.othercopy", r"D:\Other")));
        let single = ThisCopy { kind: Kind::Single, ..copy.clone() };
        assert_eq!(single.warning(), None, "that is where a single file puts it");
        copy.service.file_is_missing = true;
        copy.service.build = None;
        assert_eq!(copy.warning(), Some(tf!("about.service.orphaned", r"D:\Other\Nostos.Service.exe")));
    }
}
