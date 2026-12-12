using System.Text.RegularExpressions;
using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Tweaks.Native;
using Nostos.Win32.Games;
using Nostos.Win32.Services;

namespace Nostos.App.Tests;

/// <summary>
/// The Games tab, over games that exist only in memory: nothing here reads a launcher, writes a
/// setting or starts anything. What is checked is what the tab sends and what it shows.
/// </summary>
public sealed class GamesTabTests : IDisposable
{
    public GamesTabTests() => Strings.Language = Language.English;

    public void Dispose() => Strings.Language = Language.English;

    private const string Shipping = @"C:\Games\Ready Or Not\ReadyOrNot\Binaries\Win64\ReadyOrNotSteam-Win64-Shipping.exe";
    private const string Bootstrap = @"C:\Games\Ready Or Not\ReadyOrNot.exe";

    private sealed class FakeSource : IGameSource
    {
        public List<InstalledGame> Games { get; } =
        [
            new("steam:1144200", "Ready or Not", "Steam", @"C:\Games\Ready Or Not", null, 50L * 1024 * 1024 * 1024),
            new("epic:Fortnite", "Fortnite", "Epic", @"C:\Games\Fortnite", @"C:\Games\Fortnite\Fortnite.exe", 0),
        ];

        public Dictionary<(GameSetting, string), string> Values { get; } = [];

        public Dictionary<string, string> Profiles { get; } = new(StringComparer.OrdinalIgnoreCase)
        {
            ["ReadyOrNotSteam-Win64-Shipping.exe"] = "Ready or Not",
        };

        public List<string> Added { get; } = [];

        public IReadOnlyList<InstalledGame> List(IEnumerable<string> added)
        {
            Added.Clear();
            Added.AddRange(added);
            return [.. Games, .. Added.Select(a => new InstalledGame($"custom:{a}", Path.GetFileNameWithoutExtension(a), "Added",
                Path.GetDirectoryName(a)!, a, 0))];
        }

        public IReadOnlyList<ExecutableCandidate> Candidates(InstalledGame game) => game.Id == "steam:1144200"
            ? [new(Shipping, 147L * 1024 * 1024, 55), new(Bootstrap, 3L * 1024 * 1024, 14)]
            : game.Executable is { } exe ? [new(exe, 1024, 10)] : [];

        public string? BestExecutable(InstalledGame game, IReadOnlyList<ExecutableCandidate> candidates)
            => candidates.FirstOrDefault()?.Path;

        public string? Read(GameSetting setting, string executable) => Values.GetValueOrDefault((setting, executable));

        public string? NvidiaProfileOf(string fileName) => Profiles.GetValueOrDefault(fileName);

        public IconPixels? IconOf(string executable) => null;
    }

    private sealed class FakeChoices : IGameChoices
    {
        public List<string> Games { get; } = [];
        public Dictionary<string, string> Programs { get; } = [];

        public IReadOnlyList<string> AddedGames => Games;
        public void AddGame(string executable) => Games.Add(executable);
        public void RemoveAddedGame(string executable) => Games.Remove(executable);
        public string? ExecutableFor(string gameId) => Programs.GetValueOrDefault(gameId);

        public void SetExecutable(string gameId, string? executable)
        {
            if (executable is null)
                Programs.Remove(gameId);
            else
                Programs[gameId] = executable;
        }
    }

    private static async Task<(GamesViewModel Tab, FakeSource Source, FakeBackend Backend, FakeChoices Choices, List<string> Nvidia)> Build(
        IReadOnlyCollection<string>? outstanding = null, bool windowed = true)
    {
        var source = new FakeSource();
        var backend = new FakeBackend();
        var choices = new FakeChoices();
        var nvidia = new List<string>();
        var tab = new GamesViewModel(() => backend, choices, p =>
        {
            nvidia.Add(p);
            return Task.CompletedTask;
        }, source, _ => Task.FromResult(outstanding ?? []), windowed);

        tab.IsActive = true;
        await tab.Loaded;
        return (tab, source, backend, choices, nvidia);
    }

    private static GameRowViewModel Row(GamesViewModel tab, string name) => tab.Games.Single(g => g.Name == name);

    [Fact]
    public async Task The_games_are_read_when_the_tab_is_first_shown_with_the_program_that_runs_the_game()
    {
        var (tab, _, _, _, _) = await Build();

        Assert.Equal(["Fortnite", "Ready or Not"], tab.Games.Select(g => g.Name).Order());
        var ready = Row(tab, "Ready or Not");
        Assert.Equal(Shipping, ready.Executable);
        Assert.Equal("50 GB", ready.SizeText);
        Assert.Equal("Steam", ready.LauncherText);
        Assert.Equal(2, ready.Choices.Count);
        Assert.Equal("2 games · 0 with changes", tab.SummaryText);
    }

