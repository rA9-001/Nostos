using Nostos.Core.Watch;

namespace Nostos.Core.SystemCheck;

/// <summary>Whether the background watcher is looking.</summary>
public enum WatchStatus
{
    /// <summary>Installed: running, and set to start with Windows.</summary>
    On,

    /// <summary>Not installed. Nothing runs in the background until the user installs it.</summary>
    Off,

    /// <summary>Installed, but not running right now.</summary>
    Stopped,

    /// <summary>This build has no watcher (the one-file download).</summary>
    Unavailable,
}

/// <summary>What the last connection repair found and did.</summary>
/// <param name="Found">The layer that was broken when it started; null when the connection worked.</param>
/// <param name="Steps">The steps taken, by name, in order, each with whether it worked.</param>
/// <param name="Fixed">The connection works now.</param>
/// <param name="NeedsAdministrator">A step was refused for want of administrator rights.</param>
public sealed record RepairReport(NetLayer? Found, IReadOnlyList<(string Step, bool Ok)> Steps, bool Fixed, bool NeedsAdministrator = false);

/// <summary>What the Watcher tab shows.</summary>
/// <param name="WatchingSinceUtc">The watcher's last look.</param>
/// <param name="Now">The watcher's latest readings, for the figures above the list.</param>
/// <param name="Fixes">What the watcher fixed, or tried to, on its own.</param>
/// <param name="Days">The connection day by day, for the weekly summary.</param>
public sealed record ProblemFacts(
    IReadOnlyList<Problem> Problems,
    WatchStatus Watch,
    DateTime? WatchingSinceUtc = null,
    RepairReport? LastRepair = null,
    WatchNow? Now = null,
    IReadOnlyList<WatchFix>? Fixes = null,
    IReadOnlyList<WatchDay>? Days = null)
{
    public IReadOnlyList<WatchFix> Fixes { get; init => field = value ?? []; } = Fixes ?? [];
    public IReadOnlyList<WatchDay> Days { get; init => field = value ?? []; } = Days ?? [];
}

/// <summary>
/// The rules behind the Watcher tab's list: each thing that went wrong becomes a row, newest first,
/// with what it means and the one action that helps.
///
/// Two sources feed it. The watcher, for what Windows keeps no record of (the internet dropping
/// out, packet loss, lag, a drive filling up, memory running out). And Windows' own event log,
/// for what it does record (crashes, blue screens, shutdowns, driver resets, disk errors,
/// failed updates). Neither changes anything.
/// </summary>
public static class ProblemChecks
{
    /// <summary>How far back the page reaches.</summary>
    public static readonly TimeSpan Window = TimeSpan.FromDays(14);

    /// <summary>The pages a problem can send the reader to. The window maps them to tabs.</summary>
    public static class Pages
    {
        public const string Cleanup = "cleanup";
        public const string Check = "check";
        public const string Startup = "startup";
        public const string Updates = "updates";
        public const string Network = "network";
    }

    /// <summary>
    /// The list under the watcher's panel. Whether the watcher is installed is the panel's
    /// business; here it only changes what "nothing found" means.
    /// </summary>
    public static IReadOnlyList<CheckResult> Evaluate(SystemFacts facts, DateOnly today)
    {
        if (facts.Problems is not { } p)
            return [new CheckResult("problem.none", CheckStatus.Unknown, SystemChecks.Unreadable, [])];

        var since = today.ToDateTime(TimeOnly.MinValue, DateTimeKind.Local).ToUniversalTime() - Window + TimeSpan.FromDays(1);
        var recent = p.Problems
            .Where(x => x.IsOpen || (x.EndUtc ?? x.StartUtc) >= since)
            .OrderByDescending(x => x.StartUtc)
            .ToList();

        var rows = new List<CheckResult>();

        if (p.LastRepair is { } repair)
            rows.Add(Repair(repair));

        // What the watcher did on its own, newest first, above the problems it was about.
        foreach (var fix in p.Fixes.Where(f => f.Utc >= since).OrderByDescending(f => f.Utc).Take(MaxFixRows))
            rows.Add(Fix(fix));

        // A cause several crashes share, above the crashes themselves.
        rows.AddRange(Patterns(recent));

        // The repair button goes on the newest network problem only: one connection, one repair.
        var repairOffered = false;
        foreach (var problem in recent)
        {
            var offerRepair = !repairOffered && ProblemKinds.IsNetwork(problem.Kind);
            repairOffered |= offerRepair;
            rows.Add(Row(problem, offerRepair));
        }

        // Without the watcher, only what Windows records was looked at, and the sentence says so.
        if (recent.Count == 0)
            rows.Add(new CheckResult("problem.none", CheckStatus.Good, p.Watch == WatchStatus.On ? "ok" : "windows",
                [(int)Window.TotalDays]));

        return rows;
    }

