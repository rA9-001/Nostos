using System.Net.NetworkInformation;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;
using Nostos.Win32.Notifications;
using Nostos.Win32.SystemCheck;
using Nostos.Win32.Watch;

namespace Nostos.Watch;

/// <summary>
/// The background watcher: a small program with no window that runs from sign-in and writes
/// down what goes wrong, for the app to show the next time it is opened.
///
/// It looks once a minute (every five on battery), and at once when Windows reports that the
/// network changed. Between looks it waits on a single event and uses no processor time.
///
/// When it sees a problem it tries the fixes the user allowed on the Watcher tab (quick ones by
/// default, see <see cref="FixPlan"/>), and, if the user turned them on, says so in a Windows
/// notification. Both choices are read from a small file beside its log on every look.
/// </summary>
internal static class Program
{
    private static readonly TimeSpan Interval = TimeSpan.FromMinutes(1);
    private static readonly TimeSpan BatteryInterval = TimeSpan.FromMinutes(5);
    private static readonly TimeSpan DiskInterval = TimeSpan.FromMinutes(15);

    /// <summary>How often each drive's own health report is read: a handful of reads that change nothing.</summary>
    private static readonly TimeSpan HealthInterval = TimeSpan.FromHours(6);

    private static int Main()
    {
        // One watcher per account. A second start, from the app or from sign-in, leaves quietly.
        using var mutex = new Mutex(initiallyOwned: true, @"Local\NostosWatch", out var first);
        if (!first)
            return 0;

        // The app installs this into a "watch" folder beside the log (AppPaths.WatchDirectory),
        // so the log is one folder up from here, whether the app is installed or portable.
        var folder = Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory))!;
        var path = Path.Combine(folder, "watch.json");
        var settingsPath = Path.Combine(folder, WatchSettings.FileName);
        var healthPath = Path.Combine(folder, HealthHistory.FileName);

        // How long this start took to settle, when the watcher was started by signing in.
        StartupMeter.Start(healthPath);

        var log = WatchLog.Read(path);
        var rules = new WatchRules(log.Problems, DateTime.UtcNow);
        var fixes = log.Fixes.ToList();
        var days = log.Days;
        var fixer = new Fixer();
        var said = new AlertMemory();
        var lastCheckup = log.LastCheckupUtc;
        var started = DateTime.UtcNow;
        WatchNow? current = null;

        // Rewritten on every look, so the Watcher tab's figures are at most a minute old. A few
        // kilobytes, through a temporary file.
        void Save(DateTime now)
        {
            log = new WatchLog(now, rules.Problems) { Now = current, Fixes = fixes, Days = days, LastCheckupUtc = lastCheckup }.Trimmed(now);
            fixes = [.. log.Fixes];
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
        var lastHealth = DateTime.MinValue;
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

                if (now - lastHealth >= HealthInterval)
                {
                    lastHealth = now;
                    ReadHealth(rules, healthPath, now);
                }

                var ping = sample.Down is null ? sample.MedianMs : null;
                days = WatchDay.Record(days, DateOnly.FromDateTime(now.ToLocalTime()), ping);

                var settings = WatchSettings.Read(settingsPath);

                if (now - started >= Checkup.AfterStart && now - (lastCheckup ?? DateTime.MinValue) >= Checkup.Interval)
                {
                    lastCheckup = now;
                    if (Checkup.Run(rules, settings.CleanWeekly, now) is { } cleaned)
                        fixes.Add(cleaned);
                }
                fixes.AddRange(fixer.Run(rules.Problems, settings.Fixes, settings.SwitchDns, now));

                // Not during a full-screen game or while the PC is locked: nothing is marked as
                // said, so the alert comes at the first look afterwards, if the problem is still there.
                if (settings.Alerts && NotificationState.AcceptsNow())
                {
                    if (WatchAlerts.LanguageOf(settings.Language) is { } language)
                        Strings.Language = language;
                    Show(WatchAlerts.Due(rules.Problems, fixes, now, said), settings.AppPath);
                }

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

    /// <summary>
    /// Each drive's and battery's report, kept in the history; a drive whose report got worse
    /// since its last kept reading opens a problem, which may become an alert.
    /// </summary>
    private static void ReadHealth(WatchRules rules, string healthPath, DateTime now)
    {
        var drives = DriveHealthProbe.Read();
        var batteries = BatteryProbe.Read();
        var day = DateOnly.FromDateTime(now.ToLocalTime());

        var kept = HealthHistory.Read(healthPath);
        var readings = drives.Where(d => d.Readable)
            .Select(d => DriveSample.Of(d, day))
            .Select(s => (Before: kept.Drives.LastOrDefault(k => k.Drive == s.Drive), Now: s))
            .Where(r => r.Before is not null)
            .Select(r => (r.Before!, r.Now))
            .ToList();
        rules.ObserveDrives(now, readings);

        HealthHistory.Update(healthPath, h => h.WithDrives(day, drives).WithBatteries(day, batteries));
    }

    /// <summary>
    /// One after another, on a thread of their own, since each stays on screen for a few seconds.
    /// A click opens Nostos on the Watcher tab, or brings it forward when it is open.
    /// </summary>
    private static void Show(List<WatchAlert> due, string? appPath)
    {
        if (due.Count == 0)
            return;
        var (caption, action) = (WatchAlerts.Caption, WatchAlerts.Action);
        new Thread(() =>
        {
            foreach (var alert in due)
            {
                if (PopupAlert.Show(alert, caption, action))
                {
                    PopupAlert.OpenApp(appPath, WatchAlerts.OpenArgument);
                    break;
                }
            }
        }) { IsBackground = true }.Start();
    }
}
