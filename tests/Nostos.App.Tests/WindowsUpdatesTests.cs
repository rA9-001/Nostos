using Nostos.App.Backends;
using Nostos.App.ViewModels;
using Nostos.Core.Journal;
using Nostos.Core.Localization;
using Nostos.Ipc;
using Nostos.Win32.WindowsUpdate;

namespace Nostos.App.Tests;

/// <summary>
/// The update list on the Windows Update tab, against a Windows Update that exists only in
/// memory: nothing here contacts Microsoft or installs anything.
/// </summary>
public sealed class WindowsUpdatesTests
{
    private static WindowsUpdateInfo Update(string id, string title, string? kb = null, bool driver = false,
        string? classification = null)
        => new(id, title, kb, classification ?? (driver ? "Drivers" : "Security Updates"), null, 0, false, false, driver, "");

    private sealed class FakeSource : IWindowsUpdateSource
    {
        public int Searches { get; private set; }

        public List<WindowsUpdateInfo> Offered { get; } =
        [
            Update("11111111-1111-1111-1111-111111111111", "2026-11 Security Update (KB5132061)", "KB5132061"),
            Update("22222222-2222-2222-2222-222222222222", "Windows Malicious Software Removal Tool (KB890830)", "KB890830",
                classification: "Update Rollups"),
            Update("33333333-3333-3333-3333-333333333333", "Realtek Audio Driver Update", driver: true),
        ];

        public bool RebootPending { get; set; }

        public Exception? Fails { get; set; }

        public Task<WindowsUpdateSearch> SearchAsync()
        {
            Searches++;
            return Fails is { } e
                ? Task.FromException<WindowsUpdateSearch>(e)
                : Task.FromResult(new WindowsUpdateSearch([.. Offered], RebootPending));
        }
    }

    private static (WindowsUpdatesViewModel Tab, FakeSource Source, FakeBackend Backend, List<string> Restarts) Build(
        bool canInstall = true)
    {
        Strings.Language = Language.English;
        var source = new FakeSource();
        var backend = new FakeBackend { CanApplyMachineScope = canInstall };
        var restarts = new List<string>();
        var tab = new WindowsUpdatesViewModel(() => backend, source, () =>
        {
            restarts.Add("restart");
            return Task.CompletedTask;
        }, () => restarts.Add("settings"));
        return (tab, source, backend, restarts);
    }

    private static async Task<(WindowsUpdatesViewModel Tab, FakeSource Source, FakeBackend Backend, List<string> Restarts)> Opened(
        bool canInstall = true)
    {
        var built = Build(canInstall);
        await built.Tab.CheckCommand.ExecuteAsync(null);
        return built;
    }

    [Fact]
    public async Task Nothing_is_asked_until_the_button_is_pressed()
    {
        // A search contacts Microsoft and can take a minute. Opening the tab is not asking for
        // that; the button is.
        var (tab, source, _, _) = Build();

        Assert.Equal(0, source.Searches);
        Assert.True(tab.IsFresh);
        Assert.False(tab.ShowResults);
        Assert.Equal("Not checked yet", tab.LastCheckedText);

        await tab.CheckCommand.ExecuteAsync(null);

        Assert.Equal(1, source.Searches);
        Assert.True(tab.HasChecked);
        Assert.False(tab.IsFresh);
        Assert.True(tab.ShowResults);

        await tab.CheckCommand.ExecuteAsync(null);
        Assert.Equal(2, source.Searches);
    }

    [Fact]
    public void The_updates_open_first_and_how_windows_update_behaves_is_its_own_page()
    {
        var (tab, _, _, _) = Build();
        Assert.True(tab.ShowUpdates);
        Assert.False(tab.ShowBehaviour);

        tab.ShowBehaviourCommand.Execute(null);
        Assert.True(tab.ShowBehaviour);
        Assert.False(tab.ShowUpdates);

        tab.ShowUpdatesCommand.Execute(null);
        Assert.True(tab.ShowUpdates);
    }

    [Fact]
    public async Task Updates_are_ticked_and_drivers_are_listed_apart_and_not()
    {
        var (tab, _, _, _) = await Opened();

        Assert.Equal(2, tab.Updates.Count);
        Assert.All(tab.Updates, u => Assert.True(u.IsSelected));
        var driver = Assert.Single(tab.Drivers);
        Assert.False(driver.IsSelected);
        Assert.Equal("2 updates available", tab.SummaryText);
        Assert.Equal("Install (2)", tab.InstallText);
        Assert.Equal("KB5132061 · Security Updates", tab.Updates[0].DetailText);
    }