    /// <summary>How many of the watcher's own fixes the list shows; the rest are in its log.</summary>
    public const int MaxFixRows = 5;

    /// <summary>
    /// One fix the watcher made, or tried. Args: when, the step in the reader's words, the
    /// problem's title, the room it made (cleaning only).
    /// </summary>
    private static CheckResult Fix(WatchFix f)
    {
        object[] args =
        [
            f.Utc.ToLocalTime(),
            "@problem.step." + f.Step,
            "@check.problem." + f.Problem + ".title",
            f.FreedGb.ToString("0.#", System.Globalization.CultureInfo.CurrentCulture),
        ];

        if (f.NeedsService)
            return new CheckResult("problem.autofix", CheckStatus.Consider, "service", args);
        if (!f.Ok)
            return new CheckResult("problem.autofix", CheckStatus.Consider, "failed", args);
        if (FixSteps.IsCleaning(f.Step))
            return new CheckResult("problem.autofix", f.Helped ? CheckStatus.Good : CheckStatus.Consider,
                f.Helped ? "cleaned" : "cleaned.notenough", args);
        return new CheckResult("problem.autofix", f.Helped ? CheckStatus.Good : CheckStatus.Consider,
            f.Helped ? "fixed" : "tried", args);
    }

    /// <summary>"2 h 5 min", "4 min", "40 s": how long it lasted, in units every language here shares.</summary>
    public static string Duration(TimeSpan span) => span.TotalSeconds switch
    {
        < 60 => $"{Math.Max(1, (int)span.TotalSeconds)} s",
        < 3600 => $"{(int)span.TotalMinutes} min",
        _ => span.Minutes == 0 ? $"{(int)span.TotalHours} h" : $"{(int)span.TotalHours} h {span.Minutes} min",
    };

    private static CheckAction Page(string page, string label) => new(CheckActionKind.OpenPage, page, label);