    [Fact]
    public async Task Choosing_an_option_sends_one_journalled_change_for_that_program()
    {
        var (tab, _, backend, _, _) = await Build();
        var gpu = Row(tab, "Ready or Not").Settings.Single(s => s.Setting == GameSetting.GpuPreference);

        await tab.ChooseCommand.ExecuteAsync(gpu.Options.Single(o => o.Value == "2"));

        var (id, options) = Assert.Single(backend.Applies);
        Assert.Equal(GameSettingTweak.IdFor(GameSetting.GpuPreference, Shipping), id);
        Assert.Equal("2", options![GameSettingTweak.ValueOption]);
        Assert.Equal("Graphics processor for Ready or Not: High performance.", tab.Notice);
    }

    [Fact]
    public async Task Choosing_what_is_already_set_sends_nothing()
    {
        var (tab, _, backend, _, _) = await Build();
        var fso = Row(tab, "Fortnite").Settings.Single(s => s.Setting == GameSetting.FullscreenOptimizationsOff);

        await tab.ChooseCommand.ExecuteAsync(fso.Options.Single(o => o.Value is null));

        Assert.Empty(backend.Applied);
    }

    [Fact]
    public async Task What_Windows_has_set_is_shown_and_what_Nostos_changed_offers_undo()
    {
        var gpuId = GameSettingTweak.IdFor(GameSetting.GpuPreference, Shipping);
        var (tab, built, backend, _, _) = await Build(outstanding: [gpuId]);
        built.Values[(GameSetting.GpuPreference, Shipping)] = "2";
        built.Values[(GameSetting.WindowedOptimizations, Shipping)] = "1";
        await tab.RefreshCommand.ExecuteAsync(null);

        var ready = Row(tab, "Ready or Not");
        var gpu = ready.Settings.Single(s => s.Setting == GameSetting.GpuPreference);
        Assert.True(gpu.Options.Single(o => o.Value == "2").IsSelected);
        Assert.True(gpu.IsChanged);
        Assert.False(ready.Settings.Single(s => s.Setting == GameSetting.WindowedOptimizations).IsChanged);
        Assert.Equal(1, ready.ChangedCount);
        Assert.Contains("GPU: High performance", ready.StateText, StringComparison.Ordinal);

        await tab.UndoCommand.ExecuteAsync(gpu);
        Assert.Equal([gpuId], backend.Reverted);
    }

    [Fact]
    public async Task The_value_Settings_writes_for_let_Windows_decide_shows_as_that()
    {
        var (tab, source, _, _, _) = await Build();
        source.Values[(GameSetting.GpuPreference, Shipping)] = "0";
        await tab.RefreshCommand.ExecuteAsync(null);

        var gpu = Row(tab, "Ready or Not").Settings.Single(s => s.Setting == GameSetting.GpuPreference);
        Assert.True(gpu.Options.Single(o => o.Value is null).IsSelected);
    }

    [Fact]
    public async Task Picking_another_program_is_remembered_and_its_own_settings_are_shown()
    {
        var (tab, source, backend, choices, _) = await Build();
        source.Values[(GameSetting.FullscreenOptimizationsOff, Bootstrap)] = "1";
        var ready = Row(tab, "Ready or Not");

        ready.SelectedChoice = ready.Choices.Single(c => c.Path == Bootstrap);

        Assert.Equal(Bootstrap, choices.Programs["steam:1144200"]);
        Assert.Equal(Bootstrap, ready.Executable);
        Assert.True(ready.Settings.Single(s => s.Setting == GameSetting.FullscreenOptimizationsOff)
            .Options.Single(o => o.Value == "1").IsSelected);
        Assert.Null(ready.NvidiaProfile);

        await tab.ChooseCommand.ExecuteAsync(ready.Settings[0].Options.Single(o => o.Value == "2"));
        Assert.Equal(GameSettingTweak.IdFor(GameSetting.GpuPreference, Bootstrap), Assert.Single(backend.Applied));

        // And it is the one used the next time the tab reads the games.
        await tab.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(Bootstrap, Row(tab, "Ready or Not").Executable);
    }

