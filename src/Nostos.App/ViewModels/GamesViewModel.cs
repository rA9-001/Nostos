using System.Collections.ObjectModel;
using Avalonia.Media.Imaging;
using Nostos.App.Backends;
using Nostos.Core;
using Nostos.Core.Engine;
using Nostos.Core.Journal;
using Nostos.Core.Localization;
using Nostos.Ipc;
using Nostos.Tweaks.Native;
using Nostos.Win32.Games;
using Nostos.Win32.Nvidia;
using Nostos.Win32.Services;

namespace Nostos.App.ViewModels;

/// <summary>Games added by hand, and programs picked by hand. Kept with the rest of the app's settings.</summary>
public interface IGameChoices
{
    IReadOnlyList<string> AddedGames { get; }
    void AddGame(string executable);
    void RemoveAddedGame(string executable);
    string? ExecutableFor(string gameId);
    void SetExecutable(string gameId, string? executable);
}

/// <summary>Where the Games tab reads the machine. Behind an interface so a test can supply games that do not exist.</summary>
public interface IGameSource
{
    IReadOnlyList<InstalledGame> List(IEnumerable<string> added);
    IReadOnlyList<ExecutableCandidate> Candidates(InstalledGame game);
    string? BestExecutable(InstalledGame game, IReadOnlyList<ExecutableCandidate> candidates);
    string? Read(GameSetting setting, string executable);

    /// <summary>The NVIDIA profile a program belongs to, or null. Null as well when there is no NVIDIA driver.</summary>
    string? NvidiaProfileOf(string fileName);

    IconPixels? IconOf(string executable);
}

public sealed class LiveGameSource : IGameSource
{
    public static readonly LiveGameSource Instance = new();

    public IReadOnlyList<InstalledGame> List(IEnumerable<string> added) => InstalledGames.List(added);

    public IReadOnlyList<ExecutableCandidate> Candidates(InstalledGame game) => InstalledGames.Candidates(game.Folder, game.Name);

    public string? BestExecutable(InstalledGame game, IReadOnlyList<ExecutableCandidate> candidates)
        => InstalledGames.BestExecutable(game, candidates);

    public string? Read(GameSetting setting, string executable) => GameGraphicsStore.Current.Read(setting, executable);

    public string? NvidiaProfileOf(string fileName)
    {
        try
        {
            return DriverProfiles.Unavailable is null ? DriverProfiles.ProfileOfApplication(fileName) : null;
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return null;
        }
    }

    public IconPixels? IconOf(string executable) => FileIcons.TryRead(executable);
}

/// <summary>
/// The Games tab: the games on this machine, and for each one the per-program settings Windows
/// keeps -- which graphics processor it runs on, optimizations for windowed games, fullscreen
/// optimizations -- plus the NVIDIA profile it gets.
///
/// Every change is an ordinary journalled change (see <see cref="GameSettingTweak"/>): the prior
/// value is written down before anything is touched, a row says when Nostos changed it and
/// offers to undo it, and "Revert everything" and History include them. The window makes them
/// itself, because they live in the signed-in user's own settings.
/// </summary>
public sealed class GamesViewModel : ObservableObject
{
    private readonly Func<IOptimizerBackend?> _backend;
    private readonly IGameChoices _choices;
    private readonly IGameSource _source;
    private readonly Func<string, Task> _showNvidiaProfile;
    private readonly Func<CancellationToken, Task<IReadOnlyCollection<string>>> _outstanding;
    private readonly bool _windowedAvailable;
    private HashSet<string> _changed = new(StringComparer.OrdinalIgnoreCase);
    private bool _loaded;

