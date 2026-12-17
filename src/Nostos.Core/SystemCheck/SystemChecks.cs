using System.Globalization;
using System.Text.RegularExpressions;

namespace Nostos.Core.SystemCheck;

/// <summary>How a check came out. Declared worst first, which is the order the page lists them.</summary>
public enum CheckStatus
{
    /// <summary>Costing performance now, and fixable.</summary>
    Problem,

    /// <summary>A trade-off, or something worth a look; not wrong as it stands.</summary>
    Consider,

    /// <summary>Checked, and nothing to do.</summary>
    Good,

    /// <summary>Could not be read on this machine.</summary>
    Unknown,
}

public enum CheckActionKind
{
    /// <summary>Opens a page of Windows' own Settings, or a control panel, by a fixed name.</summary>
    OpenSettings,

    /// <summary>Opens a web page: a GPU maker's driver download.</summary>
    OpenWeb,

    /// <summary>Shows the matching row on the Tweaks tab, where it can be changed and undone.</summary>
    ShowTweak,

    /// <summary>Runs a measurement the page does not take on its own, because it costs time or data: the speed test.</summary>
    RunTest,

    /// <summary>Opens another page of Nostos, by its key: the one where the problem is dealt with.</summary>
    OpenPage,
}

/// <param name="LabelKey">String-table key for the button.</param>
public sealed record CheckAction(CheckActionKind Kind, string Target, string LabelKey);

/// <summary>
/// One line on the page.
///
/// Carries string-table keys and arguments rather than sentences, so the page can be re-read in
/// another language without the machine being read again.
/// </summary>
/// <param name="Id">The check, "memory.speed". Titles and explanations are keyed by it.</param>
/// <param name="Outcome">Which of the check's sentences applies, "below".</param>
/// <param name="Args">Fills that sentence: numbers, names, already in their final form. A string
/// starting with "@" is a string-table key, for a word that has to be translated.</param>
public sealed record CheckResult(
    string Id,
    CheckStatus Status,
    string Outcome,
    IReadOnlyList<object> Args,
    CheckAction? Action = null)
{
    public string TitleKey => $"check.{Id}.title";

    /// <summary>Why the check exists, the same whatever it found.</summary>
    public string WhyKey => $"check.{Id}.why";

    public string FindingKey => Outcome == SystemChecks.Unreadable ? "check.unreadable" : $"check.{Id}.{Outcome}";

    /// <summary>What to do about it. Present for most outcomes that are not Good.</summary>
    public string FixKey => $"check.{Id}.{Outcome}.fix";
}

/// <summary>
/// The rules: what the facts mean for somebody who wants a game to run well.
///
/// Every rule here is about something that is a fact of the machine, can be read without
/// guessing, and has a known effect -- a monitor left at 60 Hz, a single stick of memory, a
/// kit running below its rated speed. Nothing here is a tweak, and nothing is changed by
/// looking. Several of these cost more than every registry setting in the catalog put
/// together, and none of them can be fixed by software: a BIOS switch, a cable, a second
/// memory stick. That is the reason for a page of its own.
///
/// Pure arithmetic over <see cref="SystemFacts"/>, so each rule is tested against machines
/// that do not exist.
/// </summary>
public static partial class SystemChecks
{
    public const string Unreadable = "unreadable";

    /// <summary>The checks in the order they are listed within a status, most consequential first.</summary>
    public static readonly string[] Ids =
    [
        "display.adapter",
        "display.refresh",
        "memory.channels",
        "memory.speed",
        "memory.amount",
        "gpu.link",
        "gpu.driver",
        "power.plan",
        "windows.pagefile",
        "storage.health",
        "storage.wear",
        "backup.files",
        "battery.health",
        "battery.wear",
        "storage.free",
        "storage.games",
        "windows.gamemode",
        "windows.recording",
        "windows.hags",
    ];

    public static IReadOnlyList<CheckResult> Evaluate(SystemFacts facts, DateOnly today)
    {
        var results = new List<CheckResult>();

        results.AddRange(DisplayAdapter(facts));
        results.AddRange(Refresh(facts.Displays));
        results.Add(Channels(facts.Memory));
        results.Add(Speed(facts.Memory));
        results.Add(Amount(facts.Memory));
        results.AddRange(Link(facts.Gpus));
        results.AddRange(Driver(facts.Gpus, today));
        results.Add(Power(facts.Power));
        results.Add(PagingFile(facts.Memory));
        results.AddRange(DriveHealthChecks(facts.DriveHealth));
        results.AddRange(DriveWearChecks(facts.DriveHealth, facts.History));
        results.Add(Backup(facts.Backup, today));
        results.AddRange(BatteryChecks(facts.Batteries));
        results.AddRange(BatteryWearChecks(facts.Batteries, facts.History));
        results.Add(FreeSpace(facts.Drives));
        results.AddRange(Libraries(facts.Libraries, facts.Drives));
        results.Add(GameMode(facts.Windows));
        results.Add(Recording(facts.Windows));
        results.Add(Scheduling(facts.Windows));

        return results
            .Select((result, index) => (result, index))
            .OrderBy(x => x.result.Status)
            .ThenBy(x => x.index)
            .Select(x => x.result)
            .ToList();
    }

