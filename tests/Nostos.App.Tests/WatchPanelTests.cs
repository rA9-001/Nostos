using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Core.Settings;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;

namespace Nostos.App.Tests;

/// <summary>The Watcher tab's panel: install it when it is not there, its figures when it is.</summary>
public sealed class WatchPanelTests
{
    public WatchPanelTests() => Strings.Language = Language.English;

    private static readonly DateTime T0 = new(2026, 12, 17, 12, 0, 0, DateTimeKind.Utc);

    private static readonly WatchNow Healthy = new(T0, null, 12, 11, 0, 61, "C:", 46.2, 1000, [11, 12, null, 40]);

    /// <summary>A watcher that is installed when the page says so, and the tests the page ran.</summary>
    private sealed class FakeWatch(WatchStatus status) : ITestingFactsSource
    {
        public WatchStatus Status { get; private set; } = status;
        public List<string> Tests { get; } = [];

        public Task<SystemFacts> ReadAsync(CancellationToken cancel) => Task.FromResult(new SystemFacts(Problems: new ProblemFacts(
            [new Problem(ProblemKinds.AppCrash, T0, T0, ["game.exe"])], Status, T0, null, Status == WatchStatus.On ? Healthy : null)));

        public Task RunTestAsync(string test, IProgress<string> progress, CancellationToken cancel)
        {
            Tests.Add(test);
            Status = test == "watch-on" ? WatchStatus.On : WatchStatus.Off;
            return Task.CompletedTask;
        }
    }

    private static SystemCheckViewModel Page(FakeWatch watch)
        => new(_ => { }, watch, page: CheckPage.Problems, now: () => T0.ToLocalTime());

    [Fact]
    public async Task Without_the_watcher_the_tab_offers_to_install_it_and_still_lists_what_Windows_recorded()
    {
        var page = Page(new FakeWatch(WatchStatus.Off));
        await page.EnsureCheckedAsync();

        var panel = page.Watch!;
        Assert.True(panel.ShowInstall);
        Assert.False(panel.ShowRunning);
        Assert.Equal("What Windows recorded", panel.ListHeading);
        Assert.Equal(["problem.app.crash"], page.Rows.Select(r => r.Result.Id));
    }

    [Fact]
    public async Task Installing_it_runs_through_the_page_which_then_shows_its_figures()
    {
        var watch = new FakeWatch(WatchStatus.Off);
        var page = Page(watch);
        await page.EnsureCheckedAsync();

        await page.Watch!.InstallCommand.ExecuteAsync(null);

        Assert.Equal(["watch-on"], watch.Tests);
        Assert.True(page.Watch.ShowRunning);
        Assert.False(page.Watch.ShowInstall);
        Assert.Equal(["12 ms", "0 %", "61 %", "46.2 GB"], page.Watch.Tiles.Select(t => t.Value));
        Assert.Equal("What went wrong", page.Watch.ListHeading);

        await page.Watch.RemoveCommand.ExecuteAsync(null);
        Assert.Equal(["watch-on", "watch-off"], watch.Tests);
        Assert.True(page.Watch.ShowInstall);
    }

    [Fact]
    public void A_connection_that_is_down_says_where_it_broke()
    {
        var tile = WatchPanelViewModel.MakeTiles(Healthy with { Down = "router", PingMs = null })[0];
        Assert.Equal(("No connection", "the router does not answer", true), (tile.Value, tile.Detail, tile.IsBad));
    }

    [Fact]
    public void Figures_past_the_watchers_own_lines_are_marked()
    {
        var tiles = WatchPanelViewModel.MakeTiles(Healthy with { LossPercent = 12, MemoryPercent = 96, FreeGb = 9 });
        Assert.True(tiles[1].IsBad);
        Assert.True(tiles[2].IsBad);
        Assert.True(tiles[3].IsBad);
        Assert.False(tiles[0].IsBad);
    }

    [Fact]
    public void The_ping_history_shows_a_lost_look_as_a_full_red_bar_and_scales_to_the_slowest()
    {
        var bars = WatchPanelViewModel.MakeBars(Healthy);
        Assert.Equal(4, bars.Count);
        Assert.True(bars[2].IsLost);
        Assert.Equal(WatchPanelViewModel.BarMax, bars[3].Height);
        Assert.True(bars[0].Height < bars[3].Height);
        Assert.Equal("40 ms", bars[3].Tip);
    }

    private sealed class Store(AppSettings settings) : ISettingsStore
    {
        public AppSettings Settings { get; private set; } = settings;

        public AppSettings Load() => Settings;

        public bool Save(AppSettings updated)
        {
            Settings = updated;
            return true;
        }
    }

    [Fact]
    public async Task The_first_launch_asks_once_whether_to_install_the_watcher()
    {
        var store = new Store(new AppSettings());
        var window = new MainWindowViewModel(new FakeBackend(), systemFacts: new FakeWatch(WatchStatus.Off), store: store);
        Assert.False(window.Welcome.ShowWatchOffer);   // nothing read yet

        await window.Welcome.LoadAsync();
        Assert.True(window.Welcome.ShowWatchOffer);

        // "Not now" is an answer, kept, and not asked again.
        await window.Welcome.SkipWatchCommand.ExecuteAsync(null);
        Assert.False(window.Welcome.ShowWatchOffer);
        Assert.False(store.Settings.WatchInBackground);
    }

