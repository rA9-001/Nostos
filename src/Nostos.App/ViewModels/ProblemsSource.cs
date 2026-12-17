using Nostos.Core;
using Nostos.Ipc;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;
using Nostos.Win32.Network;
using Nostos.Win32.Watch;

namespace Nostos.App.ViewModels;

/// <summary>
/// Fixes the connection one step at a time, mildest first, measuring after each step and
/// stopping as soon as the internet works.
///
/// Which steps depends on where the connection broke: no address means asking the router for
/// one again, then restarting the card; a router that does not answer means restarting the
/// card; names that do not resolve mean clearing the DNS cache, then switching to the fastest
/// public DNS server that answers (as the tweak it is, so History can undo it). A connection
/// that is down beyond the router is not something a PC can fix, and the report says so.
/// </summary>
public sealed class ConnectionRepair(
    Func<NetSample> probe,
    Func<string, string?, Task<NetworkRepairResult>> run,
    Func<Task<string?>> fastestDnsTweak,
    Func<string, Task> applyTweak,
    TimeSpan? settle = null)
{
    private readonly TimeSpan _settle = settle ?? TimeSpan.FromSeconds(5);

    public async Task<RepairReport> RunAsync(IProgress<string> progress)
    {
        progress.Report(Strings.Get("problem.step.check"));
        var sample = await Task.Run(probe).ConfigureAwait(false);
        var found = sample.Down;
        if (found is null)
            return new RepairReport(null, [("check", true)], true);

        var steps = new List<(string, bool)>();
        var admin = false;

        // One step, then six looks, a settle apart (half a minute in all), for the connection to
        // come back before it counts as not having helped: a renewed address or a restarted
        // card takes a few seconds.
        async Task<bool> Step(string step)
        {
            progress.Report(Strings.Get($"problem.step.{step}") + "…");
            var result = await run(step, sample.Adapter).ConfigureAwait(false);
            admin |= result.NeedsAdministrator;
            steps.Add((step, result.Ok));
            if (!result.Ok)
                return false;

            for (var look = 0; look < 6; look++)
            {
                await Task.Delay(_settle).ConfigureAwait(false);
                sample = await Task.Run(probe).ConfigureAwait(false);
                if (sample.Down is null)
                    return true;
                if (sample.Down > found)
                    break;
            }

            return false;
        }

        switch (found)
        {
            case NetLayer.Address:
                _ = await Step(nameof(RepairStep.RenewAddress)).ConfigureAwait(false)
                    || await Step(nameof(RepairStep.RestartAdapter)).ConfigureAwait(false);
                break;

            case NetLayer.Router:
                await Step(nameof(RepairStep.RestartAdapter)).ConfigureAwait(false);
                break;

            case NetLayer.Dns:
                if (!await Step(nameof(RepairStep.FlushDns)).ConfigureAwait(false)
                    && await fastestDnsTweak().ConfigureAwait(false) is { } tweak)
                {
                    progress.Report(Strings.Get("problem.step.SwitchDns") + "…");
                    var ok = true;
                    try
                    {
                        await applyTweak(tweak).ConfigureAwait(false);
                    }
                    catch (Exception e) when (e is not OutOfMemoryException)
                    {
                        ok = false;
                    }

                    steps.Add(("SwitchDns", ok));
                    sample = await Task.Run(probe).ConfigureAwait(false);
                }

                break;

            // No adapter connected, or the line beyond the router: nothing on this PC to repair.
            default:
                break;
        }

        return new RepairReport(found, steps, sample.Down is null, admin);
    }
}

