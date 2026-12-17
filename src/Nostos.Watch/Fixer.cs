using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;
using Nostos.Ipc;
using Nostos.Win32.Cleanup;
using Nostos.Win32.Network;
using Nostos.Win32.Watch;

namespace Nostos.Watch;

/// <summary>
/// Tries the fixes the user allowed (see <see cref="FixPlan"/>) on each problem, once, as soon as
/// it is seen: mildest first, checking after each step whether it helped and stopping when it
/// did. Whatever is left is for the user, and the Watcher tab says what.
///
/// The steps that need administrator rights go to the background service, over the same pipe
/// and with the same commands as the window's Fix my connection. Without the service they are
/// recorded as not possible, never attempted some other way.
/// </summary>
internal sealed class Fixer
{
    /// <summary>Each problem gets one round of fixes, not one a minute.</summary>
    private readonly HashSet<(string Kind, DateTime Start)> _tried = [];

    /// <summary>
    /// Runs the fixes for every open problem that has lasted long enough
    /// (<see cref="FixPlan.Ready"/>) and was not tried yet. Returns what was done.
    /// </summary>
    public List<WatchFix> Run(IReadOnlyList<Problem> problems, FixLevel level, bool switchDns, DateTime nowUtc)
    {
        var fixes = new List<WatchFix>();

        foreach (var problem in problems.Where(p => p.IsOpen && FixPlan.Ready(p, nowUtc)))
        {
            if (!_tried.Add((problem.Kind, problem.StartUtc)))
                continue;

            foreach (var step in FixPlan.For(problem, level, switchDns))
            {
                var fix = Try(problem, step);
                fixes.Add(fix);
                if (fix.Helped)
                    break;
            }
        }

        return fixes;
    }

    private static WatchFix Try(Problem problem, string step)
    {
        var now = DateTime.UtcNow;
        try
        {
            if (FixSteps.IsCleaning(step))
                return Clean(problem, step, now);

            var adapter = FixPlan.Adapter(problem);
            var (ok, needsService) = step switch
            {
                FixSteps.FlushDns => (NetworkRepair.Run(RepairStep.FlushDns, null).Ok, false),
                FixSteps.SwitchDns => SwitchDnsAsync().GetAwaiter().GetResult(),
                _ => ViaServiceAsync(step, adapter).GetAwaiter().GetResult(),
            };

            if (!ok)
                return new WatchFix(now, problem.Kind, step, false, false, NeedsService: needsService);

            return new WatchFix(now, problem.Kind, step, true, ConnectionWorks());
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return new WatchFix(now, problem.Kind, step, false, false);
        }
    }

    /// <summary>Half a minute for the connection to come back, as Fix my connection allows.</summary>
    private static bool ConnectionWorks()
    {
        for (var look = 0; look < 6; look++)
        {
            Thread.Sleep(TimeSpan.FromSeconds(5));
            if (WatchProbe.Network(DateTime.UtcNow).Down is null)
                return true;
        }

        return false;
    }

    private static async Task<(bool Ok, bool NeedsService)> ViaServiceAsync(string step, string? adapter)
    {
        try
        {
            await using var client = await OptimizerClient.ConnectAsync(2000).ConfigureAwait(false);
            var result = await client.NetworkRepairAsync(new NetworkRepairRequest(step, adapter)).ConfigureAwait(false);
            return (result.Ok, false);
        }
        catch (ServiceUnavailableException)
        {
            return (false, true);
        }
    }

    /// <summary>
    /// The public DNS server that answers fastest right now, switched to as the tweak it is, so
    /// History lists it and can undo it.
    /// </summary>
    private static async Task<(bool Ok, bool NeedsService)> SwitchDnsAsync()
    {
        var best = DnsProbe.Benchmark([], TimeSpan.FromSeconds(1))
            .Where(t => t.MedianMs is not null && t.Answered * 2 >= t.Asked && NetworkChecks.DnsTweaks.ContainsKey(t.Provider))
            .OrderBy(t => t.MedianMs)
            .FirstOrDefault();
        if (best is null)
            return (false, false);

        try
        {
            await using var client = await OptimizerClient.ConnectAsync(2000).ConfigureAwait(false);
            var results = await client.ApplyAsync(new ChangeRequest
            {
                TweakIds = [NetworkChecks.DnsTweaks[best.Provider]],
                Origin = "watcher",
            }).ConfigureAwait(false);
            return (results.All(r => r.Outcome is Core.Engine.Outcome.Applied or Core.Engine.Outcome.AlreadyApplied), false);
        }
        catch (ServiceUnavailableException)
        {
            return (false, true);
        }
    }

    /// <summary>The quick clean is scratch space; the deeper one adds caches that cost a rebuild.</summary>
    private static readonly string[] QuickTargets = ["temp.user", "diagnostics.wer-user"];

    private static WatchFix Clean(Problem problem, string step, DateTime now)
    {
        var targets = CleanupTargets.All.Where(t => !t.NeedsElevation && (step == FixSteps.CleanTemp
            ? QuickTargets.Contains(t.Id)
            : t.Group is CleanupGroup.Shaders or CleanupGroup.Launchers || t.Id == "windows.thumbnails"));

        long freed = 0;
        foreach (var target in targets)
            freed += Cleanup.Clean(target, elevated: false).BytesFreed;

        var (_, free, total) = WatchProbe.SystemDrive();
        var helped = total > 0 && free >= WatchRules.DiskLowGb;
        return new WatchFix(now, problem.Kind, step, true, helped, Math.Round(freed / 1e9, 1));
    }
}