    /// <summary>
    /// One problem. Args: when it started (local time), how long it lasted ("" when it is a moment
    /// or still going on), then the kind's own details.
    /// </summary>
    private static CheckResult Row(Problem p, bool offerRepair)
    {
        var id = "problem." + p.Kind;
        var started = p.StartUtc.ToLocalTime();
        var lasted = p.EndUtc is { } end && end > p.StartUtc ? Duration(end - p.StartUtc) : "";
        object[] Args(params object[] details) => [started, lasted, .. details];

        var repair = offerRepair ? new CheckAction(CheckActionKind.RunTest, "repair", "check.action.repair") : null;

        return p.Kind switch
        {
            ProblemKinds.NetOutage => new CheckResult(id, p.IsOpen ? CheckStatus.Problem : CheckStatus.Consider,
                p.IsOpen ? "now." + p.Arg(0) : p.Arg(0), Args(p.Arg(1)), repair),
            ProblemKinds.NetLoss => new CheckResult(id, CheckStatus.Consider, p.IsOpen ? "now" : "past", Args(p.Arg(0)), repair),
            ProblemKinds.NetLag => new CheckResult(id, CheckStatus.Consider, p.IsOpen ? "now" : "past", Args(p.Arg(0), p.Arg(1)), repair),
            ProblemKinds.NetDns => new CheckResult(id, p.IsOpen ? CheckStatus.Problem : CheckStatus.Consider,
                p.IsOpen ? "now" : "past", Args(p.Arg(0)), repair),
            ProblemKinds.DiskLow => new CheckResult(id, p.IsOpen ? CheckStatus.Problem : CheckStatus.Consider,
                p.IsOpen ? "now" : "past", Args(p.Arg(0), p.Arg(1)),
                p.IsOpen ? Page(Pages.Cleanup, "check.action.freespace") : null),
            ProblemKinds.MemoryHigh => new CheckResult(id, CheckStatus.Consider, p.IsOpen ? "now" : "past",
                Args(p.Arg(0), p.Arg(1)), Page(Pages.Startup, "check.action.startup")),
            ProblemKinds.DriveWorse => new CheckResult(id, p.Arg(1) is "failing" or "damage" ? CheckStatus.Problem : CheckStatus.Consider,
                p.Arg(1), Args(p.Arg(0), p.Arg(2)), Page(Pages.Check, "check.action.checkdrives")),
            ProblemKinds.SpaceFound => new CheckResult(id, CheckStatus.Consider, "found",
                Args(p.Arg(0), p.Arg(1), p.Arg(2)), Page(Pages.Cleanup, "check.action.freespace")),
            ProblemKinds.AppCrash when CrashCauses.ForApp(p.Arg(0), p.Arg(1), p.Arg(2)) is { } cause
                => new CheckResult(id, CheckStatus.Consider, p.Count > 1 ? "explained.many" : "explained",
                    Args(p.Arg(0), p.Count, "@crash.app." + cause, "@crash.app." + cause + ".fix",
                        p.Arg(1).Length > 0 ? p.Arg(1) : "0x" + p.Arg(2))),
            ProblemKinds.AppCrash => new CheckResult(id, CheckStatus.Consider, p.Count > 1 ? "many" : "once",
                Args(p.Arg(0), p.Count)),
            ProblemKinds.BlueScreen when CrashCauses.ForStopCode(p.Arg(0)) is { } stop
                => new CheckResult(id, CheckStatus.Problem, "explained",
                    Args(p.Arg(0), stop.Name, "@crash.stop." + stop.Cause, "@crash.stop." + stop.Cause + ".fix"),
                    Page(Pages.Check, "check.action.checkpc")),
            ProblemKinds.BlueScreen => new CheckResult(id, CheckStatus.Problem, p.Arg(0).Length > 0 ? "code" : "nocode",
                Args(p.Arg(0)), Page(Pages.Check, "check.action.checkpc")),
            ProblemKinds.Shutdown => new CheckResult(id, CheckStatus.Consider, p.Arg(0) == "button" ? "button" : "lost",
                Args()),
            ProblemKinds.GpuReset => new CheckResult(id, CheckStatus.Consider, "reset", Args(p.Arg(0)),
                Page(Pages.Check, "check.action.checkdriver")),
            ProblemKinds.DiskErrors => new CheckResult(id, CheckStatus.Problem, "errors", Args(p.Count),
                Page(Pages.Check, "check.action.checkdrives")),
            ProblemKinds.UpdateFailed => new CheckResult(id, CheckStatus.Consider, "failed",
                Args(p.Arg(0), p.Arg(1)), Page(Pages.Updates, "check.action.updates")),
            _ => new CheckResult("problem.unknown", CheckStatus.Unknown, "unknown", Args(p.Kind)),
        };
    }

    /// <summary>
    /// One cause behind crashes of different kinds, which no single row can see: the graphics
    /// driver under several programs and blue screens, or memory and processor stops that recur.
    /// Args: how many, the days looked at, what was involved (joined).
    /// </summary>
    private static IEnumerable<CheckResult> Patterns(IReadOnlyList<Problem> recent)
    {
        if (Crashes(recent) is { } crashes)
            yield return crashes;
        if (Wifi(recent) is { } wifi)
            yield return wifi;
    }

    /// <summary>Where the Wi-Fi signal and band sit in each network problem's details.</summary>
    private static (int Signal, string Band)? WifiOf(Problem p)
    {
        var at = p.Kind switch
        {
            ProblemKinds.NetOutage => 2,
            ProblemKinds.NetLoss => 1,
            ProblemKinds.NetLag => 2,
            _ => -1,
        };
        return at >= 0 && int.TryParse(p.Arg(at), System.Globalization.CultureInfo.InvariantCulture, out var signal)
            ? (signal, p.Arg(at + 1))
            : null;
    }

