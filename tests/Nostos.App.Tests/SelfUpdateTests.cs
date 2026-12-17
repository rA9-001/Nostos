using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Core.Updates;
using Nostos.Ipc;
using Nostos.Win32.Updates;

namespace Nostos.App.Tests;

/// <summary>
/// Updating from the window: a folder install hands the whole job to the background service,
/// which needs no prompt, and the window restarts into the new version. Nothing here downloads
/// anything, replaces a service, or starts a process.
/// </summary>
public sealed class SelfUpdateTests : IDisposable
{
    public SelfUpdateTests() => Strings.Language = Language.English;

    public void Dispose() => Strings.Language = Language.English;

    private static readonly ReleaseInfo Release = new()
    {
        Tag = "v0.5.0",
        Version = new Version(0, 5, 0, 0),
        HtmlUrl = "https://github.com/rA9-001/Nostos/releases/tag/v0.5.0",
        PublishedUtc = DateTimeOffset.UnixEpoch,
    };

    private sealed class FakeRestart(InstallKind kind, bool serviceComesBack = true, bool serviceFirst = false) : IUpdateRestart
    {
        public InstallKind Kind => kind;
        public bool UpdatesServiceFirst => serviceFirst;
        public List<Version> Waited { get; } = [];
        public int Relaunches { get; private set; }

        public Task<bool> WaitForServiceAsync(Version version, CancellationToken ct)
        {
            Waited.Add(version);
            return Task.FromResult(serviceComesBack);
        }

        public bool Relaunch()
        {
            Relaunches++;
            return true;
        }
    }

    private static async Task<(MainWindowViewModel Window, FakeBackend Backend, FakeRestart Restart, List<string> Exits)> Build(
        InstallKind kind = InstallKind.Folder, bool serviceComesBack = true, bool serviceFirst = false)
    {
        var backend = new FakeBackend();
        var restart = new FakeRestart(kind, serviceComesBack, serviceFirst);
        var window = new MainWindowViewModel(backend, updateRestart: restart);
        await window.InitialiseAsync();

        var exits = new List<string>();
        window.ExitRequested += () => exits.Add("exit");
        window.OfferUpdate(Release);
        return (window, backend, restart, exits);
    }

    [Fact]
    public async Task A_folder_install_is_updated_by_the_service_and_the_window_restarts_into_it()
    {
        var (window, backend, restart, exits) = await Build();
        Assert.True(window.UpdateAvailable);

        await window.InstallUpdateAsync();

        Assert.Equal(["0.5.0"], backend.ReleaseInstalls);
        Assert.Equal([new Version(0, 5, 0, 0)], restart.Waited);
        Assert.Equal(1, restart.Relaunches);
        Assert.Equal(["exit"], exits);
        Assert.False(window.UpdateAvailable);
    }

    [Fact]
    public async Task A_service_that_does_not_come_back_in_time_leaves_the_window_open_and_says_what_to_do()
    {
        var (window, _, restart, exits) = await Build(serviceComesBack: false);

        await window.InstallUpdateAsync();

        Assert.Equal(0, restart.Relaunches);
        Assert.Empty(exits);
        Assert.Contains("close it and open Nostos again", window.StatusMessage, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_service_that_refuses_says_why_and_nothing_else_is_tried()
    {
        var (window, backend, restart, exits) = await Build();
        backend.ReleaseResult = new SelfUpdateResult(false, "the latest release is 0.6.0, not 0.5.0");

        await window.InstallUpdateAsync();

        Assert.True(window.StatusIsError);
        Assert.Contains("the latest release is 0.6.0", window.StatusMessage, StringComparison.Ordinal);
        Assert.Empty(restart.Waited);
        Assert.Empty(exits);
        Assert.True(window.UpdateAvailable);
    }

    [Fact]
    public async Task An_automatic_update_never_falls_back_to_the_administrator_prompt()
    {
        // The service is from before it could update itself. A click would go to the installer
        // that asks for administrator rights; an update nobody clicked must not raise a prompt.
        var (window, backend, restart, exits) = await Build();
        backend.ReleaseResult = new SelfUpdateResult(false, "too old", ServiceTooOld: true);

        await window.InstallUpdateAsync(automatic: true);

        Assert.Equal(["0.5.0"], backend.ReleaseInstalls);
        Assert.Empty(restart.Waited);
        Assert.Empty(exits);
        Assert.True(window.UpdateAvailable);
        Assert.False(window.StatusIsError);
    }

    [Fact]
    public async Task A_single_file_copy_never_asks_the_service()
    {
        // It has no service beside it to ask: it swaps itself. That path verifies a signed
        // download, which this build has no key for, so it stops there and says so.
        var (window, backend, _, exits) = await Build(InstallKind.SingleFile);

        await window.InstallUpdateAsync();

        Assert.Empty(backend.ReleaseInstalls);
        Assert.Empty(exits);
    }

    [Fact]
    public async Task A_single_file_with_its_service_in_Program_Files_has_the_service_update_itself_first()
    {
        // The service fetches the same signed release and swaps itself, with no prompt, so the
        // window that starts next has nothing to ask. Then the window swaps itself, which here
        // stops at the missing signing key, exactly as above.
        var (window, backend, restart, _) = await Build(InstallKind.SingleFile, serviceFirst: true);

        await window.InstallUpdateAsync(automatic: true);

        Assert.Equal(["0.5.0"], backend.ReleaseInstalls);
        Assert.Equal([new Version(0, 5, 0, 0)], restart.Waited);
    }

    [Fact]
    public async Task A_service_that_cannot_update_itself_does_not_stop_the_window_updating()
    {
        // The next start replaces it the way the first one installed it.
        var (window, backend, restart, _) = await Build(InstallKind.SingleFile, serviceFirst: true);
        backend.ReleaseResult = new SelfUpdateResult(false, "offline");

        await window.InstallUpdateAsync(automatic: true);

        Assert.Equal(["0.5.0"], backend.ReleaseInstalls);
        Assert.Empty(restart.Waited);
        Assert.DoesNotContain("offline", window.StatusMessage, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Nothing_on_offer_means_nothing_is_asked()
    {
        var (window, backend, _, _) = await Build();
        window.OfferUpdate(null);

        await window.InstallUpdateAsync();

        Assert.Empty(backend.ReleaseInstalls);
    }
}