    public GamesViewModel(
        Func<IOptimizerBackend?> backend,
        IGameChoices choices,
        Func<string, Task> showNvidiaProfile,
        IGameSource? source = null,
        Func<CancellationToken, Task<IReadOnlyCollection<string>>>? outstanding = null,
        bool? windowedOptimizationsAvailable = null)
    {
        _backend = backend;
        _choices = choices;
        _showNvidiaProfile = showNvidiaProfile;
        _source = source ?? LiveGameSource.Instance;
        _outstanding = outstanding ?? ReadOutstandingAsync;
        _windowedAvailable = windowedOptimizationsAvailable ?? SystemInfo.Build >= GameSettingTweak.WindowedOptimizationsBuild;

        RefreshCommand = new AsyncCommand(() => LoadAsync(force: true), () => !IsLoading);
        ToggleCommand = new AsyncCommand(p =>
        {
            if (p is GameRowViewModel row)
                row.IsOpen = !row.IsOpen;
            return Task.CompletedTask;
        });
        ChooseCommand = new AsyncCommand(p => p is GameOptionViewModel option ? ChooseAsync(option) : Task.CompletedTask,
            _ => !IsBusy);
        UndoCommand = new AsyncCommand(p => p is GameSettingViewModel setting ? UndoAsync(setting) : Task.CompletedTask,
            _ => !IsBusy);
        RemoveCommand = new AsyncCommand(p => p is GameRowViewModel row ? RemoveAsync(row) : Task.CompletedTask);
        OpenFolderCommand = new AsyncCommand(p =>
        {
            if (p is GameRowViewModel row)
                OpenFolder(row.Game.Folder);
            return Task.CompletedTask;
        });
        ShowNvidiaCommand = new AsyncCommand(p =>
            p is GameRowViewModel { NvidiaProfile: { } profile } ? _showNvidiaProfile(profile) : Task.CompletedTask);
    }

    public ObservableCollection<GameRowViewModel> Games { get; } = [];

    public AsyncCommand RefreshCommand { get; }
    public AsyncCommand ToggleCommand { get; }
    public AsyncCommand ChooseCommand { get; }
    public AsyncCommand UndoCommand { get; }
    public AsyncCommand RemoveCommand { get; }
    public AsyncCommand OpenFolderCommand { get; }
    public AsyncCommand ShowNvidiaCommand { get; }

    /// <summary>Raised after every change sent, so the window can count it and show it in History.</summary>
    public event Func<Task>? ChangesMade;

    /// <summary>The last load, for a test to wait on.</summary>
    public Task Loaded { get; private set; } = Task.CompletedTask;

    /// <summary>Bound to the tab's IsSelected. The first visit reads the launchers.</summary>
    public bool IsActive
    {
        get;
        set
        {
            if (SetField(ref field, value) && value && !_loaded)
                Loaded = LoadAsync(force: false);
        }
    }