/// <summary>
/// The Watcher tab's facts: what the watcher wrote down, what Windows' event log recorded,
/// whether the watcher is running, and the last repair. Read again on every visit; the
/// watcher's file is a few kilobytes and the event log query takes a fraction of a second.
/// </summary>
public sealed class LiveProblemFacts(
    ISettingsHostForWatch settings,
    Func<string, string?, Task<NetworkRepairResult>> runRepair,
    Func<string, Task> applyTweak) : ITestingFactsSource
{
    private RepairReport? _lastRepair;

    public Task<SystemFacts> ReadAsync(CancellationToken cancel) => Task.Run(() =>
    {
        var log = WatchLog.Read(AppPaths.WatchLogPath);
        var problems = log.Problems.Concat(EventLogProblems.Read()).ToList();

        var status = !settings.WatchInBackground || !WatchControl.IsInstalled
            ? WatchControl.IsCarried ? WatchStatus.Off : WatchStatus.Unavailable
            : WatchRegistration.IsRunning() ? WatchStatus.On : WatchStatus.Stopped;

        return new SystemFacts(Problems: new ProblemFacts(problems, status, log.LastSampleUtc, _lastRepair,
            status == WatchStatus.On ? log.Now : null));
    }, cancel);

    public async Task RunTestAsync(string test, IProgress<string> progress, CancellationToken cancel)
    {
        switch (test)
        {
            case "watch-on":
                // Installed first, then remembered: a copy that could not be written is not on.
                await Task.Run(WatchControl.Install, cancel).ConfigureAwait(false);
                settings.WatchInBackground = true;
                // A moment for the watcher to start, so the page reads it as running.
                await Task.Delay(500, cancel).ConfigureAwait(false);
                break;

            case "watch-off":
                settings.WatchInBackground = false;
                await Task.Run(WatchControl.Remove, cancel).ConfigureAwait(false);
                break;

            case "repair":
                var repair = new ConnectionRepair(
                    () => WatchProbe.Network(DateTime.UtcNow),
                    runRepair,
                    FastestDnsTweakAsync,
                    applyTweak);
                _lastRepair = await repair.RunAsync(progress).ConfigureAwait(false);
                break;
        }
    }

    /// <summary>The public DNS provider that answered fastest just now, as the tweak that switches to it.</summary>
    private static Task<string?> FastestDnsTweakAsync() => Task.Run(() =>
    {
        var timings = DnsProbe.Benchmark([], TimeSpan.FromSeconds(1));
        var best = timings
            .Where(t => t.MedianMs is not null && t.Answered * 2 >= t.Asked && NetworkChecks.DnsTweaks.ContainsKey(t.Provider))
            .OrderBy(t => t.MedianMs)
            .FirstOrDefault();
        return best is null ? null : NetworkChecks.DnsTweaks[best.Provider];
    });
}

/// <summary>Where the watcher's on/off choice is kept: the app's settings.</summary>
public interface ISettingsHostForWatch
{
    bool WatchInBackground { get; set; }
}

/// <summary>
/// Installs, updates and removes the background watcher.
///
/// Nostos.exe carries the watcher inside itself (see the csproj), so there is one thing to
/// download. Installing writes it to <see cref="AppPaths.WatchDirectory"/>, a per-user folder
/// beside its log, adds it to this account's startup programs and starts it. Removing undoes all
/// three. Nothing is installed unless the user presses the button.
/// </summary>
public static class WatchControl
{
    private const string Resource = "Nostos.watch.exe";

    public static string InstalledPath => Path.Combine(AppPaths.WatchDirectory, WatchRegistration.ExeName);

    public static bool IsInstalled => File.Exists(InstalledPath);

    /// <summary>Whether this build carries a watcher to install. A plain developer build does not.</summary>
    public static bool IsCarried
    {
        get
        {
            using var carried = OpenCarried();
            return carried is not null;
        }
    }

    private static Stream? OpenCarried() => typeof(WatchControl).Assembly.GetManifestResourceStream(Resource);

    /// <summary>
    /// Writes the carried watcher out (or a newer one over an older one), registers it to start
    /// with Windows, and starts it. Throws when it cannot be written, for the page to say why.
    /// </summary>
    public static void Install()
    {
        var target = InstalledPath;
        using (var carried = OpenCarried())
        {
            if (carried is null && !File.Exists(target))
                throw new FileNotFoundException(Strings.Get("watch.unavailable.title"));

            if (carried is not null && !SameFile(carried, target))
            {
                // A running watcher holds its file open; the old one stops, the new one starts.
                WatchRegistration.Stop();
                Directory.CreateDirectory(AppPaths.WatchDirectory);
                var temp = target + ".new";
                carried.Position = 0;
                using (var file = File.Create(temp))
                    carried.CopyTo(file);
                File.Move(temp, target, overwrite: true);
            }
        }

        WatchRegistration.Register(target);
        WatchRegistration.Start(target);
    }

    /// <summary>Stops it, takes it out of the startup programs, and deletes it. Its log stays, for the list.</summary>
    public static void Remove()
    {
        WatchRegistration.Unregister();
        WatchRegistration.Stop();
        try
        {
            if (Directory.Exists(AppPaths.WatchDirectory))
                Directory.Delete(AppPaths.WatchDirectory, recursive: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // Still closing. It is out of the startup programs and stopped, which is what counts;
            // the next install writes over it.
        }
    }

    /// <summary>
    /// At start, for a user who installed it: the copy brought up to this version of the app,
    /// registered again, and started if it is not running. Never installs it otherwise.
    /// </summary>
    public static void Refresh()
    {
        try
        {
            if (IsInstalled)
                Install();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            // The tab reads the real state, so a failure here shows there as "not running".
        }
    }

    private static bool SameFile(Stream carried, string path)
    {
        if (!File.Exists(path))
            return false;

        using var installed = File.OpenRead(path);
        if (installed.Length != carried.Length)
            return false;

        carried.Position = 0;
        return System.Security.Cryptography.SHA256.HashData(carried)
            .AsSpan()
            .SequenceEqual(System.Security.Cryptography.SHA256.HashData(installed));
    }
}
