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
    WindowsFacts? Windows = null);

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
