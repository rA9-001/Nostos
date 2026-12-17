using Nostos.Core.SystemCheck;
using Nostos.Win32.Services;
using Nostos.Win32.Watch;

namespace Nostos.Watch;

/// <summary>
/// How long the PC takes to be ready after sign-in: from the sign-in Windows records until the
/// processor has been mostly idle for a few seconds. That stretch is what the programs that start
/// with Windows cost, and nothing else measures it without administrator rights.
///
/// <para>Runs once, when the watcher itself was started at sign-in, on a background thread at
/// low priority, reading two numbers a second. Written to the health history beside the log.</para>
/// </summary>
internal static class StartupMeter
{
    /// <summary>Busy below this share of the processor counts as settled.</summary>
    private const double QuietShare = 0.15;

    /// <summary>Seconds in a row it must stay settled.</summary>
    private const int QuietSeconds = 5;

    /// <summary>Started this long after sign-in, the watcher was started by hand, not by sign-in.</summary>
    private static readonly TimeSpan AtSignIn = TimeSpan.FromMinutes(3);

    public static void Start(string historyPath)
        => new Thread(() => Measure(historyPath)) { IsBackground = true, Priority = ThreadPriority.BelowNormal }.Start();

    private static void Measure(string historyPath)
    {
        try
        {
            var timeline = BootTimes.Read(1);
            if (timeline.Last is not { SignInUtc: { } signIn } boot || boot.Kind == BootKind.Resume
                || DateTime.UtcNow - signIn > AtSignIn)
                return;

            var settled = SettledAfter(signIn);
            if (settled is not { } at)
                return;

            var sample = BootTimes.Samples(timeline, BootTimes.StartupPrograms()).First()
                with { ReadySeconds = Math.Max(0, (at - signIn).TotalSeconds) };
            HealthHistory.Update(historyPath, h => h.WithBoots([sample]));
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            // A start not measured is a gap in the chart, nothing more.
        }
    }

    /// <summary>When the quiet stretch began, or null if it never came within the plausible time.</summary>
    private static DateTime? SettledAfter(DateTime signIn)
    {
        var (idle, total) = WatchProbe.ProcessorTimes();
        var quiet = 0;
        var quietSince = DateTime.UtcNow;

        while (DateTime.UtcNow - signIn < TimeSpan.FromSeconds(StartupTrends.PlausibleSeconds))
        {
            Thread.Sleep(1000);
            var (nowIdle, nowTotal) = WatchProbe.ProcessorTimes();
            var spent = nowTotal - total;
            var busy = spent == 0 ? 0 : 1 - (double)(nowIdle - idle) / spent;
            (idle, total) = (nowIdle, nowTotal);

            if (busy >= QuietShare)
            {
                quiet = 0;
                continue;
            }

            if (quiet++ == 0)
                quietSince = DateTime.UtcNow - TimeSpan.FromSeconds(1);
            if (quiet >= QuietSeconds)
                return quietSince;
        }

        return null;
    }
}
