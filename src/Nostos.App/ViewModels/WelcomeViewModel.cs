using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;

namespace Nostos.App.ViewModels;

/// <summary>One thing about this PC on the welcome page, and the page that has the rest of it.</summary>
public sealed class WelcomeCard(string key, int tab) : ObservableObject
{
    public int Tab => tab;

    public string Title => Strings.Get($"welcome.card.{key}");

    public string Status { get; private set; } = "";

    public string Detail { get; private set; } = "";

    /// <summary>The palette brush for the status: what is fine, worth a look or wrong, at a glance.</summary>
    public string BrushKey { get; private set; } = "Muted";

    internal void Show(string status, string detail, string brushKey)
    {
        if (Status == status && Detail == detail && BrushKey == brushKey)
            return;

        Status = status;
        Detail = detail;
        BrushKey = brushKey;
        Raise(null);
    }

    internal void RefreshText() => Raise(null);
}

/// <summary>Something people open this program to do, in their words, and the page that does it.</summary>
public sealed class WelcomeAction(string key, int tab) : ObservableObject
{
    public int Tab => tab;

    public string Title => Strings.Get($"welcome.do.{key}");

    public string Text => Strings.Get($"welcome.do.{key}.text");

    internal void RefreshText() => Raise(null);
}

/// <summary>
/// The first page: how this PC is doing, and where to go for the usual things.
///
/// It holds no facts of its own. Each card repeats what another page found, so the two can never
/// disagree, and the checks it starts are the same ones those pages would have started.
/// </summary>
public sealed class WelcomeViewModel : ObservableObject
{
    private readonly MainWindowViewModel _window;
    private readonly WelcomeCard _system = new("system", MainWindowViewModel.SystemCheckTab);
    private readonly WelcomeCard _security = new("security", MainWindowViewModel.SecurityTab);
    private readonly WelcomeCard _space = new("space", MainWindowViewModel.CleanupTab);
    private readonly WelcomeCard _startup = new("startup", MainWindowViewModel.StartupTab);

    public WelcomeViewModel(MainWindowViewModel window)
    {
        _window = window;
        Cards = [_system, _security, _space, _startup];
        Actions =
        [
            new WelcomeAction("faster", MainWindowViewModel.ProfilesTab),
            new WelcomeAction("remove", MainWindowViewModel.AppsTab),
            new WelcomeAction("updates", MainWindowViewModel.UpdatesTab),
            new WelcomeAction("games", MainWindowViewModel.GamesTab),
        ];

        OpenCommand = new AsyncCommand(p =>
        {
            _window.SelectedTab = p switch
            {
                WelcomeCard card => card.Tab,
                WelcomeAction action => action.Tab,
                _ => _window.SelectedTab,
            };
            return Task.CompletedTask;
        });

        window.SystemCheck.PropertyChanged += (_, _) => Update();
        window.Security.PropertyChanged += (_, _) => Update();
        window.StartupItems.CollectionChanged += (_, _) => Update();
        window.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(MainWindowViewModel.StartupSummary))
                Update();
        };

        Update();
    }

    public IReadOnlyList<WelcomeCard> Cards { get; }

    public IReadOnlyList<WelcomeAction> Actions { get; }

    /// <summary>Opens the page a card or an action belongs to.</summary>
    public AsyncCommand OpenCommand { get; }

    /// <summary>
    /// Called when the page is first on screen. Reads nothing that has already been read, and
    /// nothing but this PC: both checks together take about a tenth of a second.
    /// </summary>
    public async Task LoadAsync()
    {
        await Task.WhenAll(_window.SystemCheck.EnsureCheckedAsync(), _window.Security.EnsureCheckedAsync())
            .ConfigureAwait(true);
        Update();
    }

    private void Update()
    {
        ShowCheck(_system, _window.SystemCheck);
        ShowCheck(_security, _window.Security);
        ShowSpace();
        ShowStartup();
    }

    private static void ShowCheck(WelcomeCard card, SystemCheckViewModel check)
    {
        if (!check.HasChecked)
        {
            card.Show(Strings.Get(check.HasError ? "welcome.unread" : "check.checking"), check.Error ?? "", "Muted");
            return;
        }

        // The worst there is, and by name: "1 to fix" alone only sends somebody looking for it.
        var (count, key, brush) = check switch
        {
            { ProblemCount: > 0 } => (check.ProblemCount, "welcome.fix", "Danger"),
            { ConsiderCount: > 0 } => (check.ConsiderCount, "welcome.consider", "Warning"),
            _ => (0, "welcome.good", "RiskSafe"),
        };

        card.Show(
            Strings.Format(key, count),
            count == 0
                ? Strings.Format("welcome.good.detail", check.GoodCount)
                : string.Join(", ", check.Rows.Where(r => check.ProblemCount > 0 ? r.IsProblem : r.IsConsider)
                    .Select(r => r.Title).Distinct()),
            brush);
    }

    private void ShowSpace()
    {
        if (_window.SystemCheck.SystemDrive is not { } drive)
        {
            _space.Show(Strings.Get(_window.SystemCheck.HasChecked ? "welcome.unread" : "check.checking"), "", "Muted");
            return;
        }

        // The check already judged whether that is enough, and two opinions on one number is one too many.
        var verdict = _window.SystemCheck.Rows.FirstOrDefault(r => r.Result.Id == "storage.free");
        _space.Show(
            Strings.Format("welcome.space", AppItemViewModel.Format(drive.FreeBytes)),
            Strings.Format("welcome.space.detail", drive.Root.TrimEnd('\\'), AppItemViewModel.Format(drive.TotalBytes)),
            verdict switch { { IsProblem: true } => "Danger", { IsConsider: true } => "Warning", _ => "RiskSafe" });
    }

    private void ShowStartup()
    {
        var on = _window.StartupItems.Count(i => i.IsEnabled);
        var off = _window.StartupItems.Count - on;
        _startup.Show(
            on == 1 ? Strings.Get("welcome.startup.one") : Strings.Format("welcome.startup.many", on),
            Strings.Format("welcome.startup.detail", off),
            "TextPrimary");
    }

    public void RefreshText()
    {
        Update();

        foreach (var card in Cards)
            card.RefreshText();
        foreach (var action in Actions)
            action.RefreshText();
    }
}
