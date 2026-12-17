using System.Text.Json;
using System.Text.Json.Serialization;

namespace Nostos.Core.Watch;

/// <summary>
/// Something that went wrong on this PC, found by the background watcher or in Windows' own
/// event log.
///
/// Carries a kind and arguments rather than sentences, like a check result, so it is written in
/// one language by a process with no string table and read in another.
/// </summary>
/// <param name="Kind">See <see cref="ProblemKinds"/>.</param>
/// <param name="EndUtc">When it stopped; null while it is still going on.</param>
/// <param name="Args">Fills the sentence for the kind: names, figures, already formatted.</param>
/// <param name="Count">How many times it happened, for kinds that are grouped (crashes per app per day).</param>
public sealed record Problem(string Kind, DateTime StartUtc, DateTime? EndUtc, IReadOnlyList<string> Args, int Count = 1)
{
    public IReadOnlyList<string> Args { get; init => field = value ?? []; } = Args ?? [];

    public string Arg(int index) => index < Args.Count ? Args[index] : "";

    public bool IsOpen => EndUtc is null;
}

public static class ProblemKinds
{
    // Recorded by the watcher: nothing in Windows keeps these.
    public const string NetOutage = "net.outage";
    public const string NetLoss = "net.loss";
    public const string NetLag = "net.lag";
    public const string NetDns = "net.dns";
    public const string DiskLow = "disk.low";
    public const string MemoryHigh = "memory.high";

    /// <summary>A drive's own health report got worse since its last reading: failing, new unreadable sectors, spares running out.</summary>
    public const string DriveWorse = "drive.worse";

    /// <summary>The weekly checkup found this much space to free. Replaced by the next checkup.</summary>
    public const string SpaceFound = "space.found";

    // Read from Windows' event log when the app opens: Windows keeps these itself.
    public const string AppCrash = "app.crash";
    public const string BlueScreen = "system.bluescreen";
    public const string Shutdown = "system.shutdown";
    public const string GpuReset = "gpu.reset";
    public const string DiskErrors = "disk.errors";
    public const string UpdateFailed = "update.failed";

    public static readonly string[] All =
    [
        NetOutage, NetLoss, NetLag, NetDns, DiskLow, MemoryHigh, DriveWorse, SpaceFound,
        AppCrash, BlueScreen, Shutdown, GpuReset, DiskErrors, UpdateFailed,
    ];

    public static bool IsNetwork(string kind) => kind.StartsWith("net.", StringComparison.Ordinal);
}

/// <summary>Where along the way to the internet the connection broke.</summary>
public enum NetLayer
{
    /// <summary>No network adapter is connected: the cable or the Wi-Fi.</summary>
    Adapter,

    /// <summary>Connected, but the router gave no address.</summary>
    Address,

    /// <summary>An address, but the router does not answer.</summary>
    Router,

    /// <summary>The router answers, the internet does not.</summary>
    Internet,

    /// <summary>The internet answers, names do not resolve.</summary>
    Dns,
}

/// <summary>
/// The watcher's file: what it has seen, and when it last looked. Written by the watcher alone,
/// whole and atomically; the app only reads it.
/// </summary>
/// <param name="LastSampleUtc">The last time the watcher measured anything: how the app knows it is alive.</param>
public sealed record WatchLog(DateTime? LastSampleUtc, IReadOnlyList<Problem> Problems)
{
    public IReadOnlyList<Problem> Problems { get; init => field = value ?? []; } = Problems ?? [];

    /// <summary>The latest readings, rewritten on every look, for the Watcher tab's figures.</summary>
    public WatchNow? Now { get; init; }

    /// <summary>What the watcher did on its own, and whether it helped.</summary>
    public IReadOnlyList<WatchFix> Fixes { get; init => field = value ?? []; } = [];

    /// <summary>The connection, day by day, for the weekly summary.</summary>
    public IReadOnlyList<WatchDay> Days { get; init => field = value ?? []; } = [];

