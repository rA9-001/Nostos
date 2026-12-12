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

    /// <summary>One thing to fix (memory below its rating), one to consider (Memory Integrity), the rest fine.</summary>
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
        Windows: new WindowsFacts(gameMode, false, true, true, 26200));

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
        Assert.Equal("1 to fix · 1 to consider · 12 fine", tab.SummaryText);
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
        var (tab, source, launcher, tweaks) = Build(Machine(gameMode: false));
        await tab.CheckCommand.ExecuteAsync(null);

        var integrity = tab.Rows.Single(r => r.Result.Id == "windows.memoryintegrity");
        Assert.Equal("Open Core isolation", integrity.ActionLabel);
        await tab.RunActionCommand.ExecuteAsync(integrity);
        Assert.Equal("windowsdefender://coreisolation", Assert.Single(launcher.Opened).Target);

        var gameMode = tab.Rows.Single(r => r.Result.Id == "windows.gamemode");
        Assert.Equal("Show on the Tweaks tab", gameMode.ActionLabel);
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
        };

        var (tab, _, _, _) = Build(healthy);
        await tab.CheckCommand.ExecuteAsync(null);

        Assert.Equal("Nothing to fix. 14 checks, all fine.", tab.SummaryText);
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
        Assert.Equal(MainWindowViewModel.SystemCheckTab, window.SelectedTab);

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
    public void Every_tweak_a_check_points_at_is_in_the_catalog()
    {
        var targets = new[] { "shell.game-mode", "gamedvr.user-capture-off", "graphics.hags" };
        var catalog = Nostos.Tweaks.CatalogFactory.CreateAll().Select(t => t.Metadata.Id).ToHashSet();

        Assert.All(targets, id => Assert.Contains(id, catalog));
    }

    [Fact]
    public void The_tab_positions_the_window_jumps_to_are_the_ones_in_the_layout()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Nostos.slnx")))
            directory = directory.Parent;
        Assert.NotNull(directory);

        var xaml = File.ReadAllText(Path.Combine(directory!.FullName, "src", "Nostos.App", "Views", "MainWindow.axaml"));
        var tabs = Regex.Matches(xaml, @"<TabItem Header=""\{loc:Tr (tab\.[a-z]+)\}""").Select(m => m.Groups[1].Value).ToList();

        Assert.Equal("tab.check", tabs[MainWindowViewModel.SystemCheckTab]);
        Assert.Equal("tab.tweaks", tabs[MainWindowViewModel.TweaksTab]);
    }
}