    public bool IsLoading
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(IsEmpty));
                RefreshCommand.RaiseCanExecuteChanged();
            }
        }
    }

    public bool IsBusy
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                ChooseCommand.RaiseCanExecuteChanged();
                UndoCommand.RaiseCanExecuteChanged();
            }
        }
    }

    public bool IsEmpty => !IsLoading && _loaded && Games.Count == 0;

    public string? Error
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasError));
        }
    }

    public bool HasError => Error is not null;

    public string? Notice
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasNotice));
        }
    }

    public bool HasNotice => Notice is not null;

    public string SummaryText => Strings.Format("games.summary", Games.Count, Games.Count(g => g.ChangedCount > 0));

    // ------------------------------------------------------------------ reading

    /// <summary>The window's activity panel, where what this page is doing shows from anywhere.</summary>
    public ActivityTracker Activity { get; set; } = new();

    public async Task LoadAsync(bool force)
    {
        if (_loaded && !force)
            return;

        IsLoading = true;
        Error = null;
        await using var activity = Activity.Begin(Strings.Get("games.activity"), page: MainWindowViewModel.GamesTab, holdsRefresh: false);
        try
        {
            var added = _choices.AddedGames.ToList();
            var read = await Task.Run(() => _source.List(added).Select(ReadGame).ToList()).ConfigureAwait(true);
            _changed = await ReadChangedAsync().ConfigureAwait(true);

            var open = Games.Where(g => g.IsOpen).Select(g => g.Game.Id).ToHashSet(StringComparer.Ordinal);
            Games.Clear();
            foreach (var game in read)
            {
                var row = new GameRowViewModel(game.Game, game.Candidates, game.Executable,
                    AppItemViewModel.Draw(new AppItemViewModel.IconSource(game.Icon, null)), _windowedAvailable, OnExecutableChosen)
                {
                    IsOpen = open.Contains(game.Game.Id),
                };
                row.Update(game.Values, game.NvidiaProfile, _changed);
                Games.Add(row);
            }

            _loaded = true;
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = Strings.Format("games.error.read", e.Message);
        }
        finally
        {
            IsLoading = false;
            Raise(nameof(IsEmpty));
            Raise(nameof(SummaryText));
        }
    }

    private sealed record ReadResult(
        InstalledGame Game,
        IReadOnlyList<ExecutableCandidate> Candidates,
        string? Executable,
        IReadOnlyDictionary<GameSetting, string?> Values,
        string? NvidiaProfile,
        IconPixels? Icon);

    /// <summary>One game, read off the UI thread: its programs, which one it is, and what is set for it.</summary>
    private ReadResult ReadGame(InstalledGame game)
    {
        var candidates = _source.Candidates(game);
        // A remembered pick still counts while it is one of the game's programs; one that has
        // gone (an update renamed it) falls back to the guess rather than to nothing.
        var picked = _choices.ExecutableFor(game.Id) is { } chosen
                     && (candidates.Any(c => string.Equals(c.Path, chosen, StringComparison.OrdinalIgnoreCase)) || File.Exists(chosen))
            ? chosen
            : null;
        var executable = picked ?? _source.BestExecutable(game, candidates);
        return new ReadResult(game, candidates, executable, ReadValues(executable),
            executable is null ? null : _source.NvidiaProfileOf(Path.GetFileName(executable)),
            executable is null ? null : _source.IconOf(executable));
    }

    private Dictionary<GameSetting, string?> ReadValues(string? executable)
        => Enum.GetValues<GameSetting>().ToDictionary(s => s, s => executable is null ? null : _source.Read(s, executable));

    private async Task<HashSet<string>> ReadChangedAsync()
    {
        try
        {
            return new HashSet<string>(
                (await _outstanding(CancellationToken.None).ConfigureAwait(true)).Where(GameChanges.Owns),
                StringComparer.OrdinalIgnoreCase);
        }
        catch
        {
            // The marks are a convenience; a journal that cannot be read now must not stop the tab.
            return new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        }
    }

    private static async Task<IReadOnlyCollection<string>> ReadOutstandingAsync(CancellationToken ct)
    {
        if (!File.Exists(AppPaths.JournalPath))
            return [];

        var outstanding = await new JsonlJournal(AppPaths.JournalPath).GetOutstandingAsync(ct).ConfigureAwait(false);
        return [.. outstanding.Keys];
    }

    /// <summary>How many per-game changes the journal holds that have not been undone. Read whether or not the tab was opened.</summary>
    public async Task<int> CountOutstandingAsync() => (await ReadChangedAsync().ConfigureAwait(true)).Count;

    /// <summary>After "Revert everything": re-read, so no row still shows a change that is gone.</summary>
    public Task RefreshAfterRevertAsync() => _loaded ? RefreshRowsAsync() : Task.CompletedTask;

    private async Task RefreshRowsAsync()
    {
        _changed = await ReadChangedAsync().ConfigureAwait(true);
        foreach (var row in Games)
            row.Update(ReadValues(row.Executable), row.NvidiaProfile, _changed);

        Raise(nameof(SummaryText));
    }

    // ------------------------------------------------------------------ changing

    private async Task ChooseAsync(GameOptionViewModel option)
    {
        var setting = option.Owner;
        if (option.IsSelected || setting.Game.Executable is not { } exe)
            return;

        await SendAsync(setting,
            backend => backend.ApplyAsync(setting.TweakId,
                new Dictionary<string, string> { [GameSettingTweak.ValueOption] = option.Value ?? GameSettingTweak.DefaultValue }),
            Strings.Format("games.changed", setting.Title, setting.Game.Name, option.Label)).ConfigureAwait(true);
    }

    private Task UndoAsync(GameSettingViewModel setting)
        => SendAsync(setting, backend => backend.RevertAsync(setting.TweakId),
            Strings.Format("games.undone", setting.Title, setting.Game.Name));

    private async Task SendAsync(
        GameSettingViewModel setting,
        Func<IOptimizerBackend, Task<IReadOnlyList<ChangeResult>>> change,
        string success)
    {
        Error = null;
        Notice = null;
        if (_backend() is not { } backend)
        {
            Error = Strings.Get("games.error.nobackend");
            return;
        }

        IsBusy = true;
        try
        {
            var result = (await change(backend).ConfigureAwait(true)).FirstOrDefault();
            switch (result?.Outcome)
            {
                case null:
                    Error = Strings.Get("games.error.nothing");
                    break;
                case Outcome.Failed or Outcome.RolledBack or Outcome.Skipped or Outcome.Unverified:
                    Error = result.Message;
                    break;
                default:
                    Notice = success;
                    break;
            }

            if (ChangesMade is { } handler)
                await handler().ConfigureAwait(true);

            await RefreshRowsAsync().ConfigureAwait(true);
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = e.Message;
        }
        finally
        {
            IsBusy = false;
        }
    }

    /// <summary>
    /// A different program was picked for a game: remember it, and show what is set for that
    /// one. Settings are per program, so nothing moves from the old one to the new one.
    /// </summary>
    private void OnExecutableChosen(GameRowViewModel row, string executable)
    {
        _choices.SetExecutable(row.Game.Id, executable);
        row.Update(ReadValues(executable), _source.NvidiaProfileOf(Path.GetFileName(executable)), _changed);
        Raise(nameof(SummaryText));
    }

    /// <summary>Adds a game by its program: for launchers this tab cannot read.</summary>
    public async Task AddAsync(string executable)
    {
        if (!GameSettingTweak.IsProgramPath(executable) || !File.Exists(executable))
        {
            Error = Strings.Get("games.error.notexe");
            return;
        }

        _choices.AddGame(executable);
        await LoadAsync(force: true).ConfigureAwait(true);
        if (Games.FirstOrDefault(g => string.Equals(g.Executable, executable, StringComparison.OrdinalIgnoreCase)) is { } row)
            row.IsOpen = true;
    }

    /// <summary>Takes a hand-added game off the list. Its settings stay as they are; undo them first to put them back.</summary>
    private Task RemoveAsync(GameRowViewModel row)
    {
        if (!row.IsAdded)
            return Task.CompletedTask;

        _choices.RemoveAddedGame(row.Game.Executable ?? "");
        _choices.SetExecutable(row.Game.Id, null);
        Games.Remove(row);
        Raise(nameof(SummaryText));
        Raise(nameof(IsEmpty));
        return Task.CompletedTask;
    }

    private static void OpenFolder(string folder)
    {
        if (!Directory.Exists(folder))
            return;

        var start = new System.Diagnostics.ProcessStartInfo("explorer.exe") { UseShellExecute = false };
        start.ArgumentList.Add(folder);
        try
        {
            System.Diagnostics.Process.Start(start)?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
        }
    }

    public void RefreshText()
    {
        foreach (var row in Games)
            row.RefreshText();

        Raise(nameof(SummaryText));
    }
}

