using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Nostos.Core.SystemCheck;

/// <summary>One drive's own health report on one day, kept to see which way it is going.</summary>
/// <param name="Drive">The model and letters, "Samsung SSD 980 (C:)": how the same drive is found again.</param>
public sealed record DriveSample(
    DateOnly Day,
    string Drive,
    int? LifeUsed,
    long? MediaErrors,
    long? Reallocated,
    long? Pending,
    bool Failing,
    int? Spare,
    int? SpareThreshold,
    long? Hours)
{
    public static string KeyOf(DriveHealth d) => d.Letters.Length > 0 ? $"{d.Name} ({d.Letters})" : d.Name;

    public static DriveSample Of(DriveHealth d, DateOnly day) => new(
        day, KeyOf(d), d.LifeUsedPercent, d.MediaErrors, d.Reallocated, d.Pending,
        d.FailurePredicted == true || d.CriticalWarning is > 0,
        d.AvailableSparePercent, d.SpareThresholdPercent, d.PowerOnHours);

    /// <summary>Sectors it could not read: pending ones, and media errors.</summary>
    public long Unreadable => (Pending ?? 0) + (MediaErrors ?? 0);

    public bool SpareLow => Spare is { } spare && SpareThreshold is { } threshold and > 0 && spare < threshold;
}

/// <summary>One battery on one day: what it holds when full, against what it held new.</summary>
public sealed record BatterySample(DateOnly Day, string Battery, long FullMwh, long DesignMwh, int? Cycles)
{
    public static string KeyOf(BatteryHealth b) => b.Name is { Length: > 0 } name ? name : "Battery";

    public static BatterySample Of(BatteryHealth b, DateOnly day)
        => new(day, KeyOf(b), b.FullChargeMilliwattHours, b.DesignMilliwattHours, b.CycleCount);

    /// <summary>Percent of what it held new, at most 100.</summary>
    public int Percent => DesignMwh <= 0 ? 0 : (int)Math.Round(100.0 * Math.Min(FullMwh, DesignMwh) / DesignMwh);
}

/// <summary>One start of Windows.</summary>
/// <param name="Kind">"full", "fast" (Fast Startup) or "resume" (from hibernation).</param>
/// <param name="ToSignInSeconds">From Windows starting to sign-in, including any wait at the sign-in screen.</param>
/// <param name="ReadySeconds">
/// From sign-in until the PC had settled: what the programs that start with Windows cost. Only
/// the watcher measures it, since it is the one thing running at sign-in.
/// </param>
/// <param name="Programs">The startup programs that were switched on at the time, when known.</param>
public sealed record BootSample(
    DateTime StartUtc,
    string Kind,
    double? FirmwareSeconds,
    double? ToSignInSeconds,
    double? ReadySeconds = null,
    IReadOnlyList<string>? Programs = null);