    private static CheckResult Unknown(string id) => new(id, CheckStatus.Unknown, Unreadable, []);

    // ------------------------------------------------------------------ drive and battery health

    private static readonly CheckAction DisksSettings =
        new(CheckActionKind.OpenSettings, "ms-settings:disksandvolumes", "check.action.disks");

    /// <summary>
    /// Each drive's own report on itself. A drive warns before it fails far more often than it
    /// fails without warning, and nobody reads the warning: Windows keeps it in a place only
    /// CrystalDiskInfo-style tools look. This is that look.
    ///
    /// Args, in order: the drive's label, life used, temperature, its letters (stable, so an open
    /// row stays open across a re-check), hours powered on, and the count the outcome is about.
    /// </summary>
    public static IEnumerable<CheckResult> DriveHealthChecks(IReadOnlyList<DriveHealth>? drives)
    {
        const string id = "storage.health";
        if (drives is null)
        {
            yield return Unknown(id);
            yield break;
        }

        foreach (var d in drives)
        {
            var label = d.Letters.Length > 0 ? $"{d.Name} ({d.Letters})" : d.Name;
            if (!d.Readable)
            {
                yield return new CheckResult(id, CheckStatus.Unknown, "nodata", [label, "", "", d.Letters, 0L, 0L]);
                continue;
            }

            var life = d.LifeUsedPercent is { } used ? $"{used}%" : "–";
            var temperature = d.TemperatureC is { } t ? $"{t} °C" : "–";
            var hours = d.PowerOnHours ?? 0;
            object[] Args(long count) => [label, life, temperature, d.Letters, hours, count];
            var hot = d.IsSsd == false ? 55 : 70;

            if (d.FailurePredicted == true || d.CriticalWarning is > 0)
                yield return new CheckResult(id, CheckStatus.Problem, "failing", Args(0), DisksSettings);
            else if (d.Pending is > 0 || (d.MediaErrors is > 0 && !d.IsNvme))
                yield return new CheckResult(id, CheckStatus.Problem, "badsectors", Args((d.Pending ?? 0) + (d.MediaErrors ?? 0)), DisksSettings);
            else if (d.AvailableSparePercent is { } spare && d.SpareThresholdPercent is { } threshold and > 0 && spare < threshold)
                yield return new CheckResult(id, CheckStatus.Problem, "spare", Args(spare), DisksSettings);
            else if (d.LifeUsedPercent is >= 100)
                yield return new CheckResult(id, CheckStatus.Problem, "wornout", Args(d.LifeUsedPercent.Value), DisksSettings);
            else if (d.LifeUsedPercent is >= 80)
                yield return new CheckResult(id, CheckStatus.Consider, "worn", Args(d.LifeUsedPercent.Value), DisksSettings);
            else if (d.Reallocated is > 0)
                yield return new CheckResult(id, CheckStatus.Consider, "reallocated", Args(d.Reallocated.Value), DisksSettings);
            else if (d.IsNvme && d.MediaErrors is > 0)
                yield return new CheckResult(id, CheckStatus.Consider, "errors", Args(d.MediaErrors.Value));
            else if (d.TemperatureC is { } c && c >= hot)
                yield return new CheckResult(id, CheckStatus.Consider, "hot", Args(c));
            else
                yield return new CheckResult(id, CheckStatus.Good, d.LifeUsedPercent is null ? "okdisk" : "ok", Args(0));
        }
    }

    /// <summary>
    /// A laptop battery against itself when new. Below about 80% the running time people notice
    /// has gone; below half it is the reason the laptop dies in a meeting. Nothing for a desktop.
    ///
    /// Args: label, percent of new, Wh now, Wh new (stable), charge cycles.
    /// </summary>
    public static IEnumerable<CheckResult> BatteryChecks(IReadOnlyList<BatteryHealth>? batteries)
    {
        const string id = "battery.health";
        foreach (var b in batteries ?? [])
        {
            if (b.DesignMilliwattHours <= 0 || b.FullChargeMilliwattHours <= 0)
            {
                yield return Unknown(id);
                continue;
            }

            var percent = (int)Math.Round(100.0 * Math.Min(b.FullChargeMilliwattHours, b.DesignMilliwattHours) / b.DesignMilliwattHours);
            object[] args = [b.Name is { Length: > 0 } name ? name : "Battery", percent,
                Math.Round(b.FullChargeMilliwattHours / 1000.0, 1), Math.Round(b.DesignMilliwattHours / 1000.0, 1), b.CycleCount ?? 0];

            yield return percent switch
            {
                < 50 => new CheckResult(id, CheckStatus.Problem, "poor", args),
                < 80 => new CheckResult(id, CheckStatus.Consider, "worn", args),
                _ => new CheckResult(id, CheckStatus.Good, "ok", args),
            };
        }
    }

