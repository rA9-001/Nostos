using System.Globalization;

namespace Nostos.Core.Watch;

/// <summary>
/// What a crash most likely means, from what Windows recorded about it: for a program, the file
/// it was running when it stopped; for a blue screen, the stop code.
///
/// <para>Neither is proof. A program crashing inside the graphics driver can still be the
/// program's fault, and the file at fault in a blue screen is in a memory dump only an
/// administrator may read. But the file and the code narrow it from "something" to one or two
/// things worth trying first, which is what a person needs.</para>
/// </summary>
public static class CrashCauses
{
    // ------------------------------------------------------------------ programs

    /// <summary>Files of the three graphics drivers, by the start of their names.</summary>
    private static readonly (string Prefix, string Cause)[] Modules =
    [
        // NVIDIA's user-mode drivers (DirectX, OpenGL, Vulkan, compute).
        ("nvwgf2um", "nvidia"), ("nvd3dum", "nvidia"), ("nvoglv", "nvidia"), ("nvumdshim", "nvidia"),
        ("nvgpucomp", "nvidia"), ("nvldumd", "nvidia"), ("nvcuda", "nvidia"), ("nvvk", "nvidia"),
        // AMD's.
        ("atiumd", "amd"), ("atidxx", "amd"), ("amdxc", "amd"), ("atio6axx", "amd"), ("amdvlk", "amd"),
        ("aticfx", "amd"), ("amdihk", "amd"),
        // Intel's.
        ("igd10", "intel"), ("igd12", "intel"), ("igdumd", "intel"), ("igxelpicd", "intel"), ("ig9icd", "intel"),
        ("igc64", "intel"), ("igdrcl", "intel"), ("igvk", "intel"),

        // Overlays: other programs drawing inside the game. A common cause, and easy to test by
        // turning one off.
        ("gameoverlayrenderer", "overlay"), ("discordhook", "overlay"), ("discord_overlay", "overlay"),
        ("rtsshooks", "overlay"), ("graphics-hook", "overlay"), ("eosovh", "overlay"), ("igo64", "overlay"),
        ("nvspcap", "overlay"), ("overlay64", "overlay"), ("medal-hook", "overlay"), ("obs-vulkan", "overlay"),

        // Windows' graphics layers: the call came from the game, the trouble is usually the driver below.
        ("d3d9.dll", "graphics"), ("d3d11.dll", "graphics"), ("d3d12.dll", "graphics"), ("d3d12core.dll", "graphics"),
        ("dxgi.dll", "graphics"), ("vulkan-1.dll", "graphics"), ("opengl32.dll", "graphics"), ("d3dcompiler", "graphics"),

        // Audio.
        ("audioses.dll", "audio"), ("mmdevapi.dll", "audio"), ("xaudio2", "audio"),

        // The C and C++ runtimes programs are built on: a missing or damaged copy, or the program itself.
        ("vcruntime140", "runtime"), ("msvcp140", "runtime"), ("ucrtbase.dll", "runtime"), ("msvcr1", "runtime"),

        // .NET.
        ("coreclr.dll", "dotnet"), ("clr.dll", "dotnet"), ("clrjit.dll", "dotnet"),

        // Windows' own core files: the program handed them something broken.
        ("ntdll.dll", "windows"), ("kernelbase.dll", "windows"), ("kernel32.dll", "windows"), ("combase.dll", "windows"),
        ("user32.dll", "windows"), ("win32u.dll", "windows"),
    ];

    /// <summary>The kinds a program crash can be put down to, for tests and for the strings.</summary>
    public static readonly string[] AppCauses =
        ["nvidia", "amd", "intel", "overlay", "graphics", "audio", "runtime", "dotnet", "windows", "itself", "cpu", "other"];

    /// <summary>The causes that come down to the graphics driver.</summary>
    public static bool IsGraphics(string cause) => cause is "nvidia" or "amd" or "intel" or "graphics";

    /// <summary>
    /// The likely cause of a program's crash: <paramref name="module"/> is the file it was in,
    /// <paramref name="code"/> the exception code ("c0000005"). Null when nothing was recorded.
    /// </summary>
    public static string? ForApp(string app, string module, string code)
    {
        var m = module.Trim().ToLowerInvariant();
        var c = code.Trim().ToLowerInvariant().Replace("0x", "", StringComparison.Ordinal);

        // An instruction the processor refused: an unstable overclock or undervolt far more
        // often than a program bug.
        if (c == "c000001d")
            return "cpu";
        // An unhandled .NET exception, reported from Windows' own files.
        if (c == "e0434352")
            return "dotnet";
        if (m.Length == 0 || m == "unknown")
            return null;
        if (string.Equals(m, app.Trim(), StringComparison.OrdinalIgnoreCase))
            return "itself";

        foreach (var (prefix, cause) in Modules)
        {
            if (m.StartsWith(prefix, StringComparison.Ordinal))
                return cause;
        }

        return "other";
    }

