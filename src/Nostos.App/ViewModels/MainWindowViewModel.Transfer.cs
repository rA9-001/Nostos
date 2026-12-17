using Nostos.Core;
using Nostos.Core.Localization;
using Nostos.Core.Settings;
using Nostos.Core.Updates;
using Nostos.Core.Watch;
using Nostos.Win32.Services;
using Win32Startup = Nostos.Win32.Services.StartupItems;

namespace Nostos.App.ViewModels;

/// <summary>
/// Taking Nostos to another PC: one click writes everything chosen here to a zip in Downloads,
/// and one file picked on the other PC (and one "apply") puts it back. Every tweak goes through
/// the same journal as a click on the Tweaks page, so Revert everything undoes them; startup
/// changes are switched back on the Startup page.
/// </summary>
public sealed partial class MainWindowViewModel
{
    public AsyncCommand ExportSettingsCommand => field ??= new AsyncCommand(ExportSettingsAsync);

    public AsyncCommand ConfirmImportCommand => field ??= new AsyncCommand(ImportSettingsAsync, () => !IsImporting);

    /// <summary>True while an import is being set up, which takes a while with many tweaks.</summary>
    public bool IsImporting
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                ConfirmImportCommand.RaiseCanExecuteChanged();
        }
    }

    public AsyncCommand CancelImportCommand => field ??= new AsyncCommand(() =>
    {
        PendingImport = null;
        return Task.CompletedTask;
    });

    /// <summary>What the last export or import did, in a sentence; null before either.</summary>
    public string? TransferNotice
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasTransferNotice));
        }
    }

    public bool HasTransferNotice => TransferNotice is not null;

    /// <summary>A file picked to import, waiting for "apply".</summary>
    public SettingsBundle? PendingImport
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(IsConfirmingImport));
                Raise(nameof(ImportQuestion));
            }
        }
    }

    public bool IsConfirmingImport => PendingImport is not null;

    public string ImportQuestion => PendingImport is { } b
        ? Strings.Format("transfer.import.question", b.Tweaks.Count, b.StartupOff.Count, b.StartLater.Count,
            b.ExportedUtc.ToLocalTime().ToString("d", System.Globalization.CultureInfo.CurrentCulture))
        : "";

    private async Task ExportSettingsAsync()
    {
        TransferNotice = null;
        try
        {
            IReadOnlyList<string> tweaks = [];
            if (_backend is not null)
                tweaks = [.. (await _backend.GetStatusAsync(_shutdown.Token).ConfigureAwait(true))
                    .Where(s => s.IsApplied && s.IsManagedByUs && !s.Tweak.Retired).Select(s => s.Tweak.Id).Order()];

            var path = await Task.Run(() =>
            {
                var delayed = DelayedStart.Delayed();
                var entries = Win32Startup.List(tasksAndServices: true);
                var watch = WatchSettings.Read(AppPaths.WatchSettingsPath) with { AppPath = null, Language = null };
                var bundle = new SettingsBundle(SettingsBundle.CurrentVersion, DateTime.UtcNow, UpdateClient.CurrentVersion().ToString(3),
                    tweaks,
                    [.. entries.Where(e => !e.IsEnabled && !delayed.Contains(e.Id)).Select(e => e.Name).Distinct().Order()],
                    [.. entries.Where(e => delayed.Contains(e.Id)).Select(e => e.Name).Distinct().Order()],
                    watch);
                var file = SettingsTransfer.FileFor(Win32.Apps.StorageMap.Downloads(), DateTime.Now);
                SettingsTransfer.Write(file, bundle, Strings.Get("transfer.note"));
                return file;
            }).ConfigureAwait(true);

            TransferNotice = Strings.Format("transfer.exported", Path.GetFileName(path));
            LiveStorageSource.Instance.Reveal(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            TransferNotice = Strings.Format("transfer.exportfailed", e.Message);
        }
    }

    /// <summary>The file the user picked: read it, and ask before applying anything.</summary>
    public void PrepareImport(string? path)
    {
        TransferNotice = null;
        PendingImport = path is null ? null : SettingsTransfer.Read(path);
        if (PendingImport is null)
            TransferNotice = Strings.Get("transfer.notafile");
    }

    private async Task ImportSettingsAsync()
    {
        if (PendingImport is not { } bundle || IsImporting)
            return;
        PendingImport = null;
        IsImporting = true;
        TransferNotice = Strings.Get("transfer.importing");
        try
        {
            await ApplyImportAsync(bundle).ConfigureAwait(true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidOperationException
                                      or TimeoutException or System.Security.SecurityException)
        {
            TransferNotice = Strings.Format("transfer.importfailed", e.Message);
        }
        finally
        {
            IsImporting = false;
        }
    }

    private async Task ApplyImportAsync(SettingsBundle bundle)
    {
        var applied = 0;
        if (_backend is not null)
        {
            var status = await _backend.GetStatusAsync(_shutdown.Token).ConfigureAwait(true);
            var already = status.Where(s => s.IsApplied).Select(s => s.Tweak.Id).ToHashSet(StringComparer.Ordinal);
            var known = status.Where(s => s.IsApplicable && !s.Tweak.Retired).Select(s => s.Tweak.Id).ToHashSet(StringComparer.Ordinal);
            foreach (var id in bundle.Tweaks.Where(id => known.Contains(id) && !already.Contains(id)))
            {
                var results = await _backend.ApplyAsync(id, ct: _shutdown.Token).ConfigureAwait(true);
                if (results.Count > 0 && results.All(r => r.Outcome is Core.Engine.Outcome.Applied or Core.Engine.Outcome.AlreadyApplied))
                    applied++;
            }
        }

        var (off, later) = await Task.Run(() =>
        {
            var entries = Win32Startup.List(tasksAndServices: true);
            var laterNames = bundle.StartLater.ToHashSet(StringComparer.OrdinalIgnoreCase);
            var delayed = entries.Where(e => e.IsEnabled && laterNames.Contains(e.Name) && DelayedStart.CanDelay(e))
                .Count(DelayedStart.Start);
            return (entries, delayed);
        }).ConfigureAwait(true);

        var offNames = bundle.StartupOff.ToHashSet(StringComparer.OrdinalIgnoreCase);
        var switchedOff = 0;
        if (_backend is not null)
        {
            foreach (var entry in off.Where(e => e.IsEnabled && offNames.Contains(e.Name)))
            {
                var result = await _backend.SetStartupEnabledAsync(entry.Id, false, _shutdown.Token).ConfigureAwait(true);
                if (result.Ok)
                    switchedOff++;
            }
        }

        if (bundle.Watch is { } watch)
            FileWatchSettingsStore.Instance.Write(watch with { Language = Strings.CodeOf(Strings.Language) });

        TransferNotice = Strings.Format("transfer.imported", applied, bundle.Tweaks.Count, switchedOff, later);
        try
        {
            await ReloadAsync().ConfigureAwait(true);
            await ReloadStartupAsync().ConfigureAwait(true);
        }
        catch (Exception e) when (e is IOException or InvalidOperationException or TimeoutException)
        {
            // Done either way; the pages catch up on their next read.
        }
    }
}