    /// <summary>
    /// Which way each drive is going, from the readings kept day by day: how fast it wears, and
    /// whether damage is growing. One reading says how a drive is; only a series says whether
    /// it is getting worse, and that is what decides between "keep an eye on it" and "back it up
    /// tonight".
    ///
    /// Args: label, days compared, life used then, the drive's key (stable), life used now,
    /// years left at this rate, and the count the outcome is about.
    /// </summary>
    public static IEnumerable<CheckResult> DriveWearChecks(IReadOnlyList<DriveHealth>? drives, HealthHistory? history)
    {
        const string id = "storage.wear";
        if (drives is null || history is null)
            yield break;

        var waiting = 0;
        foreach (var d in drives.Where(d => d.Readable))
        {
            var key = DriveSample.KeyOf(d);
            var samples = history.Drives.Where(s => s.Drive == key).ToList();
            if (HealthTrends.Drive(samples) is not { } t)
            {
                var since = samples.Count > 0 ? samples.Min(s => s.Day) : (DateOnly?)null;
                var last = samples.Count > 0 ? samples.Max(s => s.Day) : since;
                waiting = Math.Max(waiting, HealthTrends.MinDays - (since is { } a && last is { } b ? b.DayNumber - a.DayNumber : 0));
                continue;
            }

            var years = t.YearsLeft is { } y ? HealthTrends.Years(y) : "";
            object[] Args(long count) => [key, t.Days, t.LifeFrom ?? 0, key, t.LifeTo ?? 0, years, count];

            if (t.NewUnreadable > 0)
                yield return new CheckResult(id, CheckStatus.Problem, "damage", Args(t.NewUnreadable), DisksSettings);
            else if (t.NewReallocated > 0)
                yield return new CheckResult(id, CheckStatus.Consider, "reallocating", Args(t.NewReallocated), DisksSettings);
            else if (t.YearsLeft is < 1)
                yield return new CheckResult(id, CheckStatus.Consider, "fast", Args(0));
            else if (t.YearsLeft is not null)
                yield return new CheckResult(id, CheckStatus.Good, "rate", Args(0));
            else
                yield return new CheckResult(id, CheckStatus.Good, t.LifeTo is null ? "clean" : "steady", Args(0));
        }

        if (waiting > 0)
            yield return new CheckResult(id, CheckStatus.Unknown, "collecting", ["", 0, 0, "", 0, "", (long)waiting]);
    }

    /// <summary>
    /// How fast a laptop battery is losing capacity. Five to ten points a year is ordinary;
    /// much faster usually means it sits at 100% on the charger, which most laptops can stop.
    ///
    /// Args: label, days compared, percent then, the battery's key (stable), percent now, points
    /// lost a year.
    /// </summary>
    public static IEnumerable<CheckResult> BatteryWearChecks(IReadOnlyList<BatteryHealth>? batteries, HealthHistory? history)
    {
        const string id = "battery.wear";
        if (batteries is null || history is null)
            yield break;

        var waiting = 0;
        foreach (var b in batteries.Where(b => b.DesignMilliwattHours > 0 && b.FullChargeMilliwattHours > 0))
        {
            var key = BatterySample.KeyOf(b);
            var samples = history.Batteries.Where(s => s.Battery == key).ToList();
            if (HealthTrends.Battery(samples) is not { } t)
            {
                var span = samples.Count > 1 ? samples.Max(s => s.Day).DayNumber - samples.Min(s => s.Day).DayNumber : 0;
                waiting = Math.Max(waiting, HealthTrends.MinDays - span);
                continue;
            }

            var perYear = t.PointsPerYear is { } p ? Math.Round(p).ToString("0", System.Globalization.CultureInfo.CurrentCulture) : "0";
            object[] args = [key, t.Days, t.PercentFrom, key, t.PercentTo, perYear];
            yield return t.PointsPerYear switch
            {
                >= FastBatteryWear => new CheckResult(id, CheckStatus.Consider, "fast", args),
                > 0 => new CheckResult(id, CheckStatus.Good, "normal", args),
                _ => new CheckResult(id, CheckStatus.Good, "steady", args),
            };
        }

        if (waiting > 0)
            yield return new CheckResult(id, CheckStatus.Unknown, "collecting", ["", 0, 0, "", 0, "", waiting]);
    }

    private static readonly CheckAction BackupSettings =
        new(CheckActionKind.OpenSettings, "ms-settings:backup", "check.action.backup");