    [Fact]
    public async Task The_NVIDIA_profile_is_named_and_opens_on_the_NVIDIA_tab()
    {
        var (tab, _, _, _, nvidia) = await Build();

        var ready = Row(tab, "Ready or Not");
        Assert.Contains("'Ready or Not'", ready.NvidiaText, StringComparison.Ordinal);
        await tab.ShowNvidiaCommand.ExecuteAsync(ready);
        Assert.Equal(["Ready or Not"], nvidia);

        Assert.False(Row(tab, "Fortnite").HasNvidiaProfile);
        Assert.Contains("global profile", Row(tab, "Fortnite").NvidiaText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Windowed_optimizations_say_why_they_are_missing_before_Windows_11_22H2()
    {
        var (tab, _, _, _, _) = await Build(windowed: false);

        var windowed = Row(tab, "Fortnite").Settings.Single(s => s.Setting == GameSetting.WindowedOptimizations);
        Assert.False(windowed.IsAvailable);
        Assert.Contains("22H2", windowed.UnavailableText, StringComparison.Ordinal);
        Assert.DoesNotContain("Windowed", Row(tab, "Fortnite").StateText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_game_added_by_hand_is_remembered_listed_opened_and_can_be_taken_off_again()
    {
        var (tab, _, _, choices, _) = await Build();
        var exe = Path.Combine(AppContext.BaseDirectory, "testhost.exe");
        Assert.True(File.Exists(exe));

        await tab.AddAsync(exe);

        Assert.Equal([exe], choices.Games);
        var added = tab.Games.Single(g => g.IsAdded);
        Assert.True(added.IsOpen);
        Assert.Equal("Added", added.LauncherText);

        await tab.RemoveCommand.ExecuteAsync(added);
        Assert.Empty(choices.Games);
        Assert.DoesNotContain(tab.Games, g => g.IsAdded);
    }

    [Fact]
    public async Task Something_that_is_not_a_program_is_not_added()
    {
        var (tab, _, _, choices, _) = await Build();

        await tab.AddAsync(@"C:\Games\notes.txt");

        Assert.Empty(choices.Games);
        Assert.True(tab.HasError);
    }

    [Fact]
    public async Task A_refused_change_says_why()
    {
        var (tab, _, backend, _, _) = await Build();
        backend.ApplyResult = id => [new Nostos.Ipc.ChangeResult(id, Nostos.Core.Engine.Outcome.Skipped, "C:\\Games\\x.exe is not there any more", false)];

        await tab.ChooseCommand.ExecuteAsync(Row(tab, "Fortnite").Settings[0].Options.Single(o => o.Value == "2"));

        Assert.Equal("C:\\Games\\x.exe is not there any more", tab.Error);
    }

    [Fact]
    public async Task Changing_language_rewrites_the_rows_without_reading_again()
    {
        var (tab, source, _, _, _) = await Build();

        Strings.Language = Language.German;
        tab.RefreshText();

        var gpu = Row(tab, "Fortnite").Settings[0];
        Assert.Equal("Grafikprozessor", gpu.Title);
        Assert.Equal("Windows entscheiden lassen", gpu.Options[0].Label);
        Assert.StartsWith("2 Spiele", tab.SummaryText, StringComparison.Ordinal);
    }

    // ------------------------------------------------------------------ in the window

    [Fact]
    public async Task A_game_change_counts_towards_revert_everything_and_shows_in_History_by_name()
    {
        var window = new MainWindowViewModel(new FakeBackend(), gameSource: new FakeSource());
        await window.InitialiseAsync();

        var id = GameSettingTweak.IdFor(GameSetting.GpuPreference, Shipping);
        Assert.Equal("Game: graphics processor for ReadyOrNotSteam-Win64-Shipping.exe", AppMadeChanges.TitleFor(id));
        Assert.Equal(0, await window.Games.CountOutstandingAsync());
    }

    [Fact]
    public void The_tab_positions_the_window_jumps_to_are_the_ones_in_the_layout()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Nostos.slnx")))
            directory = directory.Parent;

        var xaml = File.ReadAllText(Path.Combine(directory!.FullName, "src", "Nostos.App", "Views", "MainWindow.axaml"));
        var tabs = Regex.Matches(xaml, @"<TabItem Header=""\{loc:Tr (tab\.[a-z]+)\}""").Select(m => m.Groups[1].Value).ToList();

        Assert.Equal("tab.games", tabs[MainWindowViewModel.GamesTab]);
        Assert.Equal("tab.nvidia", tabs[MainWindowViewModel.NvidiaTab]);
    }
}
