using System.Globalization;
using Nostos.Core.Localization;

namespace Nostos.Core.Watch;

/// <summary>How serious an alert is, which decides its colour.</summary>
public enum AlertTone
{
    /// <summary>Something is broken now and needs the user: the internet is down.</summary>
    Problem,

    /// <summary>Not broken, but it will hurt if left: a slow line, a drive filling up.</summary>
    Warning,

    /// <summary>Nothing wrong: the example on the Watcher tab.</summary>
    Info,
}

/// <summary>One alert, worded and ready to show.</summary>
/// <param name="Icon">A glyph from Windows' icon font (Segoe Fluent Icons / Segoe MDL2 Assets).</param>
public sealed record WatchAlert(string Kind, string Title, string Text, AlertTone Tone, string Icon);

/// <summary>
/// What the watcher has already said, so nothing is said twice: each problem once, and each
/// kind no more often than its rule allows.
/// </summary>
public sealed class AlertMemory
{
    internal HashSet<(string Kind, DateTime Start)> Said { get; } = [];
    internal Dictionary<string, DateTime> LastOfKind { get; } = [];
}

/// <summary>
/// When the watcher interrupts somebody, and with what.
///
/// <para>An alert has to be worth it: when one appears, something needs the user, and it says
/// what to do. So only problems that are still there after a while and after the watcher's own
/// fixes, and only those the user can do something about. A full memory during a game, a cable
/// pulled out on purpose, a problem the watcher already fixed: none of those interrupt anybody;
/// the Watcher tab lists them.</para>
///
/// <para>Pure, so every rule is tested against problems that never happened.</para>
/// </summary>
public static class WatchAlerts
{
    /// <summary>What a click on an alert starts Nostos with, when it is not open: the Watcher tab.</summary>
    public const string OpenArgument = "--open-watcher";

    /// <summary>Below this much free space, a full drive is worth an alert. The tab already warns at 20 GB.</summary>
    public const double DiskAlertGb = 10;

    /// <summary>The small line above every alert's title.</summary>
    public static string Caption => Strings.Get("alert.caption");

    /// <summary>The line at the bottom of every alert.</summary>
    public static string Action => Strings.Get("alert.action");

    /// <summary>Space the weekly checkup must find before it interrupts anyone.</summary>
    public const double CheckupAlertGb = 20;

    /// <summary>
    /// For each kind worth an alert: how long it must have lasted, and how long before the same
    /// kind may alert again. Null: never worth one.
    /// </summary>
    public static (TimeSpan Lasted, TimeSpan Quiet)? Rule(Problem problem) => problem.Kind switch
    {
        // Down, at a layer the user can act on. "adapter" is a cable out or Wi-Fi off: they know.
        ProblemKinds.NetOutage when problem.Arg(0) is "address" or "router" or "internet"
            => (TimeSpan.FromMinutes(2), TimeSpan.FromHours(1)),
        ProblemKinds.NetDns => (TimeSpan.FromMinutes(3), TimeSpan.FromHours(1)),

        // A bad line, for long enough that it is not a passing moment.
        ProblemKinds.NetLoss or ProblemKinds.NetLag => (TimeSpan.FromMinutes(15), TimeSpan.FromDays(1)),

        ProblemKinds.DiskLow when FreeGb(problem) is { } free && free < DiskAlertGb
            => (TimeSpan.Zero, TimeSpan.FromDays(1)),

        // A drive reporting new damage: the one warning that saves files when it is heard early.
        ProblemKinds.DriveWorse => (TimeSpan.Zero, TimeSpan.FromDays(1)),

        // A lot to clean up: worth saying once a week, never more.
        ProblemKinds.SpaceFound when double.TryParse(problem.Arg(0), NumberStyles.Float, CultureInfo.InvariantCulture, out var gb)
                                     && gb >= CheckupAlertGb => (TimeSpan.Zero, TimeSpan.FromDays(7)),

        // Memory filling up during a game is normal, and passes. The tab lists it.
        _ => null,
    };