    /// <summary>The three folders whose loss people feel, in the order they are named.</summary>
    public static readonly string[] BackupFolders = ["Desktop", "Documents", "Pictures"];

    /// <summary>File History that has not written anything for this long has stopped, usually because its drive is unplugged.</summary>
    public static readonly TimeSpan BackupStale = TimeSpan.FromDays(14);

    /// <summary>
    /// Whether anything keeps a copy of the user's own files. Every drive warning on this page
    /// ends in "back it up", and a drive can fail without warning; this is the row that says
    /// whether that advice has already been followed.
    ///
    /// Args: what backs up (names, or the folders missing), the date of the last copy, "", "backup".
    /// </summary>
    public static CheckResult Backup(BackupFacts? backup, DateOnly today)
    {
        const string id = "backup.files";
        if (backup is null)
            return Unknown(id);

        var now = today.ToDateTime(TimeOnly.MinValue, DateTimeKind.Utc);
        var fresh = backup.FileHistory && (backup.FileHistoryLastUtc is not { } last || now - last < BackupStale);
        var onedrive = BackupFolders.All(f => backup.OneDriveFolders.Contains(f, StringComparer.OrdinalIgnoreCase));
        object[] Args(string what, object? when = null) => [what, when ?? "", "", "backup"];

        if (onedrive)
            return new CheckResult(id, CheckStatus.Good, "onedrive", Args(""));
        if (fresh)
            return new CheckResult(id, CheckStatus.Good, "filehistory", Args("", backup.FileHistoryLastUtc?.ToLocalTime() ?? (object)""));
        if (backup.BackupApps.Count > 0)
            return new CheckResult(id, CheckStatus.Good, "app", Args(string.Join(", ", backup.BackupApps)));
        if (backup.OneDriveFolders.Count > 0)
            return new CheckResult(id, CheckStatus.Consider, "partial",
                Args(string.Join(", ", BackupFolders.Where(f => !backup.OneDriveFolders.Contains(f, StringComparer.OrdinalIgnoreCase)))),
                BackupSettings);
        if (backup.FileHistory)
            return new CheckResult(id, CheckStatus.Consider, "stale", Args("", backup.FileHistoryLastUtc!.Value.ToLocalTime()), BackupSettings);
        return new CheckResult(id, CheckStatus.Problem, "none", Args(""), BackupSettings);
    }

    /// <summary>Points of capacity a year past which wear is faster than age alone explains.</summary>
    public const double FastBatteryWear = 15;

    // ------------------------------------------------------------------ display

    private static readonly CheckAction DisplaySettings =
        new(CheckActionKind.OpenSettings, "ms-settings:display-advanced", "check.action.display");

    /// <summary>
    /// The monitor plugged into the motherboard while a graphics card sits unused. The single
    /// most expensive mistake on this page, and an easy one: the ports are next to each other
    /// at the back of the case.
    ///
    /// Not judged on a machine with a battery. A laptop with two GPUs drives its screen from
    /// the integrated one by design and hands frames across, so "the display is on the iGPU"
    /// is how it is meant to work there.
    /// </summary>
    private static IEnumerable<CheckResult> DisplayAdapter(SystemFacts facts)
    {
        const string id = "display.adapter";
        if (facts.Displays is not { Count: > 0 } displays)
        {
            yield return Unknown(id);
            yield break;
        }

        var basic = facts.Gpus?.FirstOrDefault(g => IsBasicDriver(g.Name));
        if (basic is not null)
        {
            yield return new CheckResult(id, CheckStatus.Problem, "basic", [], DriverPage(basic.InstanceId));
            yield break;
        }

        var primary = displays.FirstOrDefault(d => d.IsPrimary) ?? displays[0];
        var discrete = facts.Gpus?.FirstOrDefault(g => IsDiscrete(g.Name, g.InstanceId));
        var onIntegrated = IsIntegrated(primary.AdapterName, primary.AdapterDeviceId);
        var laptop = facts.Power?.HasBattery ?? false;

        if (discrete is not null && onIntegrated && !laptop)
        {
            yield return new CheckResult(id, CheckStatus.Problem, "integrated", [primary.AdapterName, discrete.Name]);
            yield break;
        }

        yield return new CheckResult(id, CheckStatus.Good, "connected", [primary.AdapterName]);
    }

