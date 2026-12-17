using Nostos.Core.Watch;
using Nostos.Ipc;
using Nostos.Win32.Apps;
using Nostos.Win32.Cleanup;

namespace Nostos.Watch;

/// <summary>
/// Once a week: how much the Cleanup page would free (caches and temporary files this account
/// may empty) and how much the Storage page's "worth a look" lists. When the user allowed it,
/// it first empties the caches; the user's own files are never touched here, only counted.
/// </summary>
internal static class Checkup
{
    public static readonly TimeSpan Interval = TimeSpan.FromDays(7);

    /// <summary>Not in the first minutes after sign-in, when the PC has better things to do.</summary>
    public static readonly TimeSpan AfterStart = TimeSpan.FromMinutes(15);

    /// <summary>
    /// What the weekly clean empties: scratch space and caches that rebuild themselves without
    /// anyone noticing. Not shader caches: a game rebuilds those while it is being played, which
    /// is stutter, and doing that every week to free a few hundred megabytes is a bad trade.
    /// </summary>
    internal static bool Cleans(CleanupTarget t)
        => !t.NeedsElevation
           && (t.Id is "temp.user" or "diagnostics.wer-user" or "windows.thumbnails"
               || t.Group is CleanupGroup.Launchers);

    /// <summary>Returns what it cleaned, when it was allowed to, as a fix for the Watcher tab's list.</summary>
    public static WatchFix? Run(WatchRules rules, bool clean, DateTime now)
    {
        WatchFix? cleaned = null;
        if (clean)
        {
            long freed = 0;
            foreach (var target in CleanupTargets.All.Where(Cleans))
                freed += Cleanup.Clean(target, elevated: false).BytesFreed;
            cleaned = new WatchFix(now, ProblemKinds.SpaceFound, FixSteps.CleanCaches, true, true, Math.Round(freed / 1e9, 1));
        }

        var safe = Cleanup.Scan(elevated: false).Where(f => !f.Target.NeedsElevation).Sum(f => f.Bytes);
        var leftovers = WorthALookProbe.Read(now, Runs()).Sum(l => l.Bytes);
        rules.ObserveCheckup(now, safe / 1e9, leftovers / 1e9);
        return cleaned;
    }

    private static IReadOnlyList<(string, DateTime)> Runs()
    {
        try
        {
            return Task.Run(async () =>
            {
                await using var client = await OptimizerClient.ConnectAsync(1500).ConfigureAwait(false);
                return (await client.ProgramRunsAsync().ConfigureAwait(false)).Select(r => (r.Exe, r.LastRunUtc)).ToList();
            }).GetAwaiter().GetResult();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return [];
        }
    }
}