/// <summary>
/// What drives, batteries and starts of Windows looked like over time. Windows keeps only the
/// present for the first two and a few weeks of the last, so a trend needs a record of its own.
///
/// <para>Written by the app (when the System check or the Startup page reads) and by the
/// watcher (daily, and once at each sign-in), always through <see cref="Update"/>, which holds a
/// lock across reading and writing so neither loses the other's samples. A few kilobytes.</para>
/// </summary>
public sealed record HealthHistory(
    IReadOnlyList<DriveSample>? Drives = null,
    IReadOnlyList<BatterySample>? Batteries = null,
    IReadOnlyList<BootSample>? Boots = null)
{
    public const string FileName = "health.json";

    /// <summary>A little over a year: enough to see wear that moves a percent a season.</summary>
    public static readonly TimeSpan Keep = TimeSpan.FromDays(400);

    public const int MaxBoots = 200;

    public IReadOnlyList<DriveSample> Drives { get; init => field = value ?? []; } = Drives ?? [];
    public IReadOnlyList<BatterySample> Batteries { get; init => field = value ?? []; } = Batteries ?? [];
    public IReadOnlyList<BootSample> Boots { get; init => field = value ?? []; } = Boots ?? [];

    public static readonly HealthHistory Empty = new();

    /// <summary>Today's reading of each drive that reports its health; a second one today replaces the first.</summary>
    public HealthHistory WithDrives(DateOnly day, IEnumerable<DriveHealth> drives)
    {
        var today = drives.Where(d => d.Readable).Select(d => DriveSample.Of(d, day)).ToList();
        if (today.Count == 0)
            return this;
        var keys = today.Select(s => s.Drive).ToHashSet();
        return this with
        {
            Drives = [.. Drives.Where(s => !(s.Day == day && keys.Contains(s.Drive)) && s.Day >= day.AddDays(-(int)Keep.TotalDays))
                .Concat(today).OrderBy(s => s.Day)],
        };
    }

    public HealthHistory WithBatteries(DateOnly day, IEnumerable<BatteryHealth> batteries)
    {
        var today = batteries.Where(b => b.DesignMilliwattHours > 0 && b.FullChargeMilliwattHours > 0)
            .Select(b => BatterySample.Of(b, day)).ToList();
        if (today.Count == 0)
            return this;
        var keys = today.Select(s => s.Battery).ToHashSet();
        return this with
        {
            Batteries = [.. Batteries.Where(s => !(s.Day == day && keys.Contains(s.Battery)) && s.Day >= day.AddDays(-(int)Keep.TotalDays))
                .Concat(today).OrderBy(s => s.Day)],
        };
    }

    /// <summary>
    /// Starts read from Windows' log, merged with those already kept. A start already kept keeps
    /// what only the watcher knows (how long until the PC was ready, which programs ran).
    /// </summary>
    public HealthHistory WithBoots(IEnumerable<BootSample> boots)
    {
        var merged = Boots.ToList();
        foreach (var boot in boots)
        {
            var i = merged.FindIndex(b => Same(b.StartUtc, boot.StartUtc));
            if (i < 0)
                merged.Add(boot);
            else
                merged[i] = boot with
                {
                    ReadySeconds = boot.ReadySeconds ?? merged[i].ReadySeconds,
                    Programs = boot.Programs ?? merged[i].Programs,
                    ToSignInSeconds = boot.ToSignInSeconds ?? merged[i].ToSignInSeconds,
                    FirmwareSeconds = boot.FirmwareSeconds ?? merged[i].FirmwareSeconds,
                };
        }

        return this with { Boots = [.. merged.OrderBy(b => b.StartUtc).TakeLast(MaxBoots)] };
    }

    private static bool Same(DateTime a, DateTime b) => (a - b).Duration() < TimeSpan.FromMinutes(1);

    public IEnumerable<IGrouping<string, DriveSample>> ByDrive => Drives.GroupBy(s => s.Drive);

    public IEnumerable<IGrouping<string, BatterySample>> ByBattery => Batteries.GroupBy(s => s.Battery);

    // ------------------------------------------------------------------ file

    public static HealthHistory Read(string path)
    {
        try
        {
            return File.Exists(path)
                ? JsonSerializer.Deserialize(File.ReadAllText(path), HealthHistoryJsonContext.Default.HealthHistory) ?? Empty
                : Empty;
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException or NotSupportedException)
        {
            return Empty;
        }
    }

    /// <summary>Reads, changes and writes the file under a lock shared by the app and the watcher. Never throws.</summary>
    public static HealthHistory Update(string path, Func<HealthHistory, HealthHistory> change)
    {
        using var mutex = new Mutex(false, @"Local\NostosHealthHistory");
        var owned = false;
        try
        {
            try
            {
                owned = mutex.WaitOne(TimeSpan.FromSeconds(5));
            }
            catch (AbandonedMutexException)
            {
                owned = true;
            }

            var before = Read(path);
            var after = change(before);
            if (!ReferenceEquals(before, after))
                after.Write(path);
            return after;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            return Read(path);
        }
        finally
        {
            if (owned)
                mutex.ReleaseMutex();
        }
    }

    private void Write(string path)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            var temp = path + ".tmp";
            File.WriteAllText(temp, JsonSerializer.Serialize(this, HealthHistoryJsonContext.Default.HealthHistory));
            File.Move(temp, path, overwrite: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // Next time.
        }
    }
}