    [Fact]
    public async Task Installing_goes_through_the_backend_one_update_at_a_time_in_order()
    {
        var (tab, _, backend, _) = await Opened();
        tab.Drivers[0].IsSelected = true;

        await tab.InstallCommand.ExecuteAsync(null);

        Assert.Equal(
            ["11111111-1111-1111-1111-111111111111", "22222222-2222-2222-2222-222222222222", "33333333-3333-3333-3333-333333333333"],
            backend.WindowsUpdateInstalls);
        Assert.All(tab.Updates.Concat(tab.Drivers), u => Assert.Equal(WindowsUpdateRowState.Installed, u.State));
        Assert.All(tab.Updates.Concat(tab.Drivers), u => Assert.False(u.IsSelected));
        Assert.Equal("Done: 3 installed.", tab.Notice);
        Assert.Equal("Up to date", tab.SummaryText);
        Assert.False(tab.CanInstall);
    }

    [Fact]
    public async Task An_install_that_needs_a_restart_says_so_and_offers_one()
    {
        var (tab, _, backend, _) = await Opened();
        backend.WindowsUpdateResult = id => new WindowsUpdateInstallResult(id, true, RebootRequired: true, "installed", Title: id);

        await tab.InstallCommand.ExecuteAsync(null);

        Assert.True(tab.RebootPending);
        Assert.Equal(WindowsUpdateRowState.InstalledNeedsRestart, tab.Updates[0].State);
        Assert.Equal("Done: 2 installed. Windows needs a restart to finish.", tab.Notice);
    }

    [Fact]
    public async Task A_failed_update_says_why_and_the_rest_still_install()
    {
        var (tab, _, backend, _) = await Opened();
        backend.WindowsUpdateResult = id => id.StartsWith("1111", StringComparison.Ordinal)
            ? new WindowsUpdateInstallResult(id, false, false, "the download did not complete (0x8024402C)")
            : new WindowsUpdateInstallResult(id, true, false, "installed", Title: id);

        await tab.InstallCommand.ExecuteAsync(null);

        Assert.Equal(2, backend.WindowsUpdateInstalls.Count);
        Assert.Equal(WindowsUpdateRowState.Failed, tab.Updates[0].State);
        Assert.Equal("the download did not complete (0x8024402C)", tab.Updates[0].FailureText);
        Assert.True(tab.Updates[0].CanSelect);
        Assert.Equal(WindowsUpdateRowState.Installed, tab.Updates[1].State);
        Assert.Equal("1 installed, 1 failed. The reason is under each one that failed.", tab.Notice);
    }

    [Fact]
    public async Task Missing_rights_stop_the_run_instead_of_failing_every_update_the_same_way()
    {
        var (tab, _, backend, _) = await Opened();
        backend.WindowsUpdateResult = id => new WindowsUpdateInstallResult(id, false, false,
            "installing updates needs administrator rights", NeedsAdministrator: true);

        await tab.InstallCommand.ExecuteAsync(null);

        Assert.Single(backend.WindowsUpdateInstalls);
        Assert.StartsWith("Installing updates needs administrator rights.", tab.Error);
        Assert.Equal(WindowsUpdateRowState.Waiting, tab.Updates[1].State);
    }

    [Fact]
    public async Task An_old_service_is_named_as_the_reason()
    {
        var (tab, _, backend, _) = await Opened();
        backend.WindowsUpdateResult = id => new WindowsUpdateInstallResult(id, false, false, "old", ServiceTooOld: true);

        await tab.InstallCommand.ExecuteAsync(null);

        Assert.Single(backend.WindowsUpdateInstalls);
        Assert.StartsWith("The background service is an older build that cannot install updates.", tab.Error);
    }

    [Fact]
    public async Task Without_administrator_rights_the_list_shows_and_installing_is_explained_instead()
    {
        var (tab, _, backend, restarts) = await Opened(canInstall: false);

        Assert.Equal(2, tab.Updates.Count);
        Assert.False(tab.CanInstall);
        Assert.True(tab.IsInstallBlocked);
        Assert.StartsWith("Installing updates needs administrator rights.", tab.InstallBlockedText);

        await tab.InstallCommand.ExecuteAsync(null);
        Assert.Empty(backend.WindowsUpdateInstalls);

        await tab.OpenSettingsCommand.ExecuteAsync(null);
        Assert.Equal(["settings"], restarts);
    }