    /// <summary>
    /// A display running below the fastest rate it offers at its resolution. Windows sets a new
    /// monitor to 60 Hz more often than not, and nothing ever says so.
    ///
    /// A difference of one is not a difference: 59 and 60 are the same NTSC-derived rate
    /// reported two ways.
    /// </summary>
    private static IEnumerable<CheckResult> Refresh(IReadOnlyList<DisplayFacts>? displays)
    {
        const string id = "display.refresh";
        if (displays is not { Count: > 0 })
        {
            yield return Unknown(id);
            yield break;
        }

        var several = displays.Count > 1;
        foreach (var display in displays.OrderByDescending(d => d.IsPrimary))
        {
            var which = several ? DisplayNumber(display.Name) : "";
            var resolution = $"{display.Width}×{display.Height}";

            if (display.MaxHz > display.CurrentHz + 1)
            {
                yield return new CheckResult(id, CheckStatus.Problem, several ? "low.n" : "low",
                    [display.CurrentHz, display.MaxHz, resolution, which], DisplaySettings);
            }
            else
            {
                yield return new CheckResult(id, CheckStatus.Good, several ? "max.n" : "max",
                    [display.CurrentHz, display.MaxHz, resolution, which]);
            }
        }
    }

    /// <summary>"\\.\DISPLAY2" -> "2". Windows' own number for it, the one Settings shows.</summary>
    public static string DisplayNumber(string name)
    {
        var digits = new string(name.Reverse().TakeWhile(char.IsAsciiDigit).Reverse().ToArray());
        return digits.Length > 0 ? digits : name;
    }

    // ------------------------------------------------------------------ memory

    /// <summary>
    /// One memory module, which on a desktop means one channel: half the memory bandwidth the
    /// processor was built for. The fix is a second module, and no setting changes it.
    ///
    /// Soldered LPDDR is wired across several channels whatever the module count says, so a
    /// laptop reporting one LPDDR5 "module" is not single channel.
    /// </summary>
    private static CheckResult Channels(MemoryFacts? memory)
    {
        const string id = "memory.channels";
        var modules = memory?.Modules.Where(m => m.SizeBytes > 0).ToList();
        if (modules is not { Count: > 0 })
            return Unknown(id);

        if (modules.Any(m => IsLowPower(m.Kind)))
            return new CheckResult(id, CheckStatus.Good, "soldered", [KindName(modules[0].Kind)]);

        return modules.Count == 1
            ? new CheckResult(id, CheckStatus.Problem, "single", [Gigabytes(modules[0].SizeBytes)])
            : new CheckResult(id, CheckStatus.Good, "multi", [modules.Count]);
    }

    /// <summary>
    /// Memory running below the speed it is sold at.
    ///
    /// Memory sold as DDR4-3600 starts at a standard (JEDEC) speed such as 2133 or 2666 until
    /// its profile -- XMP on Intel, EXPO or DOCP on AMD -- is switched on in the BIOS. The
    /// firmware's own "speed" field usually reports what the module is running at, not what it
    /// was sold as, so the rated speed is also read from the part number, which for most kits
    /// spells it out: TEAMGROUP-UD4-3200, F4-3600C16-8GVKC, CMK16GX4M2B3200C16.
    /// </summary>
    private static CheckResult Speed(MemoryFacts? memory)
    {
        const string id = "memory.speed";
        var modules = memory?.Modules.Where(m => m.SizeBytes > 0).ToList();
        if (modules is not { Count: > 0 })
            return Unknown(id);

        var running = modules.Select(m => m.ConfiguredMts > 0 ? m.ConfiguredMts : m.SpeedMts).Where(s => s > 0).DefaultIfEmpty(0).Min();
        if (running <= 0)
            return Unknown(id);

        var kind = modules[0].Kind;
        var kindName = KindName(kind);
        if (IsLowPower(kind))
            return new CheckResult(id, CheckStatus.Good, "rated", [running, kindName]);

        var fromPart = modules.Select(m => RatedSpeedFromPartNumber(m.PartNumber)).Max();
        var rated = Math.Max(fromPart ?? 0, modules.Max(m => m.SpeedMts));

        if (rated > running * 1.02)
            return new CheckResult(id, CheckStatus.Problem, "below", [running, rated, kindName]);

        if (fromPart is null && JedecBase(kind) is { } standard && running <= standard)
            return new CheckResult(id, CheckStatus.Consider, "standard", [running, kindName]);

        return new CheckResult(id, CheckStatus.Good, "rated", [running, kindName]);
    }

    private static CheckResult Amount(MemoryFacts? memory)
    {
        const string id = "memory.amount";
        if (memory is null)
            return Unknown(id);

        var installed = memory.Modules.Sum(m => m.SizeBytes);
        var bytes = installed > 0 ? installed : memory.TotalPhysicalBytes;
        if (bytes <= 0)
            return Unknown(id);

        var gigabytes = Gigabytes(bytes);
        return gigabytes switch
        {
            < 8 => new CheckResult(id, CheckStatus.Problem, "low", [gigabytes]),
            < 16 => new CheckResult(id, CheckStatus.Consider, "some", [gigabytes]),
            _ => new CheckResult(id, CheckStatus.Good, "enough", [gigabytes]),
        };
    }

