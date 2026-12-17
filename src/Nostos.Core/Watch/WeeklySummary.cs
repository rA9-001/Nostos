namespace Nostos.Core.Watch;

/// <summary>One week's figures.</summary>
/// <param name="Crashes">Programs that crashed, counting each crash.</param>
/// <param name="BlueScreens">Times Windows stopped with a blue screen.</param>
/// <param name="Dropouts">Times the internet dropped out.</param>
/// <param name="Offline">How long it was out, in all.</param>
/// <param name="AveragePingMs">The connection's average answer time; null when the watcher took no look.</param>
/// <param name="Fixed">Problems the watcher fixed on its own.</param>
public sealed record WeekFigures(int Crashes, int BlueScreens, int Dropouts, TimeSpan Offline, double? AveragePingMs, int Fixed);

/// <summary>
/// The last seven days against the seven before, for the top of the Watcher tab. Pure, so it is
/// tested against weeks that never happened.
/// </summary>
/// <param name="HasLastWeek">The watcher was already looking the week before, so the comparison means something.</param>
public sealed record WeeklySummary(WeekFigures ThisWeek, WeekFigures LastWeek, bool HasLastWeek)
{
    public static WeeklySummary Build(
        IReadOnlyList<Problem> problems,
        IReadOnlyList<WatchDay> days,
        IReadOnlyList<WatchFix> fixes,
        DateTime nowUtc)
    {
        var week = TimeSpan.FromDays(7);
        var thisStart = nowUtc - week;
        var lastStart = thisStart - week;
        var today = DateOnly.FromDateTime(nowUtc.ToLocalTime());

        var lastDays = days.Where(d => d.Date <= today.AddDays(-7) && d.Date > today.AddDays(-14)).ToList();

        return new WeeklySummary(
            Figures(problems, days.Where(d => d.Date > today.AddDays(-7)), fixes, thisStart, nowUtc, nowUtc),
            Figures(problems, lastDays, fixes, lastStart, thisStart, nowUtc),
            lastDays.Any(d => d.Looks > 0));
    }

    private static WeekFigures Figures(
        IReadOnlyList<Problem> problems,
        IEnumerable<WatchDay> days,
        IReadOnlyList<WatchFix> fixes,
        DateTime from,
        DateTime to,
        DateTime nowUtc)
    {
        bool Within(DateTime at) => at >= from && at < to;

        var crashes = problems.Where(p => p.Kind == ProblemKinds.AppCrash && Within(p.StartUtc)).Sum(p => Math.Max(1, p.Count));
        var blueScreens = problems.Count(p => p.Kind == ProblemKinds.BlueScreen && Within(p.StartUtc));

        var outages = problems.Where(p => p.Kind == ProblemKinds.NetOutage).ToList();
        var dropouts = outages.Count(p => Within(p.StartUtc));

        // Time out, cut to the week: an outage across midnight on the boundary counts on both sides.
        var offline = TimeSpan.Zero;
        foreach (var outage in outages)
        {
            var start = outage.StartUtc < from ? from : outage.StartUtc;
            var end = outage.EndUtc ?? nowUtc;
            if (end > to)
                end = to;
            if (end > start)
                offline += end - start;
        }

        var looked = days.Where(d => d.Answered > 0).ToList();
        double? ping = looked.Count == 0 ? null : looked.Sum(d => d.PingSumMs) / looked.Sum(d => d.Answered);

        var fixedCount = fixes.Count(f => f.Helped && Within(f.Utc));

        return new WeekFigures(crashes, blueScreens, dropouts, offline, ping, fixedCount);
    }
}
