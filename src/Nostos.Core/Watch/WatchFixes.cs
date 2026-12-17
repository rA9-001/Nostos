using System.Text.Json;
using System.Text.Json.Serialization;

namespace Nostos.Core.Watch;

/// <summary>How far the watcher may go on its own when it sees a problem.</summary>
public enum FixLevel
{
    /// <summary>It only writes problems down.</summary>
    Off,

    /// <summary>
    /// Quick fixes that change nothing lasting: clearing the DNS cache, asking the router for a
    /// new address, emptying the temp folder. The default.
    /// </summary>
    Quick,

    /// <summary>
    /// The quick fixes, then deeper ones when they did not help: restarting the network card,
    /// switching to the fastest public DNS server (a tweak, which History can undo), clearing
    /// shader and game launcher caches. Only when the user allows it.
    /// </summary>
    Deeper,
}

/// <summary>
/// What the user chose for the watcher on its tab. Written by the app, read by the watcher on
/// every look, so a change takes effect within a minute and without restarting anything.
/// </summary>
/// <param name="Alerts">A Windows notification when something goes wrong. Off unless the user turns it on.</param>
/// <param name="Fixes">How far it may go on its own.</param>
/// <param name="Language">The app's language code ("en", "de"), for the notifications' wording.</param>
/// <param name="SwitchDns">
/// Whether the deeper fixes may switch to a public DNS server. Some people keep the one their
/// router, school or employer sets on purpose, so it can be left out on its own.
/// </param>
/// <param name="AppPath">Where Nostos.exe is, so a click on an alert can open it.</param>
/// <param name="CleanWeekly">The weekly checkup also empties caches and temporary files. Off unless the user turns it on.</param>
public sealed record WatchSettings(
    bool Alerts = false,
    FixLevel Fixes = FixLevel.Quick,
    string? Language = null,
    bool SwitchDns = true,
    string? AppPath = null,
    bool CleanWeekly = false)
{
    public const string FileName = "watch-settings.json";

    public static readonly WatchSettings Default = new();

    public static WatchSettings Read(string path)
    {
        try
        {
            return File.Exists(path)
                ? JsonSerializer.Deserialize(File.ReadAllText(path), WatchSettingsJsonContext.Default.WatchSettings) ?? Default
                : Default;
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException)
        {
            return Default;
        }
    }

    public bool Write(string path)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            var temp = path + ".tmp";
            File.WriteAllText(temp, JsonSerializer.Serialize(this, WatchSettingsJsonContext.Default.WatchSettings));
            File.Move(temp, path, overwrite: true);
            return true;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}

[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    UseStringEnumConverter = true,
    WriteIndented = true)]
[JsonSerializable(typeof(WatchSettings))]
public sealed partial class WatchSettingsJsonContext : JsonSerializerContext;

/// <summary>Something the watcher did about a problem on its own, and whether it helped.</summary>
/// <param name="Problem">The problem's kind.</param>
/// <param name="Step">See <see cref="FixSteps"/>.</param>
/// <param name="Ok">The step itself worked.</param>
/// <param name="Helped">The problem was gone afterwards.</param>
/// <param name="FreedGb">For the cleaning steps: how much room it made.</param>
/// <param name="NeedsService">The step needs the background service, which did not answer.</param>
public sealed record WatchFix(
    DateTime Utc,
    string Problem,
    string Step,
    bool Ok,
    bool Helped,
    double FreedGb = 0,
    bool NeedsService = false);

/// <summary>The fixes the watcher knows. The network ones are the same steps as Fix my connection.</summary>
public static class FixSteps
{
    public const string FlushDns = "FlushDns";
    public const string RenewAddress = "RenewAddress";
    public const string RestartAdapter = "RestartAdapter";
    public const string SwitchDns = "SwitchDns";
    public const string CleanTemp = "CleanTemp";
    public const string CleanCaches = "CleanCaches";

