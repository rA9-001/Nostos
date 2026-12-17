using System.Globalization;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;

namespace Nostos.App.ViewModels;

/// <summary>One figure on the Watcher tab: what it is, its value, and a line under it.</summary>
public sealed record WatchTile(string Label, string Value, string Detail, bool IsBad, bool IsWarning);

/// <summary>One look in the ping history: a bar as tall as the answer took, or a red one for no answer.</summary>
public sealed record PingBar(double Height, bool IsLost, string Tip);

/// <summary>
/// The top of the Watcher tab. Without the watcher: what it would do, and the button that
/// installs it. With it: whether it is running, its latest figures, and the last hour of pings.
///
/// The list of what went wrong sits under this panel on the same page. Windows' own records are
/// in that list whether the watcher is installed or not, since reading them costs nothing.
/// </summary>
public sealed class WatchPanelViewModel : ObservableObject
{
    /// <summary>How often the open tab re-reads the watcher's file. It writes once a minute.</summary>
    public static readonly TimeSpan LiveInterval = TimeSpan.FromSeconds(20);

    public const double BarMax = 56;

    private readonly Func<WatchNow?>? _readNow;
    private CancellationTokenSource? _live;
    private WatchStatus _status = WatchStatus.Off;
    private WatchNow? _now;
    private bool _read;

    /// <param name="runTest">Runs "watch-on" or "watch-off" through the page, which then reads again.</param>
    /// <param name="readNow">Reads the watcher's latest figures while the tab is open; null under a test.</param>
    public WatchPanelViewModel(Func<string, Task> runTest, Func<WatchNow?>? readNow = null)
    {
        _readNow = readNow;
        InstallCommand = new AsyncCommand(() => runTest("watch-on"));
        RemoveCommand = new AsyncCommand(() => runTest("watch-off"));
    }

    public AsyncCommand InstallCommand { get; }
    public AsyncCommand RemoveCommand { get; }

    public WatchStatus Status => _status;

    public bool ShowInstall => _read && _status == WatchStatus.Off;
    public bool ShowUnavailable => _read && _status == WatchStatus.Unavailable;
    public bool ShowStopped => _read && _status == WatchStatus.Stopped;
    public bool ShowRunning => _read && _status == WatchStatus.On;
    public bool IsInstalled => _status is WatchStatus.On or WatchStatus.Stopped;

    /// <summary>"Watching · last look at 10:41", or that the first look is still to come.</summary>
    public string RunningText => _now is { } now
        ? Strings.Format("watch.running", now.Utc.ToLocalTime().ToString("t", CultureInfo.CurrentCulture))
        : Strings.Get("watch.running.first");

    public IReadOnlyList<WatchTile> Tiles { get; private set; } = [];

    public bool HasTiles => ShowRunning && Tiles.Count > 0;

    public IReadOnlyList<PingBar> Bars { get; private set; } = [];

    public bool HasBars => ShowRunning && Bars.Count > 1;

    /// <summary>The heading over the list: with the watcher, everything; without it, only what Windows recorded.</summary>
    public string ListHeading => Strings.Get(_status == WatchStatus.On ? "watch.list.all" : "watch.list.windows");

    public bool ShowListHeading => _read;

    /// <summary>The page read the machine: the watcher's state and figures from it.</summary>
    public void Update(ProblemFacts? facts)
    {
        _read = true;
        _status = facts?.Watch ?? WatchStatus.Unavailable;
        _now = facts?.Now;
        Build();
    }

    /// <summary>The tab is open: its figures follow the watcher's file. Closed: nothing is read.</summary>
    public void SetActive(bool active)
    {
        _live?.Cancel();
        _live = null;
        if (!active || _readNow is null)
            return;

        var stop = _live = new CancellationTokenSource();
        _ = LiveAsync(stop.Token);
    }

