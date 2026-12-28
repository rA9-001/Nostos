//! What a crash most likely means, from what Windows recorded about it: for a program, the file it
//! was running when it stopped; for a blue screen, the stop code.
//!
//! Neither is proof, but they narrow it from "something" to one or two things worth trying first.

// ---------------------------------------------------------------- programs

/// Whose files these are, by the start of their names.
const MODULES: [(&str, &[&str]); 9] = [
    // The three makers' user-mode graphics drivers (DirectX, OpenGL, Vulkan, compute).
    ("nvidia", &["nvwgf2um", "nvd3dum", "nvoglv", "nvumdshim", "nvgpucomp", "nvldumd", "nvcuda", "nvvk"]),
    ("amd", &["atiumd", "atidxx", "amdxc", "atio6axx", "amdvlk", "aticfx", "amdihk"]),
    ("intel", &["igd10", "igd12", "igdumd", "igxelpicd", "ig9icd", "igc64", "igdrcl", "igvk"]),
    // Overlays: other programs drawing inside the game. A common cause, and easy to test by
    // turning one off.
    (
        "overlay",
        &[
            "gameoverlayrenderer",
            "discordhook",
            "discord_overlay",
            "rtsshooks",
            "graphics-hook",
            "eosovh",
            "igo64",
            "nvspcap",
            "overlay64",
            "medal-hook",
            "obs-vulkan",
        ],
    ),
    // Windows' graphics layers: the call came from the game, the trouble is usually the driver below.
    (
        "graphics",
        &[
            "d3d9.dll",
            "d3d11.dll",
            "d3d12.dll",
            "d3d12core.dll",
            "dxgi.dll",
            "vulkan-1.dll",
            "opengl32.dll",
            "d3dcompiler",
        ],
    ),
    ("audio", &["audioses.dll", "mmdevapi.dll", "xaudio2"]),
    // The C and C++ runtimes programs are built on: a missing or damaged copy, or the program itself.
    ("runtime", &["vcruntime140", "msvcp140", "ucrtbase.dll", "msvcr1"]),
    ("dotnet", &["coreclr.dll", "clr.dll", "clrjit.dll"]),
    // Windows' own core files: the program handed them something broken.
    ("windows", &["ntdll.dll", "kernelbase.dll", "kernel32.dll", "combase.dll", "user32.dll", "win32u.dll"]),
];

/// The causes that come down to the graphics driver.
pub fn is_graphics(cause: &str) -> bool {
    matches!(cause, "nvidia" | "amd" | "intel" | "graphics")
}

/// The likely cause of a program's crash: `module` is the file it was in, `code` the exception
/// code ("c0000005"). `None` when nothing was recorded.
pub fn for_app(app: &str, module: &str, code: &str) -> Option<&'static str> {
    let module = module.trim().to_lowercase();
    match code.trim().to_ascii_lowercase().trim_start_matches("0x") {
        // An instruction the processor refused: an unstable overclock or undervolt far more often
        // than a program bug.
        "c000001d" => return Some("cpu"),
        // An unhandled .NET exception, reported from Windows' own files.
        "e0434352" => return Some("dotnet"),
        _ => {}
    }
    if module.is_empty() || module == "unknown" {
        return None;
    }
    if module == app.trim().to_lowercase() {
        return Some("itself");
    }
    let known = MODULES.iter().find(|(_, files)| files.iter().any(|f| module.starts_with(f)));
    Some(known.map_or("other", |(cause, _)| cause))
}

// ---------------------------------------------------------------- blue screens

/// The stop code's name, as Microsoft documents it, and its usual cause, from "0x0000009f" or
/// "9F". `None` for one not in the list, which then gets the general advice.
pub fn for_stop_code(code: &str) -> Option<(&'static str, &'static str)> {
    let code = code.trim();
    let digits = code.strip_prefix("0x").or(code.strip_prefix("0X")).unwrap_or(code);
    let value = u32::from_str_radix(digits, 16).ok()?;
    // The variants Windows marks with 0x10000000 are the same stop.
    stop_code(value).or_else(|| (value >> 28 == 1).then(|| stop_code(value & 0x0FFF_FFFF))?)
}