    /// <summary>When the weekly checkup last ran.</summary>
    public DateTime? LastCheckupUtc { get; init; }

    public const int MaxFixes = 100;

    public static readonly WatchLog Empty = new(null, []);

    /// <summary>How long problems are kept: long enough to notice a pattern, short enough to stay small.</summary>
    public static readonly TimeSpan Keep = TimeSpan.FromDays(30);

    public const int MaxProblems = 300;

    public static WatchLog Read(string path)
    {
        try
        {
            return File.Exists(path)
                ? JsonSerializer.Deserialize(File.ReadAllText(path), WatchJsonContext.Default.WatchLog) ?? Empty
                : Empty;
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException)
        {
            return Empty;
        }
    }

    /// <summary>Writes the whole file through a temporary one, so a reader never sees half of it.</summary>
    public bool Write(string path)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            var temp = path + ".tmp";
            File.WriteAllText(temp, JsonSerializer.Serialize(this, WatchJsonContext.Default.WatchLog));
            File.Move(temp, path, overwrite: true);
            return true;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    /// <summary>Old problems dropped, the newest kept.</summary>
    public WatchLog Trimmed(DateTime nowUtc) => this with
    {
        Problems = [.. Problems.Where(p => p.IsOpen || p.EndUtc >= nowUtc - Keep).TakeLast(MaxProblems)],
        Fixes = [.. Fixes.Where(f => f.Utc >= nowUtc - Keep).TakeLast(MaxFixes)],
    };
}

[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
    WriteIndented = false)]
[JsonSerializable(typeof(WatchLog))]
public sealed partial class WatchJsonContext : JsonSerializerContext;

/// <summary>
/// What the watcher measured on its last look: the figures the Watcher tab shows while it runs.
/// Numbers only, so the app words them in its own language.
/// </summary>
/// <param name="Utc">When the look was taken.</param>
/// <param name="Down">The layer that failed, lower case ("router"), or null when the internet answered.</param>
/// <param name="PingMs">The median answer from the internet, or null when nothing answered.</param>
/// <param name="NormalMs">What is normal for this line, once the watcher has learned it.</param>
/// <param name="LossPercent">Pings lost over the last ten looks.</param>
/// <param name="MemoryPercent">How full memory is.</param>
/// <param name="Drive">The drive Windows is on, "C:".</param>
/// <param name="Pings">The last hour, one entry a look, oldest first; null where nothing answered.</param>
public sealed record WatchNow(
    DateTime Utc,
    string? Down,
    double? PingMs,
    double? NormalMs,
    double? LossPercent,
    int MemoryPercent,
    string Drive,
    double FreeGb,
    double TotalGb,
    IReadOnlyList<double?> Pings)
{
    public IReadOnlyList<double?> Pings { get; init => field = value ?? []; } = Pings ?? [];

    /// <summary>How many looks the ping history keeps: an hour, at one a minute.</summary>
    public const int History = 60;
}

/// <summary>One look at the network, as the watcher takes it once a minute.</summary>
/// <param name="Down">The first layer that failed, or null when the internet answered.</param>
/// <param name="Sent">Pings sent to the internet in this look.</param>
/// <param name="Received">Of those, answered.</param>
/// <param name="MedianMs">The median of the answers.</param>
/// <param name="Adapter">The connection's name, "Ethernet" or "Wi-Fi".</param>
/// <param name="WifiSignal">On Wi-Fi: the signal, 0 to 100 as Windows shows it. Null on a cable.</param>
/// <param name="WifiChannel">On Wi-Fi: the channel, which says the band (1 to 14 is 2.4 GHz).</param>
public sealed record NetSample(DateTime Utc, NetLayer? Down, int Sent, int Received, double? MedianMs, string Adapter = "",
    int? WifiSignal = null, int? WifiChannel = null)
{
    /// <summary>"2.4" or "5" (5 or 6 GHz), or null on a cable.</summary>
    public string? Band => WifiChannel is { } c ? c <= 14 ? "2.4" : "5" : null;

    /// <summary>The Wi-Fi signal and band, appended to a network problem's details so a pattern can be seen later.</summary>
    public string[] Wifi => WifiSignal is { } signal
        ? [signal.ToString(System.Globalization.CultureInfo.InvariantCulture), Band ?? ""]
        : [];
}

