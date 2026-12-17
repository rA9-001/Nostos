namespace Nostos.Core.SystemCheck;

/// <summary>
/// What the machine says about itself, read once, before any judgement.
///
/// Kept apart from the checks on purpose. Reading is Win32 and can fail in a dozen ways; judging
/// is arithmetic and should not be able to fail at all. With the two separate, every rule can be
/// tested against a machine that does not exist -- one memory stick, a 60 Hz cable, a pagefile
/// turned off -- rather than only against whichever machine the tests happen to run on.
///
/// Every section is nullable. Null means "could not be read", which is a different statement
/// from "read, and nothing wrong", and the page says which.
/// </summary>
public sealed record SystemFacts(
    MemoryFacts? Memory = null,
    IReadOnlyList<DisplayFacts>? Displays = null,
    IReadOnlyList<GpuFacts>? Gpus = null,
    PowerFacts? Power = null,
    IReadOnlyList<DriveFacts>? Drives = null,
    IReadOnlyList<GameLibrary>? Libraries = null,
    WindowsFacts? Windows = null,
    SecurityFacts? Security = null,
    IReadOnlyList<DriveHealth>? DriveHealth = null,
    IReadOnlyList<BatteryHealth>? Batteries = null,
    PrivacyFacts? Privacy = null,
    NetworkFacts? Network = null,
    ProblemFacts? Problems = null,
    HealthHistory? History = null,
    BackupFacts? Backup = null);

/// <summary>
/// What a drive says about its own health. Every figure is the drive's own report, read from
/// its SMART data (SATA) or its health log (NVMe); null where this drive does not report it.
/// </summary>
/// <param name="Name">The model, as the drive gives it.</param>
/// <param name="Letters">Its drive letters, "C: D:", or empty.</param>
/// <param name="Readable">False when the drive answered neither health query: usually USB or RAID.</param>
/// <param name="FailurePredicted">The drive's own SMART verdict that it is about to fail.</param>
/// <param name="CriticalWarning">NVMe critical-warning bits; any set is the drive raising an alarm.</param>
/// <param name="LifeUsedPercent">How much of its rated write endurance an SSD has used. Can pass 100.</param>
/// <param name="MediaErrors">Data it could not read back: NVMe media errors, or SATA uncorrectable sectors.</param>
/// <param name="Reallocated">Sectors a SATA drive has retired and replaced with spares.</param>
/// <param name="Pending">Sectors a SATA drive could not read and is waiting to replace.</param>
public sealed record DriveHealth(
    string Name,
    string Letters,
    bool IsNvme,
    bool? IsSsd,
    bool IsUsb,
    bool Readable,
    bool? FailurePredicted = null,
    int? CriticalWarning = null,
    int? TemperatureC = null,
    int? AvailableSparePercent = null,
    int? SpareThresholdPercent = null,
    int? LifeUsedPercent = null,
    long? PowerOnHours = null,
    long? MediaErrors = null,
    long? Reallocated = null,
    long? Pending = null);

/// <summary>What keeps a copy of the user's own files elsewhere.</summary>
/// <param name="OneDriveFolders">Which of Desktop, Documents and Pictures live in a OneDrive folder, which OneDrive keeps a copy of.</param>
/// <param name="FileHistory">File History is set up for this account.</param>
/// <param name="FileHistoryLastUtc">When File History last updated its record of what it copied; null when unknown.</param>
/// <param name="BackupApps">Installed programs whose job is backing up, by name; what they cover is theirs to know.</param>
public sealed record BackupFacts(
    IReadOnlyList<string> OneDriveFolders,
    bool FileHistory,
    DateTime? FileHistoryLastUtc,
    IReadOnlyList<string> BackupApps);

/// <summary>A laptop battery: what it holds now against what it held new.</summary>
public sealed record BatteryHealth(string? Name, long DesignMilliwattHours, long FullChargeMilliwattHours, int? CycleCount);

/// <summary>One installed memory module, from the firmware's SMBIOS table (type 17).</summary>
/// <param name="SpeedMts">
/// The module's speed as the firmware reports it. On most boards this is the speed it is set to
/// run at rather than what the kit is sold as, which is why the part number is read as well.
/// </param>
/// <param name="ConfiguredMts">The speed it is running at, in MT/s. 0 when not reported.</param>
/// <param name="Kind">The SMBIOS memory type: 0x1A DDR4, 0x22 DDR5, 0x1E LPDDR4, 0x23 LPDDR5.</param>
public sealed record MemoryModule(
    string Locator,
    long SizeBytes,
    int SpeedMts,
    int ConfiguredMts,
    int Kind,
    string? Manufacturer,
    string? PartNumber);

/// <param name="TotalPhysicalBytes">What Windows can use, from GlobalMemoryStatusEx.</param>
/// <param name="HasPagingFile">False when no paging file is configured on any drive.</param>
public sealed record MemoryFacts(
    IReadOnlyList<MemoryModule> Modules,
    long TotalPhysicalBytes,
    bool? HasPagingFile);

/// <summary>One active display, and what it could be running at.</summary>
/// <param name="Name">Windows' device name, "\\.\DISPLAY1".</param>
/// <param name="AdapterName">The graphics adapter it is plugged into, as Windows names it.</param>
/// <param name="AdapterDeviceId">That adapter's PnP id, "PCI\VEN_10DE&amp;DEV_2484...".</param>
/// <param name="MaxHz">The highest refresh rate Windows offers at the current resolution.</param>
public sealed record DisplayFacts(
    string Name,
    string AdapterName,
    string AdapterDeviceId,
    bool IsPrimary,
    int Width,
    int Height,
    int CurrentHz,
    int MaxHz);

/// <summary>One graphics adapter, from Device Manager's properties.</summary>
/// <param name="LinkSpeed">PCI Express generation the link is running at: 1 to 5. Null when not PCIe.</param>
/// <param name="MaxLinkSpeed">The highest generation the card supports.</param>
public sealed record GpuFacts(
    string Name,
    string InstanceId,
    int? LinkWidth,
    int? MaxLinkWidth,
    int? LinkSpeed,
    int? MaxLinkSpeed,
    DateOnly? DriverDate,
    string? DriverVersion);

public sealed record PowerFacts(
    Guid ActiveScheme,
    string SchemeName,
    bool HasBattery,
    bool OnBattery);

/// <param name="IsHardDisk">
/// True for a spinning disk (Windows' "incurs seek penalty"), false for an SSD, null when the
/// drive would not say -- a RAID set, some USB enclosures.
/// </param>
public sealed record DriveFacts(
    string Root,
    bool? IsHardDisk,
    long TotalBytes,
    long FreeBytes,
    bool IsSystem);

/// <summary>A folder a game launcher installs into.</summary>
public sealed record GameLibrary(string Launcher, string Path, int Games);

/// <param name="Build">The Windows build, 22631 and so on.</param>
public sealed record WindowsFacts(
    bool? GameModeOn,
    bool? BackgroundRecordingOn,
    bool? HardwareSchedulingOn,
    bool? MemoryIntegrityOn,
    int Build);