    // ------------------------------------------------------------------ blue screens

    /// <summary>The kinds a stop code falls into; each has its own explanation and advice.</summary>
    public static readonly string[] StopCauses = ["driver", "graphics", "memory", "hardware", "disk", "power", "system"];

    /// <summary>The common stop codes: their names, as Microsoft documents them, and what usually causes them.</summary>
    private static readonly Dictionary<uint, (string Name, string Cause)> StopCodes = new()
    {
        [0x0A] = ("IRQL_NOT_LESS_OR_EQUAL", "driver"),
        [0xD1] = ("DRIVER_IRQL_NOT_LESS_OR_EQUAL", "driver"),
        [0x1E] = ("KMODE_EXCEPTION_NOT_HANDLED", "driver"),
        [0x3B] = ("SYSTEM_SERVICE_EXCEPTION", "driver"),
        [0x7E] = ("SYSTEM_THREAD_EXCEPTION_NOT_HANDLED", "driver"),
        [0x8E] = ("KERNEL_MODE_EXCEPTION_NOT_HANDLED", "driver"),
        [0x133] = ("DPC_WATCHDOG_VIOLATION", "driver"),
        [0x139] = ("KERNEL_SECURITY_CHECK_FAILURE", "driver"),
        [0xC2] = ("BAD_POOL_CALLER", "driver"),
        [0x19] = ("BAD_POOL_HEADER", "driver"),
        [0xC5] = ("DRIVER_CORRUPTED_EXPOOL", "driver"),
        [0xBE] = ("ATTEMPTED_WRITE_TO_READONLY_MEMORY", "driver"),
        [0xFC] = ("ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY", "driver"),
        [0xC4] = ("DRIVER_VERIFIER_DETECTED_VIOLATION", "driver"),
        [0x116] = ("VIDEO_TDR_FAILURE", "graphics"),
        [0x117] = ("VIDEO_TDR_TIMEOUT_DETECTED", "graphics"),
        [0x119] = ("VIDEO_SCHEDULER_INTERNAL_ERROR", "graphics"),
        [0x10E] = ("VIDEO_MEMORY_MANAGEMENT_INTERNAL", "graphics"),
        [0x113] = ("VIDEO_DXGKRNL_FATAL_ERROR", "graphics"),
        [0x1A] = ("MEMORY_MANAGEMENT", "memory"),
        [0x50] = ("PAGE_FAULT_IN_NONPAGED_AREA", "memory"),
        [0x4E] = ("PFN_LIST_CORRUPT", "memory"),
        [0x109] = ("CRITICAL_STRUCTURE_CORRUPTION", "memory"),
        [0x124] = ("WHEA_UNCORRECTABLE_ERROR", "hardware"),
        [0x101] = ("CLOCK_WATCHDOG_TIMEOUT", "hardware"),
        [0x7F] = ("UNEXPECTED_KERNEL_MODE_TRAP", "hardware"),
        [0x7A] = ("KERNEL_DATA_INPAGE_ERROR", "disk"),
        [0x77] = ("KERNEL_STACK_INPAGE_ERROR", "disk"),
        [0xF4] = ("CRITICAL_OBJECT_TERMINATION", "disk"),
        [0x154] = ("UNEXPECTED_STORE_EXCEPTION", "disk"),
        [0xED] = ("UNMOUNTABLE_BOOT_VOLUME", "disk"),
        [0x24] = ("NTFS_FILE_SYSTEM", "disk"),
        [0x9F] = ("DRIVER_POWER_STATE_FAILURE", "power"),
        [0xA0] = ("INTERNAL_POWER_ERROR", "power"),
        [0xEF] = ("CRITICAL_PROCESS_DIED", "system"),
        [0xC000021A] = ("STATUS_SYSTEM_PROCESS_TERMINATED", "system"),
    };

    /// <summary>
    /// The stop code's name and cause, from "0x0000009f" or "9F". Null for one not in the list,
    /// which then gets the general advice. The variants Windows marks with 0x10000000 are the same stop.
    /// </summary>
    public static (string Name, string Cause)? ForStopCode(string code)
    {
        var text = code.Trim();
        if (text.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
            text = text[2..];
        if (!uint.TryParse(text, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var value))
            return null;
        if (StopCodes.TryGetValue(value, out var known))
            return known;
        return (value & 0xF0000000) == 0x10000000 && StopCodes.TryGetValue(value & 0x0FFFFFFF, out var variant) ? variant : null;
    }
}