/// <summary>
/// Turns what the watcher measures into problems: when one starts, when it ends, how bad it got.
///
/// Pure, so every rule is tested against measurements that never happened. The thresholds are
/// set so that a healthy line produces nothing: a single lost ping is not a problem, a lag
/// spike of one minute is not a problem, and nothing is reported in the first minutes after
/// the watcher starts, while it learns what normal is for this line.
/// </summary>
public sealed class WatchRules
{
    /// <summary>Packet loss over the last ten looks (thirty pings) that counts.</summary>
    public const double LossOpenPercent = 10;
    public const double LossClosePercent = 3;
    private const int LossWindow = 10;

    /// <summary>Lag: the median this far above normal, three looks in a row.</summary>
    private const int LagStreak = 3;
    private const int BaselineMin = 10;
    private const int BaselineMax = 60;

    /// <summary>
    /// Disk: under this much free on the system drive. The same line the System check draws, so
    /// the two pages never disagree; a size rather than a share, because Windows needs the same
    /// room for updates whether the drive is 250 GB or 4 TB.
    /// </summary>
    public const double DiskLowGb = 20;

    /// <summary>Memory: this full, three looks in a row. Below it Windows copes without stutter.</summary>
    public const int MemoryHighPercent = 95;
    public const int MemoryClearPercent = 88;

    private readonly List<Problem> _problems;
    private readonly Queue<(int Sent, int Received)> _loss = new();
    private readonly List<double> _baseline = [];
    private int _lagStreak;
    private int _memoryStreak;

    public WatchRules(IEnumerable<Problem> problems, DateTime nowUtc)
    {
        // Anything left open by a watcher that stopped (the PC shut down, the watcher was
        // updated) is closed: whether it went on is not known, and claiming it did would be
        // inventing an outage.
        // A drive's damage is the exception: it does not undo itself when the PC restarts.
        _problems = [.. problems.Select(p => p.IsOpen && p.Kind is not (ProblemKinds.DriveWorse or ProblemKinds.SpaceFound)
            ? p with { EndUtc = nowUtc }
            : p)];
    }

    public IReadOnlyList<Problem> Problems => _problems;

    /// <summary>Pings lost over the last ten looks; null before the first.</summary>
    public double? LossPercent
    {
        get
        {
            var sent = _loss.Sum(l => l.Sent);
            return sent == 0 ? null : (sent - _loss.Sum(l => l.Received)) * 100.0 / sent;
        }
    }

    /// <summary>The usual answer time for this line, once ten calm looks have taught it.</summary>
    public double? NormalMs => _baseline.Count < BaselineMin ? null : _baseline.Order().ElementAt(_baseline.Count / 2);

    private int OpenIndex(string kind) => _problems.FindLastIndex(p => p.Kind == kind && p.IsOpen);

    private bool Open(string kind, DateTime at, IReadOnlyList<string> args)
    {
        if (OpenIndex(kind) >= 0)
            return false;
        _problems.Add(new Problem(kind, at, null, args));
        return true;
    }

    private bool Close(string kind, DateTime at)
    {
        var i = OpenIndex(kind);
        if (i < 0)
            return false;
        _problems[i] = _problems[i] with { EndUtc = at };
        return true;
    }

    private bool Update(string kind, Func<Problem, Problem> change)
    {
        var i = OpenIndex(kind);
        if (i < 0)
            return false;
        var updated = change(_problems[i]);
        if (updated == _problems[i] || updated.Args.SequenceEqual(_problems[i].Args))
            return false;
        _problems[i] = updated;
        return true;
    }