fn stop_code(value: u32) -> Option<(&'static str, &'static str)> {
    Some(match value {
        0x0A => ("IRQL_NOT_LESS_OR_EQUAL", "driver"),
        0xD1 => ("DRIVER_IRQL_NOT_LESS_OR_EQUAL", "driver"),
        0x1E => ("KMODE_EXCEPTION_NOT_HANDLED", "driver"),
        0x3B => ("SYSTEM_SERVICE_EXCEPTION", "driver"),
        0x7E => ("SYSTEM_THREAD_EXCEPTION_NOT_HANDLED", "driver"),
        0x8E => ("KERNEL_MODE_EXCEPTION_NOT_HANDLED", "driver"),
        0x133 => ("DPC_WATCHDOG_VIOLATION", "driver"),
        0x139 => ("KERNEL_SECURITY_CHECK_FAILURE", "driver"),
        0xC2 => ("BAD_POOL_CALLER", "driver"),
        0x19 => ("BAD_POOL_HEADER", "driver"),
        0xC5 => ("DRIVER_CORRUPTED_EXPOOL", "driver"),
        0xBE => ("ATTEMPTED_WRITE_TO_READONLY_MEMORY", "driver"),
        0xFC => ("ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY", "driver"),
        0xC4 => ("DRIVER_VERIFIER_DETECTED_VIOLATION", "driver"),
        0x116 => ("VIDEO_TDR_FAILURE", "graphics"),
        0x117 => ("VIDEO_TDR_TIMEOUT_DETECTED", "graphics"),
        0x119 => ("VIDEO_SCHEDULER_INTERNAL_ERROR", "graphics"),
        0x10E => ("VIDEO_MEMORY_MANAGEMENT_INTERNAL", "graphics"),
        0x113 => ("VIDEO_DXGKRNL_FATAL_ERROR", "graphics"),
        0x1A => ("MEMORY_MANAGEMENT", "memory"),
        0x50 => ("PAGE_FAULT_IN_NONPAGED_AREA", "memory"),
        0x4E => ("PFN_LIST_CORRUPT", "memory"),
        0x109 => ("CRITICAL_STRUCTURE_CORRUPTION", "memory"),
        0x124 => ("WHEA_UNCORRECTABLE_ERROR", "hardware"),
        0x101 => ("CLOCK_WATCHDOG_TIMEOUT", "hardware"),
        0x7F => ("UNEXPECTED_KERNEL_MODE_TRAP", "hardware"),
        0x7A => ("KERNEL_DATA_INPAGE_ERROR", "disk"),
        0x77 => ("KERNEL_STACK_INPAGE_ERROR", "disk"),
        0xF4 => ("CRITICAL_OBJECT_TERMINATION", "disk"),
        0x154 => ("UNEXPECTED_STORE_EXCEPTION", "disk"),
        0xED => ("UNMOUNTABLE_BOOT_VOLUME", "disk"),
        0x24 => ("NTFS_FILE_SYSTEM", "disk"),
        0x9F => ("DRIVER_POWER_STATE_FAILURE", "power"),
        0xA0 => ("INTERNAL_POWER_ERROR", "power"),
        0xEF => ("CRITICAL_PROCESS_DIED", "system"),
        0xC000_021A => ("STATUS_SYSTEM_PROCESS_TERMINATED", "system"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_crash_is_put_down_to_the_file_it_stopped_in() {
        for (app, module, code, cause) in [
            ("game.exe", "nvwgf2umx_cfg.dll", "c0000005", Some("nvidia")),
            ("game.exe", "amdxc64.dll", "c0000005", Some("amd")),
            ("game.exe", "GameOverlayRenderer64.dll", "c0000005", Some("overlay")),
            ("game.exe", "game.exe", "c0000005", Some("itself")),
            ("game.exe", "ntdll.dll", "c000001d", Some("cpu")),
            ("tool.exe", "KERNELBASE.dll", "e0434352", Some("dotnet")),
            ("game.exe", "unknown", "c0000005", None),
            ("game.exe", "", "", None),
        ] {
            assert_eq!(for_app(app, module, code), cause, "{module} {code}");
        }
    }

    #[test]
    fn a_stop_code_is_named_and_explained() {
        for (code, expected) in [
            ("0x00000116", Some(("VIDEO_TDR_FAILURE", "graphics"))),
            ("0x1000007e", Some(("SYSTEM_THREAD_EXCEPTION_NOT_HANDLED", "driver"))),
            ("124", Some(("WHEA_UNCORRECTABLE_ERROR", "hardware"))),
            ("0x00000abc", None),
            ("not a code", None),
        ] {
            assert_eq!(for_stop_code(code), expected, "{code}");
        }
    }
}