    private static CheckResult PagingFile(MemoryFacts? memory)
    {
        const string id = "windows.pagefile";
        return memory?.HasPagingFile switch
        {
            null => Unknown(id),
            false => new CheckResult(id, CheckStatus.Problem, "off", [],
                new CheckAction(CheckActionKind.OpenSettings, "SystemPropertiesPerformance.exe", "check.action.pagefile")),
            true => new CheckResult(id, CheckStatus.Good, "on", []),
        };
    }

    /// <summary>
    /// Common rated speeds, so a number in a part number is only read as a speed when it is
    /// one. "F4-3600C16-8GVKC" has a 3600 in it; "M378A1K43CB2-CTD" has nothing that is a
    /// speed, and a capacity or a batch code must not be mistaken for one.
    /// </summary>
    private static readonly HashSet<int> KnownSpeeds =
    [
        1600, 1866, 2133, 2400, 2666, 2667, 2800, 2933, 3000, 3200, 3333, 3466, 3600, 3733, 3800,
        3866, 4000, 4133, 4266, 4400, 4600, 4800, 5000, 5200, 5600, 6000, 6200, 6400, 6600, 6800,
        7000, 7200, 7400, 7600, 7800, 8000, 8200, 8400, 8800,
    ];

    public static int? RatedSpeedFromPartNumber(string? part)
    {
        if (part is not { Length: > 0 })
            return null;

        int? best = null;
        foreach (Match match in FourDigits().Matches(part))
        {
            var value = int.Parse(match.Value, CultureInfo.InvariantCulture);
            if (KnownSpeeds.Contains(value) && value > (best ?? 0))
                best = value;
        }

        return best;
    }

    [GeneratedRegex(@"(?<!\d)\d{4}(?!\d)")]
    private static partial Regex FourDigits();

    /// <summary>The highest speed a module of this kind usually runs at without its profile.</summary>
    public static int? JedecBase(int kind) => kind switch
    {
        0x18 => 1600,   // DDR3
        0x1A => 2666,   // DDR4
        0x22 => 4800,   // DDR5
        _ => null,
    };

    public static bool IsLowPower(int kind) => kind is 0x1B or 0x1C or 0x1D or 0x1E or 0x23;

    public static string KindName(int kind) => kind switch
    {
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "",
    };

    private static int Gigabytes(long bytes) => (int)Math.Round(bytes / (1024.0 * 1024 * 1024));

    // ------------------------------------------------------------------ graphics card

    /// <summary>
    /// A card running on fewer PCI Express lanes than it has: the wrong slot (the lower one on
    /// most boards is x4), or a slot sharing lanes with an M.2 drive.
    ///
    /// The generation is reported but never judged. A card at idle drops to a lower generation
    /// to save power, and the Windows reading is taken at idle, so "3.0 of 4.0" here usually
    /// means nothing. Lanes are not dropped at idle the same way, so a missing lane is real.
    /// </summary>
    private static IEnumerable<CheckResult> Link(IReadOnlyList<GpuFacts>? gpus)
    {
        const string id = "gpu.link";
        if (gpus is null)
        {
            yield return Unknown(id);
            yield break;
        }

        foreach (var gpu in gpus.Where(g => IsDiscrete(g.Name, g.InstanceId)))
        {
            if (gpu.LinkWidth is not { } width || gpu.MaxLinkWidth is not { } max || width <= 0 || max <= 0)
                continue;

            var generation = Generation(gpu.LinkSpeed);
            var maxGeneration = Generation(gpu.MaxLinkSpeed);

            if (width < max)
                yield return new CheckResult(id, CheckStatus.Problem, "narrow", [gpu.Name, width, max]);
            else if (gpu.LinkSpeed < gpu.MaxLinkSpeed)
                yield return new CheckResult(id, CheckStatus.Good, "idle", [gpu.Name, width, generation, maxGeneration]);
            else
                yield return new CheckResult(id, CheckStatus.Good, "full", [gpu.Name, width, generation]);
        }
    }

    /// <summary>PCIe link speed code to the generation people know it by: 3 -> "3.0".</summary>
    public static string Generation(int? code) => code is >= 1 and <= 6 ? $"{code}.0" : "?";

    /// <summary>
    /// A graphics driver more than a year old. New games are tuned for in new drivers, and the
    /// "game ready" notes are real; but a working older driver is not a fault, so this is a
    /// suggestion rather than a problem.
    /// </summary>
    private static IEnumerable<CheckResult> Driver(IReadOnlyList<GpuFacts>? gpus, DateOnly today)
    {
        const string id = "gpu.driver";
        if (gpus is null)
        {
            yield return Unknown(id);
            yield break;
        }

        foreach (var gpu in gpus.Where(g => IsDiscrete(g.Name, g.InstanceId)))
        {
            if (gpu.DriverDate is not { } date)
                continue;

            var months = (today.Year - date.Year) * 12 + today.Month - date.Month;
            var dateText = date.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
            var version = gpu.DriverVersion ?? "";

            yield return months > 12
                ? new CheckResult(id, CheckStatus.Consider, "old", [gpu.Name, version, dateText, months], DriverPage(gpu.InstanceId))
                : new CheckResult(id, CheckStatus.Good, "recent", [gpu.Name, version, dateText]);
        }
    }

