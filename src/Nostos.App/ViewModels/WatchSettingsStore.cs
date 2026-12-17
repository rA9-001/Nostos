using Nostos.Core;
using Nostos.Core.Localization;
using Nostos.Core.Watch;
using Nostos.Win32.Notifications;

namespace Nostos.App.ViewModels;

/// <summary>
/// Where the Watcher tab keeps the user's choices for the watcher, and how it shows a test
/// notification. Behind an interface so a test neither writes the file nor puts a notification
/// on the screen.
/// </summary>
public interface IWatchSettingsStore
{
    WatchSettings Read();

    void Write(WatchSettings settings);

    /// <summary>Shows one alert, the same way the watcher does. Does not wait for it to go.</summary>
    void ShowAlert(WatchAlert alert);

}

/// <summary>The real one: the file beside the watcher's log, which the watcher reads on every look.</summary>
public sealed class FileWatchSettingsStore : IWatchSettingsStore
{
    public static readonly FileWatchSettingsStore Instance = new();

    public WatchSettings Read() => WatchSettings.Read(AppPaths.WatchSettingsPath);

    /// <summary>With where this Nostos.exe is, so the watcher's alerts open the copy in use.</summary>
    public void Write(WatchSettings settings)
        => (settings with { AppPath = Environment.ProcessPath }).Write(AppPaths.WatchSettingsPath);

    public void ShowAlert(WatchAlert alert)
        => new Thread(() =>
        {
            if (PopupAlert.Show(alert, WatchAlerts.Caption, WatchAlerts.Action))
                PopupAlert.OpenApp(Environment.ProcessPath, WatchAlerts.OpenArgument);
        }) { IsBackground = true }.Start();

    /// <summary>
    /// Tells the watcher which language to word its notifications in, when that changed. Called
    /// at start and when the user switches language.
    /// </summary>
    public void SyncLanguage()
    {
        var current = Read();
        var code = Strings.CodeOf(Strings.Language);
        if (current.Language != code || current.AppPath != Environment.ProcessPath)
            Write(current with { Language = code });
    }
}

/// <summary>For tests: remembers instead of writing, collects instead of showing.</summary>
public sealed class MemoryWatchSettingsStore : IWatchSettingsStore
{
    public WatchSettings Current { get; set; } = WatchSettings.Default;

    public List<WatchAlert> Shown { get; } = [];


    public WatchSettings Read() => Current;

    public void Write(WatchSettings settings) => Current = settings;

    public void ShowAlert(WatchAlert alert) => Shown.Add(alert);
}