    /// <summary>Beyond the quick fixes: each interrupts something, costs something, or changes a setting.</summary>
    public static bool IsDeeper(string step) => step is RestartAdapter or SwitchDns or CleanCaches;

    /// <summary>The steps that need administrator rights, and so the background service.</summary>
    public static bool NeedsService(string step) => step is RenewAddress or RestartAdapter or SwitchDns;

    public static bool IsCleaning(string step) => step is CleanTemp or CleanCaches;
}

/// <summary>
/// Which fixes the watcher tries for a problem, mildest first. It stops at the first that helps;
/// whatever is left is for the user, and the problem's row says what.
///
/// Nothing is tried for what a PC cannot fix by itself (a cable, the provider's line), or what
/// only the user can decide (which program to close when memory is full, a slow connection).
/// </summary>
public static class FixPlan
{
    public static IReadOnlyList<string> For(Problem problem, FixLevel level, bool switchDns = true)
    {
        if (level == FixLevel.Off || !problem.IsOpen)
            return [];

        string[] steps = problem.Kind switch
        {
            ProblemKinds.NetDns => [FixSteps.FlushDns, FixSteps.SwitchDns],
            ProblemKinds.NetOutage => problem.Arg(0) switch
            {
                "address" => [FixSteps.RenewAddress, FixSteps.RestartAdapter],
                "router" => [FixSteps.RestartAdapter],
                _ => [],
            },
            ProblemKinds.DiskLow => [FixSteps.CleanTemp, FixSteps.CleanCaches],
            _ => [],
        };

        return [.. steps.Where(s => (level == FixLevel.Deeper || !FixSteps.IsDeeper(s)) && (switchDns || s != FixSteps.SwitchDns))];
    }

    /// <summary>
    /// How long a network problem must last before anything is tried. Most dropouts fix
    /// themselves within a minute (Wi-Fi reconnecting, the router restarting), and acting on one
    /// that would have gone by itself only gets in the way.
    /// </summary>
    public static readonly TimeSpan NetworkPatience = TimeSpan.FromMinutes(1);

    /// <summary>Whether the problem has lasted long enough to try fixing it.</summary>
    public static bool Ready(Problem problem, DateTime nowUtc)
        => !ProblemKinds.IsNetwork(problem.Kind) || nowUtc - problem.StartUtc >= NetworkPatience;

    /// <summary>The adapter the problem was seen on, for the network steps.</summary>
    public static string? Adapter(Problem problem) => problem.Kind switch
    {
        ProblemKinds.NetOutage => problem.Arg(1),
        ProblemKinds.NetDns => problem.Arg(0),
        _ => null,
    };
}

/// <summary>One day of the watcher's looks at the connection, for the weekly summary.</summary>
/// <param name="Date">The local date.</param>
/// <param name="Looks">How many looks it took.</param>
/// <param name="Answered">Of those, how many the internet answered.</param>
/// <param name="PingSumMs">The answers' median times, added up, for the day's average.</param>
public sealed record WatchDay(DateOnly Date, int Looks, int Answered, double PingSumMs)
{
    public double? AveragePingMs => Answered == 0 ? null : PingSumMs / Answered;

    /// <summary>How many days are kept: two weeks to compare, and some to spare.</summary>
    public const int Keep = 21;

    /// <summary>The days with one more look added to <paramref name="today"/>.</summary>
    public static IReadOnlyList<WatchDay> Record(IReadOnlyList<WatchDay> days, DateOnly today, double? pingMs)
    {
        var list = days.Where(d => d.Date != today).ToList();
        var day = days.FirstOrDefault(d => d.Date == today) ?? new WatchDay(today, 0, 0, 0);
        list.Add(day with
        {
            Looks = day.Looks + 1,
            Answered = day.Answered + (pingMs is null ? 0 : 1),
            PingSumMs = day.PingSumMs + (pingMs ?? 0),
        });

        return [.. list.OrderBy(d => d.Date).TakeLast(Keep)];
    }
}
