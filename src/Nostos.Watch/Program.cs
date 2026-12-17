using System.Net.NetworkInformation;
using Nostos.Core.Watch;
using Nostos.Win32.Watch;

namespace Nostos.Watch;

/// <summary>
/// The background watcher: a small program with no window that runs from sign-in and writes
/// down what goes wrong, for the app to show the next time it is opened.
///
/// It looks once a minute (every five on battery), and at once when Windows reports that the
/// network changed. Between looks it waits on a single event and uses no processor time. It
/// changes nothing on the PC; the only thing it writes is its own log.
/// </summary>
internal static class Program
{
    private static readonly TimeSpan Interval = TimeSpan.FromMinutes(1);
    private static readonly TimeSpan BatteryInterval = TimeSpan.FromMinutes(5);
    private static readonly TimeSpan DiskInterval = TimeSpan.FromMinutes(15);

    private static int Main()
    {
        // One watcher per account. A second start, from the app or from sign-in, leaves quietly.
        using var mutex = new Mutex(initiallyOwned: true, @"Local\NostosWatch", out var first);
        if (!first)
            return 0;

        // The app installs this into a "watch" folder beside the log (AppPaths.WatchDirectory),
        // so the log is one folder up from here, whether the app is installed or portable.
        var path = Path.Combine(Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory))!, "watch.json");

        var log = WatchLog.Read(path);
        var rules = new WatchRules(log.Problems, DateTime.UtcNow);
        WatchNow? current = null;

        // Rewritten on every look, so the Watcher tab's figures are at most a minute old. A few
        // kilobytes, through a temporary file.
        void Save(DateTime now)
        {
            log = new WatchLog(now, rules.Problems) { Now = current }.Trimmed(now);
            log.Write(path);
        }

        Save(DateTime.UtcNow);
        var pings = new Queue<double?>();
        var (drive, free, total) = ("", 0.0, 0.0);

        using var wake = new AutoResetEvent(false);
        NetworkChange.NetworkAddressChanged += (_, _) => wake.Set();
        NetworkChange.NetworkAvailabilityChanged += (_, _) => wake.Set();

        // At sign-in the network is often still coming up; the first look waits for it.
        var lastLook = DateTime.UtcNow;
        var lastDisk = DateTime.MinValue;
        wake.WaitOne(TimeSpan.FromSeconds(90));

        while (true)
        {
            var interval = WatchProbe.OnBattery() ? BatteryInterval : Interval;
            if (wake.WaitOne(interval))
            {
                // The network just changed. Give it a moment to settle before judging it, and
                // fold the burst of change notices Windows sends into this one look.
                Thread.Sleep(TimeSpan.FromSeconds(15));
                wake.Reset();
            }

            var now = DateTime.UtcNow;
            try
            {
                // Waking from sleep: the clock jumped and the network is reconnecting. Not an
                // outage, so this look is skipped.
                var asleep = now - lastLook > interval * 3 + TimeSpan.FromSeconds(30);
                lastLook = now;
                if (asleep)
                    continue;

                var sample = WatchProbe.Network(now);
                if (sample.Down is not null)
                {
                    // A failure counts only when it is still there ten seconds later.
                    Thread.Sleep(TimeSpan.FromSeconds(10));
                    sample = WatchProbe.Network(DateTime.UtcNow) with { Utc = now };
                }

                rules.Observe(sample);
                var memory = WatchProbe.MemoryLoad();
                rules.ObserveMemory(now, memory, WatchProbe.BiggestProgram);

                if (now - lastDisk >= DiskInterval)
                {
                    lastDisk = now;
                    (drive, free, total) = WatchProbe.SystemDrive();
                    rules.ObserveDisk(now, drive, free, total);
                }

                var ping = sample.Down is null ? sample.MedianMs : null;
                pings.Enqueue(ping);
                while (pings.Count > WatchNow.History)
                    pings.Dequeue();

                current = new WatchNow(now, sample.Down?.ToString().ToLowerInvariant(), ping, rules.NormalMs,
                    rules.LossPercent, memory, drive, free, total, [.. pings]);
                Save(now);
            }
            catch (Exception e) when (e is not OutOfMemoryException)
            {
                // One bad look is not a reason to stop watching.
            }
        }
    }
}
