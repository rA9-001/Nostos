using System.Text.RegularExpressions;
using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;

namespace Nostos.App.Tests;

/// <summary>
/// The System check tab, over machines that exist only in memory: nothing here reads this PC
/// or opens a settings page.
/// </summary>
public sealed class SystemCheckTabTests : IDisposable
{
    public SystemCheckTabTests() => Strings.Language = Language.English;

    public void Dispose() => Strings.Language = Language.English;

    private const long Gb = 1024L * 1024 * 1024;
    private const string Nvidia = @"PCI\VEN_10DE&DEV_2484&SUBSYS_146B10DE&REV_A1";

    /// <summary>One thing to fix (memory below its rating), one to consider (GPU scheduling off), the rest fine.</summary>
    private static SystemFacts Machine(bool gameMode = true) => new(
        Memory: new MemoryFacts(
        [
            new MemoryModule("ChannelA-DIMM1", 16 * Gb, 2933, 2933, 0x1A, "04EF", "TEAMGROUP-UD4-3200"),
            new MemoryModule("ChannelB-DIMM1", 16 * Gb, 2933, 2933, 0x1A, "04EF", "TEAMGROUP-UD4-3200"),
        ], 32 * Gb, true),
        Displays: [new DisplayFacts(@"\\.\DISPLAY1", "NVIDIA GeForce RTX 3070", Nvidia, true, 2560, 1440, 144, 144)],
        Gpus: [new GpuFacts("NVIDIA GeForce RTX 3070", Nvidia + @"\4&1", 16, 16, 4, 4, new DateOnly(2026, 8, 20), "32.0.16.1656")],
        Power: new PowerFacts(new Guid("381b4222-f694-41f0-9685-ff5bb260df2e"), "Balanced", false, false),
        Drives: [new DriveFacts(@"C:\", false, 1000 * Gb, 300 * Gb, true)],
        Libraries: [],
        Windows: new WindowsFacts(gameMode, false, false, true, 26200));

    private sealed class FakeFacts(SystemFacts facts) : ISystemFactsSource
    {
        public int Reads { get; private set; }

        public SystemFacts Facts { get; set; } = facts;

        public Exception? Fails { get; set; }

        public Task<SystemFacts> ReadAsync(CancellationToken cancel)
        {
            Reads++;
            return Fails is { } e ? Task.FromException<SystemFacts>(e) : Task.FromResult(Facts);
        }
    }

    private sealed class FakeLauncher : ICheckLauncher
    {
        public List<CheckAction> Opened { get; } = [];

        public void Open(CheckAction action) => Opened.Add(action);
    }

    private static (SystemCheckViewModel Tab, FakeFacts Source, FakeLauncher Launcher, List<string> Tweaks) Build(SystemFacts? facts = null)
    {
        var source = new FakeFacts(facts ?? Machine());
        var launcher = new FakeLauncher();
        var tweaks = new List<string>();
        var tab = new SystemCheckViewModel(tweaks.Add, source, launcher, () => new DateTime(2026, 12, 11, 18, 30, 0));
        return (tab, source, launcher, tweaks);
    }

    [Fact]
    public async Task The_machine_is_read_when_the_tab_is_first_shown_and_not_before_or_again()
    {
        var (tab, source, _, _) = Build();
        Assert.Equal(0, source.Reads);
        Assert.False(tab.ShowResults);
        Assert.Equal("Check this PC", tab.CheckLabel);

        tab.IsActive = true;
        await tab.Checked;
        tab.IsActive = false;
        tab.IsActive = true;

        Assert.Equal(1, source.Reads);
        Assert.True(tab.ShowResults);
        Assert.Equal("Check again", tab.CheckLabel);

        await tab.CheckCommand.ExecuteAsync(null);
        Assert.Equal(2, source.Reads);
    }

    [Fact]
    public async Task The_summary_counts_what_to_fix_and_what_to_consider()
    {
        var (tab, _, _, _) = Build();
        await tab.CheckCommand.ExecuteAsync(null);

        Assert.Equal(1, tab.ProblemCount);
        Assert.Equal(1, tab.ConsiderCount);
        Assert.Equal("1 to fix · 1 to consider · 11 fine", tab.SummaryText);
        Assert.Equal("Checked at " + new DateTime(2026, 12, 11, 18, 30, 0).ToString("t"), tab.LastCheckedText);
    }

    [Fact]
    public async Task A_problem_opens_with_its_explanation_showing_and_says_what_to_do()
    {
        var (tab, _, _, _) = Build();
        await tab.CheckCommand.ExecuteAsync(null);

        var first = tab.Rows[0];
        Assert.True(first.IsProblem);
        Assert.True(first.IsOpen);
        Assert.Equal("Memory speed", first.Title);
        Assert.Equal("DDR4 running at 2933 MT/s; it is rated for 3200 MT/s.", first.Finding);
        Assert.True(first.HasFix);
        Assert.Contains("XMP", first.Fix, StringComparison.Ordinal);

        Assert.All(tab.Rows.Where(r => r.IsGood), r => Assert.False(r.IsOpen));
    }

    [Fact]
    public async Task A_row_left_open_stays_open_after_checking_again()
    {
        var (tab, _, _, _) = Build();
        await tab.CheckCommand.ExecuteAsync(null);

        var refresh = tab.Rows.Single(r => r.Result.Id == "display.refresh");
        await tab.ToggleCommand.ExecuteAsync(refresh);
        Assert.True(refresh.IsOpen);
        Assert.Equal("Hide", refresh.ToggleLabel);

        await tab.CheckCommand.ExecuteAsync(null);

        Assert.True(tab.Rows.Single(r => r.Result.Id == "display.refresh").IsOpen);
    }

    [Fact]
    public async Task A_settings_button_opens_that_page_and_a_tweak_button_goes_to_the_tweak()
    {
        var full = Machine(gameMode: false) with { Drives = [new DriveFacts(@"C:\", false, 1000 * Gb, 10 * Gb, true)] };
        var (tab, source, launcher, tweaks) = Build(full);
        await tab.CheckCommand.ExecuteAsync(null);

        var space = tab.Rows.Single(r => r.Result.Id == "storage.free");
        Assert.Equal("Open storage settings", space.ActionLabel);
        await tab.RunActionCommand.ExecuteAsync(space);
        Assert.Equal("ms-settings:storagesense", Assert.Single(launcher.Opened).Target);

        var gameMode = tab.Rows.Single(r => r.Result.Id == "windows.gamemode");
        Assert.Equal("Show on the Tweaks page", gameMode.ActionLabel);
        await tab.RunActionCommand.ExecuteAsync(gameMode);
        Assert.Equal(["shell.game-mode"], tweaks);
        Assert.Single(launcher.Opened);

        var memory = tab.Rows.Single(r => r.Result.Id == "memory.speed");
        Assert.False(memory.HasAction);   // a BIOS switch: nothing on this PC to open
        Assert.Equal(1, source.Reads);
    }

    [Fact]
    public async Task A_check_that_fails_says_why_and_can_be_tried_again()
    {
        var (tab, source, _, _) = Build();
        source.Fails = new InvalidOperationException("firmware table unavailable");

        await tab.CheckCommand.ExecuteAsync(null);

        Assert.True(tab.HasError);
        Assert.Contains("firmware table unavailable", tab.Error, StringComparison.Ordinal);
        Assert.True(tab.CheckCommand.CanExecute(null));

        source.Fails = null;
        await tab.CheckCommand.ExecuteAsync(null);
        Assert.False(tab.HasError);
        Assert.True(tab.ShowResults);
    }

    [Fact]
    public async Task Changing_language_rewrites_every_row_without_reading_the_machine_again()
    {
        var (tab, source, _, _) = Build();
        await tab.CheckCommand.ExecuteAsync(null);

        Strings.Language = Language.German;
        tab.RefreshText();

        Assert.Equal("Speichertakt", tab.Rows[0].Title);
        Assert.Equal("Beheben", tab.Rows[0].StatusText);
        Assert.StartsWith("1 zu beheben", tab.SummaryText, StringComparison.Ordinal);
        Assert.Equal(1, source.Reads);
    }

    [Fact]
    public async Task Nothing_to_fix_is_said_in_so_many_words()
    {
        var healthy = Machine() with
        {
            Memory = Machine().Memory! with
            {
                Modules =
                [
                    new MemoryModule("A", 16 * Gb, 3200, 3200, 0x1A, null, "TEAMGROUP-UD4-3200"),
                    new MemoryModule("B", 16 * Gb, 3200, 3200, 0x1A, null, "TEAMGROUP-UD4-3200"),
                ],
            },
            Windows = new WindowsFacts(true, false, true, false, 26200),
            Backup = new BackupFacts(["Desktop", "Documents", "Pictures"], false, null, []),
        };

        var (tab, _, _, _) = Build(healthy);
        await tab.CheckCommand.ExecuteAsync(null);

        Assert.Equal("Nothing to fix. 15 checks, all fine.", tab.SummaryText);
    }

    [Fact]
    public async Task The_security_page_is_the_same_page_over_its_own_rules_and_texts()
    {
        var facts = Machine() with { Security = new SecurityFacts(AntivirusOk: false, FirewallOk: true) };
        var launcher = new FakeLauncher();
        var page = new SystemCheckViewModel(_ => { }, new FakeFacts(facts), launcher, page: CheckPage.Security);

        await page.CheckCommand.ExecuteAsync(null);

        Assert.Equal("Security", page.Heading);
        Assert.Contains("never turns a protection off", page.Blurb, StringComparison.Ordinal);
        Assert.All(page.Rows, r => Assert.StartsWith("security.", r.Result.Id, StringComparison.Ordinal));
        Assert.Equal("Antivirus", page.Rows[0].Title);
        Assert.True(page.Rows[0].IsOpen);

        await page.RunActionCommand.ExecuteAsync(page.Rows[0]);
        Assert.Equal("windowsdefender://threat", Assert.Single(launcher.Opened).Target);
    }

    // ------------------------------------------------------------------ in the window

    [Fact]
    public async Task Show_on_the_Tweaks_tab_selects_that_tweak_there()
    {
        var launcher = new FakeLauncher();
        var backend = new FakeBackend();
        backend.Statuses.Add(FakeBackend.Tweak("mmcss.system-responsiveness"));
        backend.Statuses.Add(FakeBackend.Tweak("shell.game-mode"));
        var window = new MainWindowViewModel(backend, systemFacts: new FakeFacts(Machine(gameMode: false)), checkLauncher: launcher);
        await window.InitialiseAsync();
        Assert.Equal(MainWindowViewModel.WelcomeTab, window.SelectedTab);

        await window.SystemCheck.CheckCommand.ExecuteAsync(null);
        var gameMode = window.SystemCheck.Rows.Single(r => r.Result.Id == "windows.gamemode");
        await window.SystemCheck.RunActionCommand.ExecuteAsync(gameMode);

        Assert.Equal(MainWindowViewModel.TweaksTab, window.SelectedTab);
        Assert.Equal("shell.game-mode", window.SearchText);
        Assert.Equal("shell.game-mode", window.SelectedTweak?.Id);
        Assert.Contains(window.Tweaks, t => t.Id == "shell.game-mode");
        Assert.Empty(launcher.Opened);
    }

    [Fact]
    public async Task The_welcome_page_says_what_the_checks_found_and_opens_the_page_it_is_about()
    {
        var facts = new FakeFacts(Machine() with { Security = new SecurityFacts(AntivirusOk: true) });
        var window = new MainWindowViewModel(new FakeBackend(), systemFacts: facts);
        var card = window.Welcome.Cards[0];
        Assert.Equal("Reading this PC…", card.Status);

        await window.Welcome.LoadAsync();
        await window.Welcome.LoadAsync();
        Assert.Equal(3, facts.Reads);   // one each for the three pages it sums up, and not again

        Assert.Equal("1 to fix", card.Status);
        Assert.Equal("Memory speed", card.Detail);
        Assert.Equal("Danger", card.BrushKey);
        Assert.Equal("All good", window.Welcome.Cards[1].Status);
        Assert.Equal("300 GB free", window.Welcome.Cards[2].Status);

        await window.Welcome.OpenCommand.ExecuteAsync(card);
        Assert.Equal(MainWindowViewModel.SystemCheckTab, window.SelectedTab);

        Strings.Language = Language.German;
        window.Welcome.RefreshText();
        Assert.Equal("1 zu beheben", card.Status);
    }

    [Fact]
    public async Task The_health_score_waits_for_all_three_pages_and_lists_what_would_raise_it_first()
    {
        var window = new MainWindowViewModel(new FakeBackend(), systemFacts: new FakeFacts(Machine()));
        Assert.False(window.Welcome.ShowHealth);

        await window.Welcome.LoadAsync();

        Assert.True(window.Welcome.ShowHealth);
        Assert.InRange(window.Welcome.Health!.Value, 0, 100 - HealthScore.ProblemWeight);
        var first = window.Welcome.HealthItems[0];
        Assert.Equal(("Memory speed", true, "System check"), (first.Title, first.IsProblem, first.PageName));
        Assert.InRange(window.Welcome.HealthItems.Count, 1, WelcomeViewModel.MaxHealthItems);

        await window.Welcome.OpenCommand.ExecuteAsync(first);
        Assert.Equal(MainWindowViewModel.SystemCheckTab, window.SelectedTab);
    }

    [Fact]
    public void Every_page_is_where_the_code_that_opens_it_thinks_it_is()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Nostos.slnx")))
            directory = directory.Parent;

        var markup = File.ReadAllText(Path.Combine(directory!.FullName, "src", "Nostos.App", "Views", "MainWindow.axaml"));
        var tabs = Regex.Matches(markup, @"<TabItem Header=""\{loc:Tr tab\.(\w+)\}""([^>]*)>").ToList();

        Assert.Equal(
            ["home", "problems", "check", "tweaks", "profiles", "startup", "network", "securityprivacy", "privacy", "games", "nvidia", "updates", "appsstorage", "cleanup", "history"],
            tabs.Select(t => t.Groups[1].Value));
        Assert.Equal("problems", tabs[MainWindowViewModel.ProblemsTab].Groups[1].Value);
        Assert.Equal("check", tabs[MainWindowViewModel.SystemCheckTab].Groups[1].Value);
        Assert.Equal("tweaks", tabs[MainWindowViewModel.TweaksTab].Groups[1].Value);
        Assert.Equal("profiles", tabs[MainWindowViewModel.ProfilesTab].Groups[1].Value);
        Assert.Equal("startup", tabs[MainWindowViewModel.StartupTab].Groups[1].Value);
        Assert.Equal("network", tabs[MainWindowViewModel.NetworkTab].Groups[1].Value);
        Assert.Equal("securityprivacy", tabs[MainWindowViewModel.SecurityTab].Groups[1].Value);
        Assert.Equal("privacy", tabs[MainWindowViewModel.PrivacyTab].Groups[1].Value);
        Assert.Equal("games", tabs[MainWindowViewModel.GamesTab].Groups[1].Value);
        Assert.Equal("nvidia", tabs[MainWindowViewModel.NvidiaTab].Groups[1].Value);
        Assert.Equal("updates", tabs[MainWindowViewModel.UpdatesTab].Groups[1].Value);
        Assert.Equal("appsstorage", tabs[MainWindowViewModel.AppsTab].Groups[1].Value);
        Assert.Equal("cleanup", tabs[MainWindowViewModel.CleanupTab].Groups[1].Value);

        // Bound, the first page was deselected at startup and came up empty.
        Assert.DoesNotContain("IsSelected", tabs[0].Groups[2].Value, StringComparison.Ordinal);
    }

    /// <summary>The Network page's facts, with its speed test that only runs on request.</summary>
    private sealed class FakeNetwork : ITestingFactsSource
    {
        private SpeedTestResult? _speed;

        public int Reads { get; private set; }
        public int Tests { get; private set; }

        public TcpStackFacts Tcp { get; set; } = new("restricted", "ctcp", true, []);

        public Task<SystemFacts> ReadAsync(CancellationToken cancel)
        {
            Reads++;
            return Task.FromResult(new SystemFacts(Network: new NetworkFacts(
                new NetworkConnection("Ethernet", "Realtek", LinkKind.Wired, 1000, 1500, null, "192.168.2.1", ["1.1.1.1"]),
                new PingStats("192.168.2.1", 20, 20, 0.5, 0.1, 1), new PingStats("1.1.1.1", 20, 20, 11, 0.2, 12),
                [new DnsTiming("cloudflare", "1.1.1.1", true, 11, 20, 20)], 1492, Tcp, _speed)));
        }

        public Task RunTestAsync(string test, IProgress<string> progress, CancellationToken cancel)
        {
            Tests++;
            progress.Report("Downloading");
            _speed = new SpeedTestResult(268, 43, 11, 12, 73);
            return Task.CompletedTask;
        }
    }

    [Fact]
    public async Task The_network_page_offers_its_fixes_as_one_optimize_button_and_applies_each_as_a_tweak()
    {
        var source = new FakeNetwork();
        var applied = new List<string>();
        var page = new SystemCheckViewModel(_ => { }, source, new FakeLauncher(), page: CheckPage.Network,
            applyTweak: id =>
            {
                applied.Add(id);
                source.Tcp = new TcpStackFacts("normal", "cubic", true, []);
                return Task.CompletedTask;
            });

        page.IsActive = true;
        await page.Checked;

        Assert.Equal("Network", page.Heading);
        Assert.True(page.HasTurnOff);
        Assert.Equal("Optimize (2)", page.TurnOffAllText);
        Assert.Equal("Fix", page.Rows.Single(r => r.Result.Id == "network.autotuning").ActionLabel);

        await page.TurnAllOffCommand.ExecuteAsync(null);

        Assert.Equal(["network.tcp-autotuning-normal", "network.congestion-cubic"], applied);
        Assert.False(page.HasTurnOff);
        Assert.Equal(2, source.Reads);
    }

    [Fact]
    public async Task The_speed_test_runs_only_when_asked_and_its_result_joins_the_page()
    {
        var source = new FakeNetwork();
        var page = new SystemCheckViewModel(_ => { }, source, new FakeLauncher(), page: CheckPage.Network);
        page.IsActive = true;
        await page.Checked;

        var load = page.Rows.Single(r => r.Result.Id == "network.load");
        Assert.Equal(0, source.Tests);
        Assert.Equal("Run speed test", load.ActionLabel);

        await page.RunActionCommand.ExecuteAsync(load);

        Assert.Equal(1, source.Tests);
        Assert.Equal(2, source.Reads);
        var measured = page.Rows.Single(r => r.Result.Id == "network.load");
        Assert.Equal("bloat", measured.Result.Outcome);
        Assert.Contains("grade C", measured.Finding, StringComparison.Ordinal);
        Assert.Equal("Measuring your connection…", page.CheckingText);
    }

    [Fact]
    public void A_word_that_has_to_be_translated_is_passed_as_a_key_and_read_in_the_current_language()
    {
        var row = new CheckRowViewModel(new CheckResult("network.dns", CheckStatus.Good, "fast", ["@network.dns.router", "3", "Cloudflare", "11"]));
        Assert.StartsWith("your router answers in 3 ms", row.Finding, StringComparison.Ordinal);
        Strings.Language = Language.German;
        Assert.StartsWith("dein Router antwortet in 3 ms", row.Finding, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_problem_sends_the_reader_to_the_page_that_deals_with_it()
    {
        var facts = new FakeFacts(new SystemFacts(Problems: new ProblemFacts(
            [new Nostos.Core.Watch.Problem(Nostos.Core.Watch.ProblemKinds.DiskLow, DateTime.UtcNow, null, ["C:", "12"])],
            WatchStatus.On, DateTime.UtcNow)));
        await using var backend = new FakeBackend();
        var window = new MainWindowViewModel(backend, systemFacts: facts, checkLauncher: new FakeLauncher());

        await window.Problems.EnsureCheckedAsync();
        var low = window.Problems.Rows.Single(r => r.Result.Id == "problem.disk.low");
        Assert.Equal("Free up space", low.ActionLabel);

        await window.Problems.RunActionCommand.ExecuteAsync(low);
        Assert.Equal(MainWindowViewModel.CleanupTab, window.SelectedTab);
    }

    [Fact]
    public void Every_tweak_a_check_points_at_is_in_the_catalog()
    {
        var targets = new[] { "shell.game-mode", "gamedvr.user-capture-off", "graphics.hags", "security.lsa-protection", "security.remote-desktop-off" };
        var catalog = Nostos.Tweaks.CatalogFactory.CreateAll().Select(t => t.Metadata.Id).ToHashSet();

        Assert.All(targets, id => Assert.Contains(id, catalog));
    }
}