    [Fact]
    public async Task Nothing_ticked_means_nothing_to_install()
    {
        var (tab, _, _, _) = await Opened();
        foreach (var row in tab.Updates)
            row.IsSelected = false;

        Assert.False(tab.CanInstall);
        Assert.Equal("Install (0)", tab.InstallText);
    }

    [Fact]
    public async Task A_restart_takes_two_clicks()
    {
        var (tab, source, _, restarts) = Build();
        source.RebootPending = true;
        await tab.CheckCommand.ExecuteAsync(null);
        Assert.True(tab.RebootPending);

        Assert.False(tab.RestartCommand.CanExecute(null));
        await tab.RestartCommand.ExecuteAsync(null);
        Assert.Empty(restarts);

        await tab.ArmRestartCommand.ExecuteAsync(null);
        await tab.CancelRestartCommand.ExecuteAsync(null);
        await tab.RestartCommand.ExecuteAsync(null);
        Assert.Empty(restarts);

        await tab.ArmRestartCommand.ExecuteAsync(null);
        await tab.RestartCommand.ExecuteAsync(null);
        Assert.Equal(["restart"], restarts);
    }

    [Fact]
    public async Task A_search_that_fails_says_why()
    {
        var (tab, source, _, _) = Build();
        source.Fails = new WindowsUpdateException(unchecked((int)0x8024402C),
            "the search failed: Windows Update could not be reached (0x8024402C)");

        await tab.CheckCommand.ExecuteAsync(null);

        Assert.Equal("Could not check for updates: the search failed: Windows Update could not be reached (0x8024402C)", tab.Error);
        Assert.False(tab.HasChecked);

        // The button is still there to try again.
        Assert.True(tab.IsFresh);
        Assert.True(tab.CheckCommand.CanExecute(null));
    }

    [Fact]
    public async Task Up_to_date_with_only_drivers_on_offer_says_so()
    {
        var (tab, source, _, _) = Build();
        source.Offered.RemoveAll(u => !u.IsDriver);

        await tab.CheckCommand.ExecuteAsync(null);

        Assert.Equal("Up to date, 1 optional drivers", tab.SummaryText);
        Assert.False(tab.HasUpdates);
    }

    [Fact]
    public async Task Installs_are_reported_so_the_window_can_show_them_in_history()
    {
        var (tab, _, _, _) = await Opened();
        var told = 0;
        tab.InstallsMade += () =>
        {
            told++;
            return Task.CompletedTask;
        };

        await tab.InstallCommand.ExecuteAsync(null);

        Assert.Equal(1, told);
    }

    // ------------------------------------------------------------------ history

    [Fact]
    public void History_names_an_installed_update_and_does_not_promise_to_undo_it()
    {
        Strings.Language = Language.English;
        var installed = new JournalLine(DateTimeOffset.UtcNow, "windows-update:KB5132061", "ApplyCommitted",
            "windows-update", "2026-11 Security Update (KB5132061)", null);
        var failed = installed with { TweakId = "windows-update:KB890830", Action = "ApplyFailed", Error = "it failed" };

        var rows = JournalEntryViewModel.Build([installed, failed], id => WindowsUpdateJournal.TitleFor(id) ?? id);

        var ok = rows.Single(r => r.Line.TweakId.EndsWith("KB5132061", StringComparison.Ordinal));
        Assert.Equal("Windows update installed — KB5132061", ok.Headline);
        Assert.DoesNotContain("undone", ok.Explanation, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("not part of Revert everything", ok.Explanation);

        var bad = rows.Single(r => r.Line.TweakId.EndsWith("KB890830", StringComparison.Ordinal));
        Assert.Equal("Windows update failed — KB890830", bad.Headline);
    }

    // ------------------------------------------------------------------ routing

    [Fact]
    public async Task With_the_service_installs_go_to_the_service()
    {
        var service = new FakeBackend();
        var local = new LocalHalf();
        var split = new SplitBackend(service, local);

        await split.InstallWindowsUpdateAsync("11111111-1111-1111-1111-111111111111");

        Assert.Equal(["11111111-1111-1111-1111-111111111111"], service.WindowsUpdateInstalls);
        Assert.Empty(local.WindowsUpdateInstalls);
    }

    private sealed class LocalHalf : FakeBackend, ILocalBackend
    {
        public Nostos.Core.Abstractions.TweakScope? ScopeOf(string tweakId) => null;

        public IReadOnlyList<Nostos.Core.Engine.TweakSelection> ProfileSelections(string name) => [];
    }
}
