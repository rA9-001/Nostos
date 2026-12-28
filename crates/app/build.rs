#[path = "../../tools/windows_resource.rs"]
mod windows_resource;

/// Draws in the pixels of every screen it is on.
const SETTINGS: &str = r#"<dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
<activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
<longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>"#;

fn main() {
    windows_resource::embed("Nostos", SETTINGS, Some("assets/nostos.ico"));

    // The two background programs travel inside this one. Without these variables, as in every
    // everyday build, it simply carries none.
    for (variable, flag) in [("NOSTOS_SERVICE_EXE", "carries_service"), ("NOSTOS_WATCH_EXE", "carries_watcher")] {
        println!("cargo:rerun-if-env-changed={variable}");
        println!("cargo:rustc-check-cfg=cfg({flag})");
        if let Some(path) = std::env::var(variable).ok().filter(|p| !p.is_empty()) {
            assert!(std::path::Path::new(&path).is_absolute(), "{variable} has to be an absolute path");
            println!("cargo:rerun-if-changed={path}");
            println!("cargo:rustc-cfg={flag}");
        }
    }
}