    /// <summary>The maker's driver download page, chosen by the PCI vendor id.</summary>
    public static CheckAction? DriverPage(string instanceId) => Vendor(instanceId) switch
    {
        "10DE" => new CheckAction(CheckActionKind.OpenWeb, "https://www.nvidia.com/en-us/drivers/", "check.action.driver"),
        "1002" => new CheckAction(CheckActionKind.OpenWeb, "https://www.amd.com/en/support/download/drivers.html", "check.action.driver"),
        "8086" => new CheckAction(CheckActionKind.OpenWeb, "https://www.intel.com/content/www/us/en/download-center/home.html", "check.action.driver"),
        _ => null,
    };

    public static string? Vendor(string deviceId)
    {
        var at = deviceId.IndexOf("VEN_", StringComparison.OrdinalIgnoreCase);
        return at >= 0 && deviceId.Length >= at + 8 ? deviceId.Substring(at + 4, 4).ToUpperInvariant() : null;
    }

    /// <summary>
    /// A graphics card rather than graphics built into the processor.
    ///
    /// Every NVIDIA adapter is one. An AMD adapter is integrated when it is named the way the
    /// Ryzen ones are -- "AMD Radeon(TM) Graphics", "Radeon Vega 8 Graphics" -- and a card
    /// otherwise. An Intel adapter is a card only when it is an Arc with a model number: the
    /// Core Ultra processors' own graphics are also called Arc, without one.
    /// </summary>
    public static bool IsDiscrete(string name, string deviceId) => Vendor(deviceId) switch
    {
        "10DE" => !IsBasicDriver(name),
        "1002" => !IsBasicDriver(name) && !AmdIntegrated().IsMatch(name),
        "8086" => IntelCard().IsMatch(name),
        _ => false,
    };

    public static bool IsIntegrated(string name, string deviceId) => Vendor(deviceId) switch
    {
        "8086" => !IntelCard().IsMatch(name),
        "1002" => AmdIntegrated().IsMatch(name),
        _ => false,
    };

    public static bool IsBasicDriver(string name)
        => name.Contains("Basic Display", StringComparison.OrdinalIgnoreCase)
           || name.Contains("Basic Render", StringComparison.OrdinalIgnoreCase);

    [GeneratedRegex(@"Radeon(\(TM\))? Graphics|Radeon\(TM\) \d{3}M|Vega \d+ Graphics|Radeon Vega", RegexOptions.IgnoreCase)]
    private static partial Regex AmdIntegrated();

    [GeneratedRegex(@"Arc(\(TM\))? [AB]\d{3}", RegexOptions.IgnoreCase)]
    private static partial Regex IntelCard();

    // ------------------------------------------------------------------ power

    private static CheckResult Power(PowerFacts? power)
    {
        const string id = "power.plan";
        if (power is null)
            return Unknown(id);

        var settings = new CheckAction(CheckActionKind.OpenSettings, "ms-settings:powersleep", "check.action.power");

        if (power.ActiveScheme == PowerSaver)
            return new CheckResult(id, CheckStatus.Problem, "saver", [power.SchemeName], settings);

        if (power.OnBattery)
            return new CheckResult(id, CheckStatus.Consider, "battery", [power.SchemeName], settings);

        return new CheckResult(id, CheckStatus.Good, "plan", [power.SchemeName]);
    }

    private static readonly Guid PowerSaver = new("a1841308-3541-4fab-bc81-f71556f20b4a");

    // ------------------------------------------------------------------ storage

    /// <summary>
    /// The Windows drive nearly full. Windows needs room to update, the paging file grows into
    /// it, and shader caches -- which a game builds the first time it runs and every time the
    /// driver changes -- live on it.
    ///
    /// Judged in gigabytes, not as a percentage: "keep 10% free" is advice from small drives,
    /// and 9% of a 2 TB drive is 180 GB. A large game's update can want tens of gigabytes of
    /// room to unpack into, which is where the second threshold comes from.
    /// </summary>
    private static CheckResult FreeSpace(IReadOnlyList<DriveFacts>? drives)
    {
        const string id = "storage.free";
        var system = drives?.FirstOrDefault(d => d.IsSystem);
        if (system is null || system.TotalBytes <= 0)
            return Unknown(id);

        var free = Gigabytes(system.FreeBytes);
        var percent = (int)Math.Round(100.0 * system.FreeBytes / system.TotalBytes);
        var storage = new CheckAction(CheckActionKind.OpenSettings, "ms-settings:storagesense", "check.action.storage");
        const long gigabyte = 1024L * 1024 * 1024;

        if (system.FreeBytes < 20 * gigabyte)
            return new CheckResult(id, CheckStatus.Problem, "low", [free, percent, system.Root], storage);

        if (system.FreeBytes < 50 * gigabyte || percent < 5)
            return new CheckResult(id, CheckStatus.Consider, "tight", [free, percent, system.Root], storage);

        return new CheckResult(id, CheckStatus.Good, "ok", [free, percent, system.Root]);
    }