/// <summary>A program a game might run as, in the picker.</summary>
public sealed record ExecutableChoice(string Path, string Label);

/// <summary>One game.</summary>
public sealed class GameRowViewModel : ObservableObject
{
    private readonly Action<GameRowViewModel, string> _chosen;
    private string? _executable;

    public GameRowViewModel(
        InstalledGame game,
        IReadOnlyList<ExecutableCandidate> candidates,
        string? executable,
        Bitmap? icon,
        bool windowedAvailable,
        Action<GameRowViewModel, string> chosen)
    {
        Game = game;
        Icon = icon;
        _chosen = chosen;
        _executable = executable;

        var root = game.Folder.TrimEnd('\\');
        var choices = candidates
            .Select(c => new ExecutableChoice(c.Path, Relative(c.Path, root) + "  ·  " + AppItemViewModel.Format(Math.Max(c.SizeBytes, 1024))))
            .ToList();
        if (executable is not null && !choices.Any(c => string.Equals(c.Path, executable, StringComparison.OrdinalIgnoreCase)))
            choices.Insert(0, new ExecutableChoice(executable, Relative(executable, root)));
        Choices = choices;

        Settings =
        [
            new GameSettingViewModel(this, GameSetting.GpuPreference, available: true),
            new GameSettingViewModel(this, GameSetting.WindowedOptimizations, windowedAvailable),
            new GameSettingViewModel(this, GameSetting.FullscreenOptimizationsOff, available: true),
        ];
    }