[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
    WriteIndented = false)]
[JsonSerializable(typeof(HealthHistory))]
public sealed partial class HealthHistoryJsonContext : JsonSerializerContext;

/// <summary>Which way a drive is going, from its history.</summary>
/// <param name="Days">Days between the first and last reading compared.</param>
/// <param name="LifeFrom">Rated life used at the first reading.</param>
/// <param name="LifeTo">Rated life used now.</param>
/// <param name="YearsLeft">At the rate it has been wearing, years until 100%; null when it has not measurably worn.</param>
/// <param name="NewUnreadable">Unreadable sectors that appeared over the period.</param>
/// <param name="NewReallocated">Sectors replaced with spares over the period.</param>
public sealed record DriveTrend(int Days, int? LifeFrom, int? LifeTo, double? YearsLeft, long NewUnreadable, long NewReallocated);

/// <summary>Which way a battery is going.</summary>
public sealed record BatteryTrend(int Days, int PercentFrom, int PercentTo, double? PointsPerYear);

/// <summary>Reading the history: wear rates, and whether a drive just got worse.</summary>
public static class HealthTrends
{
    /// <summary>Less history than this says nothing about a rate: one percent of wear is a step, not a trend.</summary>
    public const int MinDays = 30;

    /// <summary>The trend over everything kept for one drive, or null with less than <see cref="MinDays"/> of it.</summary>
    public static DriveTrend? Drive(IEnumerable<DriveSample> samples)
    {
        var list = samples.OrderBy(s => s.Day).ToList();
        if (list.Count < 2)
            return null;
        var (first, last) = (list[0], list[^1]);
        var days = last.Day.DayNumber - first.Day.DayNumber;
        if (days < MinDays)
            return null;

        double? years = null;
        if (first.LifeUsed is { } from && last.LifeUsed is { } to && to > from)
        {
            var perDay = (double)(to - from) / days;
            years = Math.Max(0, (100 - to) / perDay / 365.25);
        }

        return new DriveTrend(days, first.LifeUsed, last.LifeUsed, years,
            Math.Max(0, last.Unreadable - first.Unreadable),
            Math.Max(0, (last.Reallocated ?? 0) - (first.Reallocated ?? 0)));
    }

    /// <summary>
    /// What got worse between two readings of the same drive, in the order that matters most,
    /// or null when nothing did. Wear and temperature are not on the list: they move slowly, or
    /// back and forth, and are no reason to interrupt anyone.
    /// </summary>
    public static string? Worse(DriveSample before, DriveSample now)
    {
        if (now.Failing && !before.Failing)
            return "failing";
        if (now.Unreadable > before.Unreadable)
            return "damage";
        if (now.SpareLow && !before.SpareLow)
            return "spare";
        if ((now.Reallocated ?? 0) > (before.Reallocated ?? 0))
            return "reallocated";
        return null;
    }

    /// <summary>The battery's trend, or null with less than <see cref="MinDays"/> of history.</summary>
    public static BatteryTrend? Battery(IEnumerable<BatterySample> samples)
    {
        var list = samples.OrderBy(s => s.Day).ToList();
        if (list.Count < 2)
            return null;
        var (first, last) = (list[0], list[^1]);
        var days = last.Day.DayNumber - first.Day.DayNumber;
        if (days < MinDays)
            return null;
        double? perYear = first.Percent > last.Percent ? (first.Percent - last.Percent) * 365.25 / days : null;
        return new BatteryTrend(days, first.Percent, last.Percent, perYear);
    }

    /// <summary>"3.5" years, rounded the way people say it: whole years past five, halves below.</summary>
    public static string Years(double years) => years switch
    {
        >= 5 => Math.Round(years).ToString("0", CultureInfo.CurrentCulture),
        _ => (Math.Round(years * 2) / 2).ToString("0.#", CultureInfo.CurrentCulture),
    };
}