    /// <summary>
    /// The alerts due now: open problems that have lasted long enough, were not fixed, have not
    /// been announced, and whose kind is not in its quiet period. Marks them as said.
    /// </summary>
    public static List<WatchAlert> Due(IReadOnlyList<Problem> problems, IReadOnlyList<WatchFix> fixes, DateTime nowUtc, AlertMemory memory)
    {
        var due = new List<WatchAlert>();
        foreach (var problem in problems.Where(p => p.IsOpen))
        {
            if (Rule(problem) is not { } rule || nowUtc - problem.StartUtc < rule.Lasted)
                continue;
            if (memory.Said.Contains((problem.Kind, problem.StartUtc)))
                continue;
            if (memory.LastOfKind.TryGetValue(problem.Kind, out var last) && nowUtc - last < rule.Quiet)
                continue;

            memory.Said.Add((problem.Kind, problem.StartUtc));
            memory.LastOfKind[problem.Kind] = nowUtc;
            due.Add(For(problem, fixes.Where(f => f.Problem == problem.Kind && f.Utc >= problem.StartUtc).ToList()));
        }

        return due;
    }

    /// <summary>The alert for one problem, in the current language: what is wrong, and what to do.</summary>
    public static WatchAlert For(Problem problem, IReadOnlyList<WatchFix> tried)
    {
        var key = problem.Kind switch
        {
            ProblemKinds.NetOutage => $"alert.{problem.Kind}.{problem.Arg(0)}",
            ProblemKinds.DriveWorse => $"alert.{problem.Kind}.{problem.Arg(1)}",
            _ => "alert." + problem.Kind,
        };

        var title = problem.Kind is ProblemKinds.DiskLow or ProblemKinds.DriveWorse or ProblemKinds.SpaceFound
            ? Strings.Format(key, problem.Arg(0))
            : Strings.Get(key);
        var advice = problem.Kind switch
        {
            ProblemKinds.DiskLow => Strings.Format(key + ".text", FreeGb(problem)?.ToString("0.#", CultureInfo.CurrentCulture) ?? problem.Arg(1)),
            ProblemKinds.NetLoss => Strings.Format(key + ".text", problem.Arg(0)),
            ProblemKinds.NetLag => Strings.Format(key + ".text", problem.Arg(0), problem.Arg(1)),
            ProblemKinds.DriveWorse => Strings.Format(key + ".text", problem.Arg(2)),
            _ => Strings.Get(key + ".text"),
        };

        if (tried.Count > 0)
            advice += " " + Strings.Format("alert.tried", string.Join(", ", tried.Select(f => Strings.Get("problem.step." + f.Step)).Distinct()));

        var tone = problem.Kind is ProblemKinds.NetOutage or ProblemKinds.NetDns
                   || (problem.Kind == ProblemKinds.DriveWorse && problem.Arg(1) is "failing" or "damage")
            ? AlertTone.Problem
            : AlertTone.Warning;
        return new WatchAlert(problem.Kind, title, advice, tone, Icon(problem));
    }

    /// <summary>The example on the Watcher tab.</summary>
    public static WatchAlert Example()
        => new("example", Strings.Get("alert.test.title"), Strings.Get("alert.test.text"), AlertTone.Info, "");

    private static string Icon(Problem problem) => problem.Kind switch
    {
        ProblemKinds.NetOutage when problem.Arg(1).Contains("Wi", StringComparison.OrdinalIgnoreCase) => "",
        ProblemKinds.NetOutage => "",
        ProblemKinds.NetDns => "",
        ProblemKinds.DiskLow or ProblemKinds.DriveWorse or ProblemKinds.SpaceFound => "",
        _ => "",
    };

    private static double? FreeGb(Problem problem)
        => double.TryParse(problem.Arg(1), NumberStyles.Float, CultureInfo.InvariantCulture, out var gb) ? gb : null;

    /// <summary>The language a code names ("en", "de"), or null for one this build does not have.</summary>
    public static Language? LanguageOf(string? code)
        => Enum.GetValues<Language>().Cast<Language?>().FirstOrDefault(l => Strings.CodeOf(l!.Value) == code);
}