    /// <summary>
    /// A game library on a hard disk. Loading screens are the obvious cost; the less obvious one
    /// is the stutter in games that stream their world from disk as you move through it, which
    /// many are now designed around an SSD for.
    /// </summary>
    private static IEnumerable<CheckResult> Libraries(IReadOnlyList<GameLibrary>? libraries, IReadOnlyList<DriveFacts>? drives)
    {
        const string id = "storage.games";
        if (libraries is null || drives is null)
        {
            yield return Unknown(id);
            yield break;
        }

        var withGames = libraries.Where(l => l.Games > 0).ToList();
        if (withGames.Count == 0)
            yield break;

        var onDisk = withGames
            .Select(l => (library: l, drive: drives.FirstOrDefault(d =>
                l.Path.StartsWith(d.Root, StringComparison.OrdinalIgnoreCase))))
            .ToList();

        var slow = onDisk.Where(x => x.drive?.IsHardDisk == true).Select(x => x.library).ToList();
        if (slow.Count > 0)
        {
            var list = string.Join(", ", slow.Select(l => $"{l.Path} ({l.Launcher}, {l.Games})"));
            yield return new CheckResult(id, CheckStatus.Consider, "hdd", [list, slow.Sum(l => l.Games)]);
            yield break;
        }

        if (onDisk.All(x => x.drive?.IsHardDisk is null))
        {
            yield return Unknown(id);
            yield break;
        }

        yield return new CheckResult(id, CheckStatus.Good, "ssd", [withGames.Count, withGames.Sum(l => l.Games)]);
    }

    // ------------------------------------------------------------------ Windows settings

    private static CheckResult GameMode(WindowsFacts? windows)
    {
        const string id = "windows.gamemode";
        return windows?.GameModeOn switch
        {
            null => Unknown(id),
            false => new CheckResult(id, CheckStatus.Consider, "off", [],
                new CheckAction(CheckActionKind.ShowTweak, "shell.game-mode", "check.action.tweak")),
            true => new CheckResult(id, CheckStatus.Good, "on", []),
        };
    }

    /// <summary>
    /// Background recording: the Xbox Game Bar keeping the last few minutes of every game, all
    /// the time, on the GPU's video encoder and the disk. Worth having if you use it.
    /// </summary>
    private static CheckResult Recording(WindowsFacts? windows)
    {
        const string id = "windows.recording";
        return windows?.BackgroundRecordingOn switch
        {
            null => Unknown(id),
            true => new CheckResult(id, CheckStatus.Consider, "on", [],
                new CheckAction(CheckActionKind.ShowTweak, "gamedvr.user-capture-off", "check.action.tweak")),
            false => new CheckResult(id, CheckStatus.Good, "off", []),
        };
    }

    private static CheckResult Scheduling(WindowsFacts? windows)
    {
        const string id = "windows.hags";
        if (windows is null)
            return Unknown(id);

        return windows.HardwareSchedulingOn switch
        {
            null => new CheckResult(id, CheckStatus.Unknown, "unset", [],
                new CheckAction(CheckActionKind.OpenSettings, "ms-settings:display-advancedgraphics", "check.action.graphics")),
            false => new CheckResult(id, CheckStatus.Consider, "off", [],
                new CheckAction(CheckActionKind.ShowTweak, "graphics.hags", "check.action.tweak")),
            true => new CheckResult(id, CheckStatus.Good, "on", []),
        };
    }

    /// <summary>
    /// Every target an action may open. A result carries its target as data, and only these are
    /// ever started: the page cannot be talked into launching anything else.
    /// </summary>
    public static readonly IReadOnlySet<string> AllowedSettings = new HashSet<string>(StringComparer.Ordinal)
    {
        "ms-settings:display-advanced",
        "ms-settings:display-advancedgraphics",
        "ms-settings:powersleep",
        "ms-settings:storagesense",
        "ms-settings:backup",
        "ms-settings:disksandvolumes",
        "ms-settings:privacy-webcam",
        "ms-settings:privacy-microphone",
        "ms-settings:privacy-location",
        "ms-settings:privacy",
        "windowsdefender://coreisolation",
        "windowsdefender://network",
        "windowsdefender://threat",
        "UserAccountControlSettings.exe",
        "SystemPropertiesPerformance.exe",
    };
}
