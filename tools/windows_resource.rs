//! The version block and the manifest inside every program, for the build scripts of the programs:
//!
//! ```ignore
//! #[path = "../../tools/windows_resource.rs"]
//! mod windows_resource;
//! ```
//!
//! Installed copies are compared by these versions, so the release workflow sets NOSTOS_VERSION
//! to the tag. Without it a build is 0.0.0, which every release is newer than.

use std::process::Command;

/// `about` is what Task Manager calls the program. `settings` goes into the manifest beside the
/// request to run with the rights of whoever starts it: none of the programs asks for more.
pub fn embed(about: &str, settings: &str, icon: Option<&str>) {
    println!("cargo:rerun-if-env-changed=NOSTOS_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let text = std::env::var("NOSTOS_VERSION").unwrap_or_default();
    let [major, minor, patch] = parse(&text).unwrap_or_else(|| panic!("NOSTOS_VERSION '{text}' is not a version"));
    let version = format!("{major}.{minor}.{patch}");
    let number = u64::from(major) << 48 | u64::from(minor) << 32 | u64::from(patch) << 16;

    let mut resource = winresource::WindowsResource::new();
    resource
        .set("ProductName", "Nostos")
        .set("FileDescription", about)
        .set("CompanyName", "Nostos contributors")
        .set("LegalCopyright", "Copyright (c) 2026 Nostos contributors")
        .set("FileVersion", &format!("{version}.0"))
        // "0.4.0+454abef...": the Settings page shows the commit.
        .set("ProductVersion", &commit().map_or(version.clone(), |commit| format!("{version}+{commit}")))
        .set_version_info(winresource::VersionInfo::FILEVERSION, number)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, number)
        .set_manifest(&manifest(settings));
    if let Some(icon) = icon {
        println!("cargo:rerun-if-changed={icon}");
        resource.set_icon(icon);
    }
    resource.compile().expect("the version resource could not be compiled");
}

/// "v0.4.0" or "0.4.0"; nothing at all is 0.0.0.
fn parse(text: &str) -> Option<[u16; 3]> {
    let text = text.trim();
    if text.is_empty() {
        return Some([0; 3]);
    }
    let parts: Option<Vec<u16>> = text.trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok()).collect();
    parts?.try_into().ok()
}

/// The commit this is built from, when it is built from a repository.
fn commit() -> Option<String> {
    let git = |args: &[&str]| {
        let output = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
    };
    // Written on every commit and checkout.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]).filter(|path| std::path::Path::new(path).exists())
    {
        println!("cargo:rerun-if-changed={log}");
    }
    git(&["rev-parse", "HEAD"])
}

fn manifest(settings: &str) -> String {
    format!(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
<requestedExecutionLevel level="asInvoker" uiAccess="false"/>
</requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
<supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
</application></compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
{settings}
</windowsSettings></application>
</assembly>"#
    )
}