    private static string Number(double value) => Math.Round(value).ToString(System.Globalization.CultureInfo.InvariantCulture);

    /// <summary>Takes one look at the network. True when the problem list changed.</summary>
    public bool Observe(NetSample s)
    {
        var changed = false;

        // A connection that is down: one outage for as long as it lasts, named by where it broke.
        if (s.Down is { } layer and not NetLayer.Dns)
        {
            changed |= Open(ProblemKinds.NetOutage, s.Utc, [layer.ToString().ToLowerInvariant(), s.Adapter, .. s.Wifi]);
            changed |= Close(ProblemKinds.NetDns, s.Utc);
            _lagStreak = 0;
            return changed;
        }

        changed |= Close(ProblemKinds.NetOutage, s.Utc);

        changed |= s.Down == NetLayer.Dns
            ? Open(ProblemKinds.NetDns, s.Utc, [s.Adapter])
            : Close(ProblemKinds.NetDns, s.Utc);

        // Packet loss, over a window, so one lost ping never counts.
        if (s.Sent > 0)
        {
            _loss.Enqueue((s.Sent, s.Received));
            while (_loss.Count > LossWindow)
                _loss.Dequeue();

            var sent = _loss.Sum(l => l.Sent);
            var lost = sent - _loss.Sum(l => l.Received);
            var percent = sent == 0 ? 0 : lost * 100.0 / sent;

            if (sent >= 15 && percent >= LossOpenPercent)
            {
                changed |= Open(ProblemKinds.NetLoss, s.Utc, [Number(percent), .. s.Wifi]);
                changed |= Update(ProblemKinds.NetLoss, p =>
                    double.TryParse(p.Arg(0), System.Globalization.CultureInfo.InvariantCulture, out var worst) && worst >= percent
                        ? p
                        : p with { Args = [Number(percent), .. p.Args.Skip(1)] });
            }
            else if (percent < LossClosePercent)
            {
                changed |= Close(ProblemKinds.NetLoss, s.Utc);
            }
        }

        // Lag: well above what is normal for this line, for several minutes.
        if (s.MedianMs is { } ms)
        {
            if (_baseline.Count >= BaselineMin)
            {
                var sorted = _baseline.Order().ToList();
                var normal = sorted[sorted.Count / 2];

                if (ms > normal * 2 + 30)
                {
                    _lagStreak++;
                    if (_lagStreak >= LagStreak)
                    {
                        changed |= Open(ProblemKinds.NetLag, s.Utc, [Number(ms), Number(normal), .. s.Wifi]);
                        changed |= Update(ProblemKinds.NetLag, p =>
                            double.TryParse(p.Arg(0), System.Globalization.CultureInfo.InvariantCulture, out var worst) && worst >= ms
                                ? p
                                : p with { Args = [Number(ms), .. p.Args.Skip(1)] });
                    }
                }
                else
                {
                    _lagStreak = 0;
                    if (ms <= normal * 1.5 + 15)
                        changed |= Close(ProblemKinds.NetLag, s.Utc);
                }
            }

            // Only calm looks teach what normal is, so a long spell of lag does not become normal.
            if (_lagStreak == 0)
            {
                _baseline.Add(ms);
                if (_baseline.Count > BaselineMax)
                    _baseline.RemoveAt(0);
            }
        }

        return changed;
    }