    [Fact]
    public async Task Installing_from_the_offer_installs_it_and_the_offer_goes()
    {
        var watch = new FakeWatch(WatchStatus.Off);
        var window = new MainWindowViewModel(new FakeBackend(), systemFacts: watch, store: new Store(new AppSettings()));
        await window.Welcome.LoadAsync();

        await window.Welcome.InstallWatchCommand.ExecuteAsync(null);

        Assert.Equal(["watch-on"], watch.Tests);
        Assert.False(window.Welcome.ShowWatchOffer);
    }

    [Fact]
    public async Task Nothing_is_offered_when_there_is_no_watcher_to_install_or_it_is_installed()
    {
        foreach (var status in new[] { WatchStatus.Unavailable, WatchStatus.On, WatchStatus.Stopped })
        {
            var window = new MainWindowViewModel(new FakeBackend(), systemFacts: new FakeWatch(status), store: new Store(new AppSettings()));
            await window.Welcome.LoadAsync();
            Assert.False(window.Welcome.ShowWatchOffer);
        }
    }

    [Fact]
    public void Quick_fixes_are_on_and_alerts_off_until_the_user_chooses_and_each_choice_is_saved_at_once()
    {
        var store = new MemoryWatchSettingsStore();
        var panel = new WatchPanelViewModel(_ => Task.CompletedTask, store: store);
        Assert.True(panel.FixQuick);
        Assert.False(panel.AlertsOn);

        panel.FixDeeper = true;
        panel.AlertsOn = true;

        Assert.Equal(new WatchSettings(true, FixLevel.Deeper, "en", SwitchDns: true), store.Current);
        Assert.False(panel.FixQuick);

        panel.FixOff = true;
        Assert.Equal(FixLevel.Off, store.Current.Fixes);
    }

    [Fact]
    public void Switching_DNS_is_its_own_choice_and_is_saved_with_the_rest()
    {
        var store = new MemoryWatchSettingsStore();
        var panel = new WatchPanelViewModel(_ => Task.CompletedTask, store: store);
        Assert.True(panel.AllowDnsSwitch);

        panel.FixDeeper = true;
        panel.AllowDnsSwitch = false;

        Assert.Equal((FixLevel.Deeper, false), (store.Current.Fixes, store.Current.SwitchDns));
    }

    [Fact]
    public async Task The_example_alert_is_shown_the_way_the_watcher_shows_its_own()
    {
        var store = new MemoryWatchSettingsStore();
        var panel = new WatchPanelViewModel(_ => Task.CompletedTask, store: store);

        await panel.TestAlertCommand.ExecuteAsync(null);

        Assert.Equal("This is how Nostos alerts look", Assert.Single(store.Shown).Title);
    }

    [Fact]
    public void The_week_compares_with_last_week_once_there_is_one_and_says_which_way_it_went()
    {
        var today = DateOnly.FromDateTime(T0.ToLocalTime());
        var panel = new WatchPanelViewModel(_ => Task.CompletedTask, clock: () => T0);
        panel.Update(new ProblemFacts(
            [
                new Problem(ProblemKinds.AppCrash, T0.AddDays(-1), T0.AddDays(-1), ["game.exe"], 1),
                new Problem(ProblemKinds.AppCrash, T0.AddDays(-8), T0.AddDays(-8), ["game.exe"], 4),
            ],
            WatchStatus.On, T0, Now: Healthy,
            Days: [new WatchDay(today, 10, 10, 300), new WatchDay(today.AddDays(-8), 10, 10, 200)]));

        Assert.True(panel.HasWeek);
        var crashes = panel.Week[0];
        Assert.Equal(("Program crashes", "1", "last week 4", "Better"), (crashes.Label, crashes.Value, crashes.Compare, crashes.TrendText));

        var ping = panel.Week.Single(t => t.Label == "Average ping");
        Assert.Equal(("30 ms", "Worse"), (ping.Value, ping.TrendText));

        var fixes = panel.Week.Single(t => t.Label == "Fixed automatically");
        Assert.False(fixes.HasTrend);
    }

    [Fact]
    public void A_first_week_compares_crashes_but_not_the_watchers_own_figures()
    {
        var panel = new WatchPanelViewModel(_ => Task.CompletedTask, clock: () => T0);
        panel.Update(new ProblemFacts([], WatchStatus.On, T0, Now: Healthy,
            Days: [new WatchDay(DateOnly.FromDateTime(T0.ToLocalTime()), 10, 10, 300)]));

        Assert.Equal("last week 0", panel.Week[0].Compare);
        Assert.Equal("nothing to compare yet", panel.Week.Single(t => t.Label == "Internet dropouts").Compare);
        Assert.StartsWith("The last 7 days. Crashes compare", panel.WeekNote, StringComparison.Ordinal);
    }

    [Fact]
    public void Other_pages_have_no_watcher_panel()
        => Assert.Null(new SystemCheckViewModel(_ => { }, new FakeWatch(WatchStatus.On)).Watch);
}
