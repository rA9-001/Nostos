namespace Nostos.Core.SystemCheck;

/// <summary>One start on the chart.</summary>
public sealed record StartupPoint(DateTime StartUtc, double Seconds);

/// <summary>How starting Windows has gone over the past weeks.</summary>
/// <param name="UsesReady">
/// True when the figures are the watcher's "ready after sign-in". False when they are the time
/// to sign-in, which is what Windows records by itself but includes the wait at the sign-in screen.
/// </param>
/// <param name="Points">The recent starts, oldest first.</param>
/// <param name="ThisWeek">The median over the last seven days, or null with fewer than two starts.</param>
/// <param name="Before">The median over the four weeks before that, or null with fewer than three.</param>
/// <param name="NewPrograms">Programs that start with Windows now and did not in the weeks before, when known.</param>
public sealed record StartupTrend(
    bool UsesReady,
    IReadOnlyList<StartupPoint> Points,
    double? ThisWeek,
    double? Before,
    IReadOnlyList<string> NewPrograms)
{
    /// <summary>Slower by at least five seconds and a fifth: less is a morning, not a trend.</summary>
    public bool Slower => ThisWeek is { } now && Before is { } then && now - then >= 5 && now >= then * 1.2;

    public bool Faster => ThisWeek is { } now && Before is { } then && then - now >= 5 && then >= now * 1.2;
}

public static class StartupTrends
{
    /// <summary>A figure longer than this is someone who walked away from the sign-in screen, not a slow PC.</summary>
    public const double PlausibleSeconds = 300;

    public const int MaxPoints = 30;

    /// <summary>Starts of Windows the watcher measured before "ready" is used for the chart.</summary>
    public const int MinReady = 3;

    public static StartupTrend From(IReadOnlyList<BootSample> boots, DateTime nowUtc)
    {
        // A resume from hibernation puts a session back: nothing started, so nothing to compare.
        var starts = boots.Where(b => b.Kind != "resume").OrderBy(b => b.StartUtc).ToList();
        var useReady = starts.Count(b => Plausible(b.ReadySeconds)) >= MinReady;
        double? Value(BootSample b) => useReady ? b.ReadySeconds : b.ToSignInSeconds;

        var points = starts
            .Where(b => Plausible(Value(b)))
            .Select(b => new StartupPoint(b.StartUtc, Value(b)!.Value))
            .ToList();

        var weekAgo = nowUtc - TimeSpan.FromDays(7);
        var thisWeek = Median(points.Where(p => p.StartUtc >= weekAgo).Select(p => p.Seconds).ToList(), 2);
        var before = Median(points.Where(p => p.StartUtc < weekAgo && p.StartUtc >= weekAgo - TimeSpan.FromDays(28))
            .Select(p => p.Seconds).ToList(), 3);

        IReadOnlyList<string> added = [];
        var latest = starts.LastOrDefault(b => b.Programs is not null && b.StartUtc >= weekAgo);
        var earlier = starts.Where(b => b.Programs is not null && b.StartUtc < weekAgo).ToList();
        if (latest is not null && earlier.Count > 0)
        {
            var known = earlier.SelectMany(b => b.Programs!).ToHashSet(StringComparer.OrdinalIgnoreCase);
            added = [.. latest.Programs!.Where(p => !known.Contains(p)).Distinct(StringComparer.OrdinalIgnoreCase).Order()];
        }

        return new StartupTrend(useReady, [.. points.TakeLast(MaxPoints)], thisWeek, before, added);
    }

    private static bool Plausible(double? seconds) => seconds is > 0 and < PlausibleSeconds;

    private static double? Median(List<double> values, int least)
    {
        if (values.Count < least)
            return null;
        values.Sort();
        var middle = values.Count / 2;
        return values.Count % 2 == 1 ? values[middle] : (values[middle - 1] + values[middle]) / 2;
    }
}