    /// <summary>Free space on the system drive. True when the problem list changed.</summary>
    public bool ObserveDisk(DateTime at, string drive, double freeGb, double totalGb)
    {
        if (totalGb <= 0)
            return false;

        if (freeGb < DiskLowGb)
        {
            var changed = Open(ProblemKinds.DiskLow, at, [drive, freeGb.ToString("0.#", System.Globalization.CultureInfo.InvariantCulture)]);
            return changed | Update(ProblemKinds.DiskLow, p =>
                double.TryParse(p.Arg(1), System.Globalization.CultureInfo.InvariantCulture, out var least) && least <= freeGb
                    ? p
                    : p with { Args = [drive, freeGb.ToString("0.#", System.Globalization.CultureInfo.InvariantCulture)] });
        }

        // A little room above the line, so a drive hovering at it does not open and close all day.
        return freeGb > DiskLowGb + 5 && Close(ProblemKinds.DiskLow, at);
    }

    /// <summary>Space to free that is worth a row on the Watcher tab; less is not worth anyone's attention.</summary>
    public const double CheckupGb = 10;

    /// <summary>
    /// The weekly checkup's finding: caches and temporary files the Cleanup page would empty, and
    /// the Storage page's leftovers. Replaces the last checkup's row; none when it is under
    /// <see cref="CheckupGb"/>.
    /// </summary>
    public void ObserveCheckup(DateTime at, double safeGb, double leftoverGb)
    {
        _problems.RemoveAll(p => p.Kind == ProblemKinds.SpaceFound);
        var total = safeGb + leftoverGb;
        if (total < CheckupGb)
            return;
        string N(double gb) => gb.ToString("0.#", System.Globalization.CultureInfo.InvariantCulture);
        _problems.Add(new Problem(ProblemKinds.SpaceFound, at, null, [N(total), N(safeGb), N(leftoverGb)]));
    }

    /// <summary>How long a drive's report of new damage stays open: long enough for the alert to find a quiet moment.</summary>
    public static readonly TimeSpan DriveWorseOpen = TimeSpan.FromDays(3);

    /// <summary>
    /// Each drive's reading now against its last kept one. Anything worse opens a problem of its
    /// own (one per drive and reason); older ones close after <see cref="DriveWorseOpen"/>. True
    /// when the problem list changed.
    /// </summary>
    public bool ObserveDrives(DateTime at, IEnumerable<(SystemCheck.DriveSample Before, SystemCheck.DriveSample Now)> readings)
    {
        var changed = false;
        for (var i = 0; i < _problems.Count; i++)
        {
            if (_problems[i] is { Kind: ProblemKinds.DriveWorse, IsOpen: true } old && at - old.StartUtc >= DriveWorseOpen)
            {
                _problems[i] = old with { EndUtc = at };
                changed = true;
            }
        }

        foreach (var (before, now) in readings)
        {
            if (SystemCheck.HealthTrends.Worse(before, now) is not { } reason)
                continue;
            if (_problems.Any(p => p is { Kind: ProblemKinds.DriveWorse, IsOpen: true } && p.Arg(0) == now.Drive && p.Arg(1) == reason))
                continue;

            var count = reason switch
            {
                "damage" => now.Unreadable - before.Unreadable,
                "reallocated" => (now.Reallocated ?? 0) - (before.Reallocated ?? 0),
                _ => 0,
            };
            _problems.Add(new Problem(ProblemKinds.DriveWorse, at, null,
                [now.Drive, reason, count.ToString(System.Globalization.CultureInfo.InvariantCulture)]));
            changed = true;
        }

        return changed;
    }

    /// <summary>
    /// How full memory is, and which program holds the most, asked only when it matters. True
    /// when the problem list changed.
    /// </summary>
    public bool ObserveMemory(DateTime at, int loadPercent, Func<string> biggestProgram)
    {
        if (loadPercent >= MemoryHighPercent)
        {
            _memoryStreak++;
            return _memoryStreak >= LagStreak
                   && Open(ProblemKinds.MemoryHigh, at, [loadPercent.ToString(System.Globalization.CultureInfo.InvariantCulture), biggestProgram()]);
        }

        _memoryStreak = 0;
        return loadPercent < MemoryClearPercent && Close(ProblemKinds.MemoryHigh, at);
    }
}