    private static string Relative(string path, string root)
        => path.StartsWith(root + "\\", StringComparison.OrdinalIgnoreCase) ? path[(root.Length + 1)..] : path;

    public InstalledGame Game { get; }

    public string Name => Game.Name;

    public Bitmap? Icon { get; }

    public bool HasIcon => Icon is not null;

    public string Monogram => new([.. Name.Split(' ', StringSplitOptions.RemoveEmptyEntries)
        .Where(w => char.IsLetterOrDigit(w[0])).Take(2).Select(w => char.ToUpperInvariant(w[0]))]);

    public string LauncherText => Game.Launcher == "Added" ? Strings.Get("games.launcher.added") : Game.Launcher;

    public bool IsAdded => Game.Launcher == "Added";

    public string SizeText => Game.SizeBytes > 0 ? AppItemViewModel.Format(Game.SizeBytes) : "";

    public string FolderText => Game.Folder;

    public IReadOnlyList<ExecutableChoice> Choices { get; }

    /// <summary>The program the settings apply to.</summary>
    public string? Executable => _executable;

    public bool HasExecutable => _executable is not null;

    public ExecutableChoice? SelectedChoice
    {
        get => Choices.FirstOrDefault(c => string.Equals(c.Path, _executable, StringComparison.OrdinalIgnoreCase));
        set
        {
            if (value is null || string.Equals(value.Path, _executable, StringComparison.OrdinalIgnoreCase))
                return;

            _executable = value.Path;
            Raise();
            Raise(nameof(Executable));
            Raise(nameof(HasExecutable));
            _chosen(this, value.Path);
        }
    }

    public IReadOnlyList<GameSettingViewModel> Settings { get; }

    public string? NvidiaProfile { get; private set; }

    public bool HasNvidiaProfile => NvidiaProfile is not null;

    public string NvidiaText => NvidiaProfile is { } profile
        ? Strings.Format("games.nvidia.profile", profile)
        : Strings.Get("games.nvidia.none");

    public int ChangedCount => Settings.Count(s => s.IsChanged);

    public string ChangedText => Strings.Format("games.changedcount", ChangedCount);

    public bool HasChanges => ChangedCount > 0;

    /// <summary>What is set, in one line under the name, so the list can be read without opening rows.</summary>
    public string StateText => string.Join("  ·  ", Settings.Where(s => s.IsAvailable).Select(s => s.ShortText));

    public bool IsOpen
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(ToggleLabel));
        }
    }

    public string ToggleLabel => Strings.Get(IsOpen ? "games.less" : "games.more");

    public void Update(IReadOnlyDictionary<GameSetting, string?> values, string? nvidiaProfile, IReadOnlySet<string> changed)
    {
        NvidiaProfile = nvidiaProfile;
        foreach (var setting in Settings)
            setting.Update(values.GetValueOrDefault(setting.Setting), changed.Contains(setting.TweakId));

        Raise(nameof(NvidiaProfile));
        Raise(nameof(HasNvidiaProfile));
        Raise(nameof(NvidiaText));
        Raise(nameof(ChangedCount));
        Raise(nameof(ChangedText));
        Raise(nameof(HasChanges));
        Raise(nameof(StateText));
    }

    public void RefreshText()
    {
        foreach (var setting in Settings)
            setting.RefreshText();

        Raise(null);
    }
}

