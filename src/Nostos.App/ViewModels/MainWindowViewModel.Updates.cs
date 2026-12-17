using System.Collections.ObjectModel;
using Nostos.App.Backends;
using Nostos.App.Localization;
using Nostos.App.Startup;
using Nostos.Core;
using Nostos.Core.Abstractions;
using Nostos.Core.Localization;
using Nostos.Core.Settings;
using Nostos.Core.SystemCheck;
using Nostos.Core.Updates;
using Nostos.Win32.Updates;
using Nostos.Core.Engine;
using Nostos.Ipc;
using Nostos.Win32.Services;

// The type and the property that lists them want the same name. The alias keeps the
// property called what it should be called on screen.
using Win32Apps = Nostos.Win32.Apps;
using Win32Cleanup = Nostos.Win32.Cleanup;
using Win32Startup = Nostos.Win32.Services.StartupItems;

namespace Nostos.App.ViewModels;

/// <summary>Updates of Nostos itself: what is on offer and installing it.</summary>
public sealed partial class MainWindowViewModel
{
    // ------------------------------------------------------------------ updates

    /// <summary>The release on offer, or null when this is the newest build.</summary>
    public bool UpdateAvailable => _update is not null;

    /// <summary>The newer release, as "0.5.0", for the settings panel. Null when there is none.</summary>
    public string? AvailableUpdate => _update?.Version.ToString(3);

    /// <summary>
    /// The version, always on screen in the header. Which build is running used to be one
    /// click into Settings away, and the answer to "am I up to date" only appeared when the
    /// answer was no. The chip says both, and opens Settings, where the rest of it is.
    /// </summary>
    public string VersionChipText => DescribeVersion(UpdateClient.CurrentVersion(), _update?.Version);

    /// <summary>"v0.4.0", "Development build", or either followed by "· 0.5.0 available".</summary>
    public static string DescribeVersion(Version current, Version? available)
    {
        var mine = current == new Version(0, 0, 0, 0)
            ? Strings.Get("app.version.dev")
            : Strings.Format("app.version", current.ToString(3));
        return available is null ? mine : Strings.Format("app.version.update", mine, available.ToString(3));
    }

    /// <summary>Where this copy runs from, under the pointer, so the chip answers "which one is this".</summary>
    public string VersionChipTip => Strings.Format(
        "app.version.tip", Environment.ProcessPath ?? AppContext.BaseDirectory);

    private void RaiseVersionChip()
    {
        Raise(nameof(VersionChipText));
        Raise(nameof(VersionChipTip));
        Raise(nameof(AvailableUpdate));
    }

    public string UpdateTitle => _update is null
        ? ""
        : Strings.Format("update.available.title", _update.Version.ToString(3));

    /// <summary>
    /// The line under the banner headline.
    ///
    /// It says which version you are on and nothing else. It used to carry the first line of
    /// the release notes as well, which sounds useful and is not: release notes are markdown
    /// written for a changelog, so what landed in the banner was whatever sentence happened to
    /// come first, truncated mid-clause. The one fact the banner needs to supply is the one
    /// the headline does not already give -- what you are upgrading from.
    /// </summary>
    public string UpdateDetail => _update is null
        ? ""
        : Strings.Format("update.available.detail", UpdateClient.CurrentVersion().ToString(3));

    /// <summary>
    /// The launch-time check, run only when the user's cadence says it is due.
    ///
    /// Whether it succeeded or not, the attempt is recorded: a machine that is offline for a
    /// week must not ask on every single launch, because that is precisely the machine least
    /// able to answer.
    /// </summary>
    private async Task LaunchUpdateCheckAsync()
    {
        await CheckForUpdatesAsync(_shutdown.Token).ConfigureAwait(true);
        await OnUiThreadAsync(() => Settings.RecordCheck()).ConfigureAwait(true);

        if (_update is not null && InstallsAutomatically)
        {
            await Avalonia.Threading.Dispatcher.UIThread
                .InvokeAsync(() => InstallUpdateAsync(automatic: true))
                .ConfigureAwait(true);
        }
    }

    /// <summary>
    /// Whether an update found at launch is installed without a click.
    ///
    /// The user's setting, on unless they turned it off -- and never for a build stamped 0.0.0,
    /// which is a copy somebody built from source: every release is "newer" than it, and
    /// replacing a developer's build with the last release would undo whatever they were
    /// working on.
    /// </summary>
    public bool InstallsAutomatically
        => Settings.Current.AutoInstallEnabled && UpdateClient.CurrentVersion() > new Version(0, 0, 0, 0);

    /// <summary>
    /// Runs window state changes on the UI thread, wherever the caller is.
    ///
    /// The launch check runs on the pool on purpose (see where it is started), and its result
    /// used to be applied from there. Raising a property is marshalled for us, but a command's
    /// CanExecuteChanged is not: Avalonia's button reacts to it on the calling thread and throws.
    /// The throw landed after the banner had been told about the update and before the button
    /// had, so every update offered at launch came with an Update button that could not be
    /// pressed.
    /// </summary>
    private static Task OnUiThreadAsync(Action action)
    {
        if (Avalonia.Threading.Dispatcher.UIThread.CheckAccess())
        {
            action();
            return Task.CompletedTask;
        }

        return Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(action).GetTask();
    }

    /// <summary>
    /// Asks GitHub whether there is a newer release. Nothing is downloaded here.
    ///
    /// Checking and installing are separate steps. Installing what a launch check found happens
    /// only under the "install new versions on their own" setting (see
    /// <see cref="InstallsAutomatically"/>), only for signed releases, and only where it needs no
    /// prompt; everything else waits for a click on the banner.
    /// </summary>
    /// <returns>
    /// What to tell somebody who asked for this check. On launch nobody did, and the caller
    /// throws it away: a failed check is not news when it was nobody's idea. In Settings it is
    /// the whole point of having pressed the button.
    /// </returns>
    public async Task<string> CheckForUpdatesAsync(CancellationToken ct = default)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token, ct);

        try
        {
            using var client = new UpdateClient();
            var status = await client.CheckAsync(linked.Token).ConfigureAwait(true);

            if (status.Problem is { } problem)
                return Strings.Format("update.checkfailed", problem);

            if (!status.UpdateAvailable)
                return Strings.Format("update.newest", status.Current.ToString(3));

            var latest = status.Latest!;
            await OnUiThreadAsync(() => OfferUpdate(latest)).ConfigureAwait(true);

            return Strings.Format("update.available.status", latest.Version.ToString(3));
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            return Strings.Format("update.checkfailed", e.Message);
        }
    }
}
