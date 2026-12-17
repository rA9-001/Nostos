using Nostos.Core.Localization;

namespace Nostos.App.ViewModels;

/// <summary>One page of a group, as a switch above the group's pages.</summary>
public sealed class SubPage(int tab, string key) : ObservableObject
{
    public int Tab => tab;

    public string Label => Strings.Get(key);

    public bool IsSelected
    {
        get;
        set => SetField(ref field, value);
    }

    public bool IsShown
    {
        get;
        set => SetField(ref field, value);
    } = true;

    public void RefreshText() => Raise(nameof(Label));
}

/// <summary>
/// Nine entries in the sidebar instead of fifteen. The pages are all still there, at the same
/// positions, so every link into one still works; the ones that belong with another are reached
/// by the switches above their group, and the sidebar keeps the group lit while one is open.
/// History opens from the header.
/// </summary>
public sealed partial class MainWindowViewModel
{
    public IReadOnlyList<SubPage> HomePages { get; } =
        [new(WelcomeTab, "tab.welcome"), new(SystemCheckTab, "tab.check")];

    public IReadOnlyList<SubPage> TweakPages { get; } =
        [new(TweaksTab, "tab.tweaks"), new(ProfilesTab, "tab.profiles")];

    public IReadOnlyList<SubPage> SecurityPages { get; } =
        [new(SecurityTab, "tab.security"), new(PrivacyTab, "tab.privacy")];

    public IReadOnlyList<SubPage> GamePages { get; } =
        [new(GamesTab, "tab.games"), new(NvidiaTab, "tab.nvidia")];

    public IReadOnlyList<SubPage> AppPages { get; } =
        [new(AppsTab, "tab.apps"), new(CleanupTab, "tab.cleanup")];

    private IEnumerable<SubPage> AllSubPages => HomePages.Concat(TweakPages).Concat(SecurityPages).Concat(GamePages).Concat(AppPages);

    public bool HomeGroupSelected => SelectedTab is WelcomeTab or SystemCheckTab;

    public bool TweaksGroupSelected => SelectedTab is TweaksTab or ProfilesTab;

    public bool SecurityGroupSelected => SelectedTab is SecurityTab or PrivacyTab;

    public bool GamesGroupSelected => SelectedTab is GamesTab or NvidiaTab;

    public bool AppsGroupSelected => SelectedTab is AppsTab or CleanupTab;

    public bool HistorySelected => SelectedTab == HistoryTab;

    public AsyncCommand OpenPageCommand => field ??= new AsyncCommand(p =>
    {
        if (p is SubPage page)
            SelectedTab = page.Tab;
        else if (p is int tab)
            SelectedTab = tab;
        return Task.CompletedTask;
    });

    public AsyncCommand OpenHistoryCommand => field ??= new AsyncCommand(() =>
    {
        SelectedTab = HistoryTab;
        return Task.CompletedTask;
    });

    /// <summary>Called whenever the page changes.</summary>
    private void SyncNavigation()
    {
        foreach (var page in AllSubPages)
            page.IsSelected = page.Tab == SelectedTab;

        Raise(nameof(HomeGroupSelected));
        Raise(nameof(TweaksGroupSelected));
        Raise(nameof(SecurityGroupSelected));
        Raise(nameof(GamesGroupSelected));
        Raise(nameof(AppsGroupSelected));
        Raise(nameof(HistorySelected));
    }

    /// <summary>The NVIDIA page is offered only where there is an NVIDIA driver to talk to.</summary>
    public void SyncNvidiaPage() => GamePages[1].IsShown = !Nvidia.IsUnavailable;

    private void RefreshNavigationText()
    {
        foreach (var page in AllSubPages)
            page.RefreshText();
    }
}