/// <summary>One of a game's settings, with its choices.</summary>
public sealed class GameSettingViewModel : ObservableObject
{
    public GameSettingViewModel(GameRowViewModel game, GameSetting setting, bool available)
    {
        Game = game;
        Setting = setting;
        IsAvailable = available;
        Options = setting switch
        {
            GameSetting.GpuPreference =>
            [
                new GameOptionViewModel(this, null, "games.gpu.default"),
                new GameOptionViewModel(this, "1", "games.gpu.power"),
                new GameOptionViewModel(this, "2", "games.gpu.high"),
            ],
            GameSetting.WindowedOptimizations =>
            [
                new GameOptionViewModel(this, null, "games.windowed.default"),
                new GameOptionViewModel(this, "1", "games.windowed.on"),
                new GameOptionViewModel(this, "0", "games.windowed.off"),
            ],
            _ =>
            [
                new GameOptionViewModel(this, null, "games.fso.on"),
                new GameOptionViewModel(this, "1", "games.fso.off"),
            ],
        };
    }

    public GameRowViewModel Game { get; }

    public GameSetting Setting { get; }

    public bool IsAvailable { get; }

    public bool IsUnavailable => !IsAvailable;

    public IReadOnlyList<GameOptionViewModel> Options { get; }

    private string Key => Setting switch
    {
        GameSetting.GpuPreference => "gpu",
        GameSetting.WindowedOptimizations => "windowed",
        _ => "fso",
    };

    public string Title => Strings.Get($"games.{Key}.title");

    public string Description => Strings.Get($"games.{Key}.description");

    public string UnavailableText => Strings.Get($"games.{Key}.unavailable");

    /// <summary>The value set now: null is Windows' default.</summary>
    public string? Value { get; private set; }

    /// <summary>True when Nostos changed it and has not undone it: the row offers Undo.</summary>
    public bool IsChanged { get; private set; }

    public string TweakId => Game.Executable is { } exe ? GameSettingTweak.IdFor(Setting, exe) : "";

    /// <summary>"GPU: High performance", for the line under the game's name.</summary>
    public string ShortText => Strings.Format($"games.{Key}.short",
        (Options.FirstOrDefault(o => o.IsSelected) ?? Options[0]).Label);

    public void Update(string? value, bool changed)
    {
        Value = value;
        IsChanged = changed;
        foreach (var option in Options)
            option.Refresh();

        Raise(nameof(Value));
        Raise(nameof(IsChanged));
        Raise(nameof(ShortText));
        Raise(nameof(TweakId));
    }

    public void RefreshText()
    {
        foreach (var option in Options)
            option.Refresh();

        Raise(null);
    }
}

/// <summary>One choice for a setting: a button, filled when it is what is set.</summary>
public sealed class GameOptionViewModel(GameSettingViewModel owner, string? value, string labelKey) : ObservableObject
{
    public GameSettingViewModel Owner { get; } = owner;

    /// <summary>The value written; null for Windows' default.</summary>
    public string? Value { get; } = value;

    public string Label => Strings.Get(labelKey);

    /// <summary>
    /// Whether this is what is set. An unrecognised value -- GpuPreference=0, which Settings
    /// writes for "Let Windows decide" -- counts as the default it means.
    /// </summary>
    public bool IsSelected => Value is null
        ? Owner.Value is null || (Owner.Setting == GameSetting.GpuPreference && Owner.Value == "0")
          || !Owner.Options.Any(o => o.Value is not null && o.Value == Owner.Value)
        : Owner.Value == Value;

    public void Refresh()
    {
        Raise(nameof(IsSelected));
        Raise(nameof(Label));
    }
}