    /// <summary>Signal below this is weak: Windows shows one or two bars.</summary>
    public const int WeakSignal = 40;

    /// <summary>
    /// Dropouts, loss and lag on Wi-Fi with something in common: mostly at a weak signal (too far
    /// from the router, walls in between), or at a good signal on the 2.4 GHz band (crowded by
    /// the neighbours' networks). Args: how many, the days looked at, the typical signal, "wifi".
    /// </summary>
    private static CheckResult? Wifi(IReadOnlyList<Problem> recent)
    {
        var onWifi = recent.Where(p => p.Kind != ProblemKinds.NetOutage || p.Arg(0) is "address" or "router" or "internet")
            .Select(WifiOf).OfType<(int Signal, string Band)>().ToList();
        if (onWifi.Count < 3)
            return null;

        var signals = onWifi.Select(w => w.Signal).Order().ToList();
        object[] args = [onWifi.Count, (int)Window.TotalDays, signals[signals.Count / 2], "wifi"];
        var page = Page(Pages.Network, "check.action.network");
        if (onWifi.Count(w => w.Signal < WeakSignal) * 3 >= onWifi.Count * 2)
            return new CheckResult("problem.pattern", CheckStatus.Problem, "wifi.weak", args, page);
        if (onWifi.Count(w => w.Signal >= 60 && w.Band == "2.4") * 3 >= onWifi.Count * 2)
            return new CheckResult("problem.pattern", CheckStatus.Problem, "wifi.crowded", args, page);
        return null;
    }

    private static CheckResult? Crashes(IReadOnlyList<Problem> recent)
    {
        var graphics = new List<(string Source, int Count)>();
        foreach (var p in recent)
        {
            if (p.Kind == ProblemKinds.AppCrash && CrashCauses.ForApp(p.Arg(0), p.Arg(1), p.Arg(2)) is { } cause && CrashCauses.IsGraphics(cause))
                graphics.Add((p.Arg(0), p.Count));
            else if (p.Kind == ProblemKinds.GpuReset)
                graphics.Add(("@check.problem.gpu.reset.title", p.Count));
            else if (p.Kind == ProblemKinds.BlueScreen && CrashCauses.ForStopCode(p.Arg(0)) is { Cause: "graphics" })
                graphics.Add(("@check.problem.system.bluescreen.title", p.Count));
        }

        var sources = graphics.Select(g => g.Source).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        var programs = string.Join(", ", sources.Where(s => s[0] != '@'));
        if (sources.Count >= 2 && graphics.Sum(g => g.Count) >= 3)
            return new CheckResult("problem.pattern", CheckStatus.Problem, programs.Length > 0 ? "graphics" : "graphics.driver",
                [graphics.Sum(g => g.Count), (int)Window.TotalDays, programs, "graphics"],
                Page(Pages.Check, "check.action.checkdriver"));

        var hardware = recent.Where(p => p.Kind == ProblemKinds.BlueScreen
                                         && CrashCauses.ForStopCode(p.Arg(0)) is { Cause: "memory" or "hardware" }).ToList();
        if (hardware.Count >= 2)
            return new CheckResult("problem.pattern", CheckStatus.Problem, "hardware",
                [hardware.Count, (int)Window.TotalDays, "", "hardware"]);

        return null;
    }

    /// <summary>What the last repair found and did. Args: the steps, in the reader's words, joined.</summary>
    private static CheckResult Repair(RepairReport r)
    {
        var steps = string.Join(" → ", r.Steps.Select(s => "@problem.step." + s.Step));
        var found = r.Found?.ToString().ToLowerInvariant() ?? "none";

        if (r.Found is null)
            return new CheckResult("problem.repair", CheckStatus.Good, "working", [steps]);
        if (r.Fixed)
            return new CheckResult("problem.repair", CheckStatus.Good, "fixed", [steps, "@problem.layer." + found]);
        if (r.NeedsAdministrator)
            return new CheckResult("problem.repair", CheckStatus.Problem, "admin", [steps, "@problem.layer." + found]);
        return new CheckResult("problem.repair", CheckStatus.Problem, "failed." + found, [steps, "@problem.layer." + found],
            new CheckAction(CheckActionKind.RunTest, "repair", "check.action.repairagain"));
    }
}