    private async Task LiveAsync(CancellationToken stop)
    {
        try
        {
            while (true)
            {
                await Task.Delay(LiveInterval, stop).ConfigureAwait(true);
                if (_status != WatchStatus.On)
                    continue;

                var now = await Task.Run(_readNow!, stop).ConfigureAwait(true);
                if (now is not null && now != _now)
                {
                    _now = now;
                    Build();
                }
            }
        }
        catch (OperationCanceledException)
        {
            // The tab was left.
        }
    }

    public void RefreshText() => Build();

    private void Build()
    {
        Tiles = _now is { } now ? MakeTiles(now) : [];
        Bars = _now is { } n ? MakeBars(n) : [];
        Raise(null);
    }

    private static string Number(double value, string format = "0") => value.ToString(format, CultureInfo.CurrentCulture);

    /// <summary>The four figures: the connection, packet loss, memory, and the drive Windows is on.</summary>
    public static IReadOnlyList<WatchTile> MakeTiles(WatchNow now)
    {
        var tiles = new List<WatchTile>();

        // The connection: how fast it answers, against what is normal for this line.
        if (now.Down is { } down)
        {
            tiles.Add(new WatchTile(Strings.Get("watch.tile.ping"), Strings.Get("watch.tile.ping.down"),
                Strings.Get("problem.layer." + down), IsBad: true, IsWarning: false));
        }
        else if (now.PingMs is { } ms)
        {
            var slow = now.NormalMs is { } normal && ms > normal * 2 + 30;
            tiles.Add(new WatchTile(Strings.Get("watch.tile.ping"), Number(ms) + " ms",
                now.NormalMs is { } n ? Strings.Format("watch.tile.ping.normal", Number(n)) : Strings.Get("watch.tile.ping.learning"),
                IsBad: false, IsWarning: slow));
        }

        if (now.LossPercent is { } loss)
        {
            tiles.Add(new WatchTile(Strings.Get("watch.tile.loss"), Number(loss, "0.#") + " %", Strings.Get("watch.tile.loss.detail"),
                IsBad: loss >= WatchRules.LossOpenPercent, IsWarning: loss >= WatchRules.LossClosePercent));
        }

        if (now.MemoryPercent > 0)
        {
            tiles.Add(new WatchTile(Strings.Get("watch.tile.memory"), now.MemoryPercent + " %", Strings.Get("watch.tile.memory.detail"),
                IsBad: now.MemoryPercent >= WatchRules.MemoryHighPercent, IsWarning: now.MemoryPercent >= WatchRules.MemoryClearPercent));
        }

        if (now.TotalGb > 0)
        {
            var total = now.TotalGb >= 1000 ? Number(now.TotalGb / 1000, "0.#") + " TB" : Number(now.TotalGb) + " GB";
            tiles.Add(new WatchTile(Strings.Format("watch.tile.drive", now.Drive),
                Number(now.FreeGb, now.FreeGb < 100 ? "0.#" : "0") + " GB",
                Strings.Format("watch.tile.drive.detail", total),
                IsBad: now.FreeGb < WatchRules.DiskLowGb, IsWarning: now.FreeGb < WatchRules.DiskLowGb + 5));
        }

        return tiles;
    }

    /// <summary>
    /// The last hour of pings as bars, scaled to the slowest answer or to twice normal, whichever
    /// is more, so a calm hour stays low and a spike stands out.
    /// </summary>
    public static IReadOnlyList<PingBar> MakeBars(WatchNow now)
    {
        var answered = now.Pings.Where(p => p is not null).Select(p => p!.Value).ToList();
        var top = Math.Max(answered.Count > 0 ? answered.Max() : 0, Math.Max((now.NormalMs ?? 0) * 2, 20));

        return [.. now.Pings.Select(p => p is { } ms
            ? new PingBar(Math.Max(3, ms / top * BarMax), false, Number(ms) + " ms")
            : new PingBar(BarMax, true, Strings.Get("watch.bars.lost")))];
    }
}
