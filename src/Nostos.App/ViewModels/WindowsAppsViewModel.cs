using System.Collections.ObjectModel;
using Avalonia.Media.Imaging;
using Nostos.Core;
using Nostos.Core.Localization;
using Nostos.Win32.Apps;

namespace Nostos.App.ViewModels;

/// <summary>How a Windows app is grouped: what removing it costs.</summary>
public enum WindowsAppKind
{
    /// <summary>Windows' own small tools that most people use. Offered back when missing.</summary>
    Useful,

    /// <summary>Promotions, trials and apps that do nothing for most people.</summary>
    Safe,

    /// <summary>Useful to some and not others: whether to keep it is a matter of taste.</summary>
    Choice,

    /// <summary>Needed for Xbox, Game Pass and the sign-in some games use.</summary>
    Xbox,
}

/// <summary>A Windows app Nostos knows about, by its package name and the Store id that brings it back.</summary>
/// <param name="IconId">
/// The Store catalogue id the logo is fetched by, when the app cannot be installed by its id any
/// more but the catalogue still has its artwork. Otherwise the Store id is used.
/// </param>
public sealed record WindowsAppInfo(string Package, string Name, WindowsAppKind Kind, string? StoreId, string English, string German,
    string? IconId = null)
{
    public string? CatalogueId => IconId ?? StoreId;

    public string Description => Strings.Language == Language.German ? German : English;
}

/// <summary>Where Windows apps are read and changed. An interface so the view can be tested without changing any.</summary>
public interface IWindowsAppsSource
{
    IReadOnlySet<string> Installed();

    /// <summary>Removes it for this account. Null when it went, otherwise why not.</summary>
    Task<string?> RemoveAsync(string package);

    /// <summary>Installs it again from the Microsoft Store.</summary>
    Task<AppUpdateResult> RestoreAsync(string storeId);

    /// <summary>The logo inside the installed package, if it is installed.</summary>
    string? LocalLogo(string package);

    /// <summary>The Store's logo for each catalogue id it has one for.</summary>
    Task<IReadOnlyDictionary<string, string>> StoreLogosAsync(IReadOnlyCollection<string> ids);
}

public sealed class LiveWindowsAppsSource : IWindowsAppsSource
{
    public static readonly LiveWindowsAppsSource Instance = new();

    public IReadOnlySet<string> Installed() => WindowsApps.InstalledNames();

    public Task<string?> RemoveAsync(string package) => Task.Run(() => WindowsApps.RemoveAsync(package));

    public Task<AppUpdateResult> RestoreAsync(string storeId) => Task.Run(() => Winget.UpdateAsync(Winget.StorePrefix + storeId));

    public string? LocalLogo(string package) => WindowsApps.LogoOf(package);

    public Task<IReadOnlyDictionary<string, string>> StoreLogosAsync(IReadOnlyCollection<string> ids) =>
        Task.Run(() => StoreIcons.FetchAsync(ids, Path.Combine(AppPaths.Root, "store-icons")));
}

/// <summary>One Windows app on the page.</summary>
public sealed class WindowsAppRow(WindowsAppInfo info) : ObservableObject
{
    public WindowsAppInfo Info { get; } = info;
    public string Name => Info.Name;
    public string Description => Info.Description;
    public string Monogram => Name[..1];

    /// <summary>The app's own logo: from its package when installed, otherwise the Store's.</summary>
    public Bitmap? Icon
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasIcon));
        }
    }

    public bool HasIcon => Icon is not null;

    public bool IsInstalled
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            RaiseState();
        }
    }

    public bool IsWorking
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            RaiseState();
        }
    }

    public string? Problem
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasProblem));
        }
    }

    public bool HasProblem => Problem is not null;

    public bool CanRemove => IsInstalled && !IsWorking;

    public bool CanRestore => !IsInstalled && !IsWorking && Info.StoreId is not null;

    /// <summary>Removed, and not something this page can bring back.</summary>
    public bool CannotRestore => !IsInstalled && !IsWorking && Info.StoreId is null;

    public string StatusText => Strings.Get(IsWorking ? "winapps.working" : IsInstalled ? "winapps.installed" : "winapps.removed");

    public string StatusBrushKey => IsInstalled ? "RiskSafe" : "Muted";

    private void RaiseState()
    {
        Raise(nameof(CanRemove));
        Raise(nameof(CanRestore));
        Raise(nameof(CannotRestore));
        Raise(nameof(StatusText));
        Raise(nameof(StatusBrushKey));
    }

    public void RefreshText() => Raise(null);
}

/// <summary>A group on the page, with the one-click action that suits it.</summary>
public sealed class WindowsAppGroup(WindowsAppKind kind) : ObservableObject
{
    public WindowsAppKind Kind => kind;
    public ObservableCollection<WindowsAppRow> Rows { get; } = [];
    public string Heading => Strings.Get($"winapps.group.{kind.ToString().ToLowerInvariant()}");
    public string Note => Strings.Get($"winapps.group.{kind.ToString().ToLowerInvariant()}.note");

    /// <summary>The missing ones the Store can bring back. Every group has this.</summary>
    public int RestoreCount => Rows.Count(r => r.CanRestore);

    public bool HasRestoreAll => RestoreCount > 0;

    public string RestoreAllText => Strings.Format("winapps.restoreall", RestoreCount);

    /// <summary>
    /// Whether removing the whole group in one click makes sense. Not for Windows' useful tools,
    /// which nobody wants gone all at once, and not for Xbox, whose sign-in games need: those go
    /// one at a time, each a decision of its own.
    /// </summary>
    public bool OffersRemoveAll => kind is WindowsAppKind.Safe or WindowsAppKind.Choice;

    public int RemoveCount => OffersRemoveAll ? Rows.Count(r => r.CanRemove) : 0;

    public bool HasRemoveAll => RemoveCount > 0;

    public string RemoveAllText => Strings.Format("winapps.removeall", RemoveCount);

    public void RaiseBulk()
    {
        Raise(nameof(RestoreCount));
        Raise(nameof(HasRestoreAll));
        Raise(nameof(RestoreAllText));
        Raise(nameof(RemoveCount));
        Raise(nameof(HasRemoveAll));
        Raise(nameof(RemoveAllText));
    }

    public void RefreshText()
    {
        foreach (var row in Rows)
            row.RefreshText();
        Raise(null);
    }
}

/// <summary>
/// The Windows apps view of the Apps page: Microsoft's apps, grouped by what removing them costs,
/// with each one removable and, where the Store has it, back in one click.
///
/// A fixed list rather than everything Microsoft signed, because the list is the judgement: which
/// are promotions, which are Windows' own useful tools, and which Xbox and Game Pass need. A package
/// not on it is not offered, so nothing here can take away part of Windows itself.
/// </summary>
public sealed class WindowsAppsViewModel : ObservableObject
{
    public static readonly IReadOnlyList<WindowsAppInfo> Known =
    [
        new("Microsoft.WindowsCalculator", "Calculator", WindowsAppKind.Useful, "9WZDNCRFHVN5", "Windows' calculator.", "Der Rechner von Windows."),
        new("Microsoft.Windows.Photos", "Photos", WindowsAppKind.Useful, "9WZDNCRFJBH4", "Opens pictures when you double-click them.", "Öffnet Bilder per Doppelklick."),
        new("Microsoft.ScreenSketch", "Snipping Tool", WindowsAppKind.Useful, "9MZ95KL8MR0L", "Screenshots with Win+Shift+S.", "Screenshots mit Win+Umschalt+S."),
        new("Microsoft.WindowsTerminal", "Terminal", WindowsAppKind.Useful, "9N0DX20HK701", "The modern command line.", "Die moderne Befehlszeile."),
        new("Microsoft.WindowsNotepad", "Notepad", WindowsAppKind.Useful, "9MSMLRH6LZF3", "Plain text files.", "Einfache Textdateien."),
        new("Microsoft.Paint", "Paint", WindowsAppKind.Useful, "9PCFS5B6T72H", "Simple drawing and image editing.", "Einfaches Zeichnen und Bildbearbeitung."),
        new("Microsoft.WindowsCamera", "Camera", WindowsAppKind.Useful, "9WZDNCRFJBBG", "Photos and video from your webcam.", "Fotos und Videos mit der Webcam."),
        new("Microsoft.WindowsAlarms", "Clock", WindowsAppKind.Useful, "9WZDNCRFJ3PR", "Alarms, timers and a stopwatch.", "Wecker, Timer und Stoppuhr."),
        new("Microsoft.ZuneMusic", "Media Player", WindowsAppKind.Useful, "9WZDNCRFJ3PT", "Plays music and videos.", "Spielt Musik und Videos ab."),
        new("Microsoft.WindowsSoundRecorder", "Sound Recorder", WindowsAppKind.Useful, "9WZDNCRFHWKN", "Records audio from the microphone.", "Nimmt Audio vom Mikrofon auf."),
        new("Microsoft.MicrosoftStickyNotes", "Sticky Notes", WindowsAppKind.Useful, "9NBLGGH4QGHW", "Quick notes on the desktop.", "Schnelle Notizen auf dem Desktop."),

        new("Clipchamp.Clipchamp", "Clipchamp", WindowsAppKind.Safe, "9P1J8S7CCWWT", "Microsoft's video editor, mostly an online service.", "Der Videoeditor von Microsoft, vor allem ein Online-Dienst."),
        new("Microsoft.BingNews", "News", WindowsAppKind.Safe, "9WZDNCRFHVFW", "Microsoft's news feed.", "Der Nachrichten-Feed von Microsoft."),
        new("Microsoft.BingWeather", "Weather", WindowsAppKind.Safe, "9WZDNCRFJ3Q2", "Weather forecasts, also in the browser.", "Wettervorhersage, auch im Browser."),
        new("Microsoft.Getstarted", "Tips", WindowsAppKind.Safe, null, "Tips about Windows.", "Tipps zu Windows.", "9WZDNCRDTBJJ"),
        new("Microsoft.GetHelp", "Get Help", WindowsAppKind.Safe, "9PKDZBMV1H3T", "Microsoft's support chat.", "Der Support-Chat von Microsoft."),
        new("Microsoft.MicrosoftSolitaireCollection", "Solitaire", WindowsAppKind.Safe, null, "Card games, with ads.", "Kartenspiele, mit Werbung.", "9WZDNCRFHWD2"),
        new("Microsoft.WindowsFeedbackHub", "Feedback Hub", WindowsAppKind.Safe, "9NBLGGH4R32N", "Sends feedback to Microsoft.", "Schickt Rückmeldungen an Microsoft."),
        new("Microsoft.WindowsMaps", "Maps", WindowsAppKind.Safe, null, "Offline maps, which Microsoft has discontinued.", "Offline-Karten, die Microsoft eingestellt hat.", "9WZDNCRDTBVB"),
        new("Microsoft.PowerAutomateDesktop", "Power Automate", WindowsAppKind.Safe, "9NFTCH6J7FHV", "Automates tasks; for businesses mostly.", "Automatisiert Abläufe, vor allem für Firmen."),
        new("MicrosoftCorporationII.MicrosoftFamily", "Family Safety", WindowsAppKind.Safe, "9PDJDJS743XF", "Parental controls, also on the web.", "Kinderschutz, auch im Web."),
        new("Microsoft.Windows.DevHome", "Dev Home", WindowsAppKind.Safe, "9N8MHTPHNGVV", "A dashboard for developers, which Microsoft has discontinued.", "Ein Dashboard für Entwickler, das Microsoft eingestellt hat."),
        new("Microsoft.ZuneVideo", "Movies & TV", WindowsAppKind.Safe, "9WZDNCRFJ3P2", "Microsoft's film store; Media Player plays videos too.", "Microsofts Film-Shop; Media Player spielt Videos ebenfalls ab."),
        new("Microsoft.MicrosoftOfficeHub", "Microsoft 365 app", WindowsAppKind.Safe, "9WZDNCRD29V9", "Advertises Microsoft 365. Office itself is not touched.", "Wirbt für Microsoft 365. Office selbst bleibt unberührt."),
        new("Microsoft.BingSearch", "Bing Search", WindowsAppKind.Safe, "9NZBF4GT040C", "Bing results in the Start menu search.", "Bing-Ergebnisse in der Startmenü-Suche."),
        new("Microsoft.549981C3F5F10", "Cortana", WindowsAppKind.Safe, null, "Microsoft's old assistant, which it has discontinued.", "Microsofts alter Assistent, den es eingestellt hat.", "9NFFX4SZZ23L"),
        new("Microsoft.People", "People", WindowsAppKind.Safe, null, "An address book few use.", "Ein Adressbuch, das kaum jemand nutzt.", "9NBLGGH10PG8"),

        new("Microsoft.Copilot", "Copilot", WindowsAppKind.Choice, "9NHT9RB2F4HD", "Microsoft's AI assistant.", "Microsofts KI-Assistent."),
        new("Microsoft.OutlookForWindows", "Outlook (new)", WindowsAppKind.Choice, "9NRX63209R7B", "Microsoft's new mail app. Classic Outlook is not touched.", "Die neue Mail-App von Microsoft. Das klassische Outlook bleibt unberührt."),
        new("MSTeams", "Microsoft Teams", WindowsAppKind.Choice, "XP8BT8DW290MPQ", "Chat and meetings, for work or personal use.", "Chat und Besprechungen, beruflich oder privat."),
        new("Microsoft.YourPhone", "Phone Link", WindowsAppKind.Choice, "9NMPJ99VJBWV", "Your phone's messages and photos on the PC.", "Nachrichten und Fotos vom Handy auf dem PC."),
        new("Microsoft.Todos", "To Do", WindowsAppKind.Choice, "9NBLGGH5R558", "Lists and reminders.", "Listen und Erinnerungen."),
        new("MicrosoftCorporationII.QuickAssist", "Quick Assist", WindowsAppKind.Choice, "9P7BP5VNWKX5", "Lets someone help you remotely. Scammers use it too.", "Lässt jemanden aus der Ferne helfen. Auch Betrüger nutzen es."),

        new("Microsoft.GamingApp", "Xbox", WindowsAppKind.Xbox, "9MV0B5HZVK9Z", "Game Pass, and installing Xbox PC games.", "Game Pass und das Installieren von Xbox-PC-Spielen."),
        new("Microsoft.XboxGamingOverlay", "Game Bar", WindowsAppKind.Xbox, "9NZKPSTSNW4P", "Win+G: recording, FPS, Xbox chat.", "Win+G: Aufnahme, FPS, Xbox-Chat."),
        new("Microsoft.XboxIdentityProvider", "Xbox sign-in", WindowsAppKind.Xbox, "9WZDNCRD1HKW", "The Xbox sign-in many PC games use, Minecraft and Forza among them.", "Die Xbox-Anmeldung, die viele PC-Spiele nutzen, darunter Minecraft und Forza."),
    ];

    private readonly IWindowsAppsSource _source;
    private readonly Func<WindowsAppRow, bool, bool, Task> _record;

    public WindowsAppsViewModel(IWindowsAppsSource? source = null, Func<WindowsAppRow, bool, bool, Task>? record = null)
    {
        _source = source ?? LiveWindowsAppsSource.Instance;
        _record = record ?? ((_, _, _) => Task.CompletedTask);

        Groups = [.. new[] { WindowsAppKind.Useful, WindowsAppKind.Safe, WindowsAppKind.Choice, WindowsAppKind.Xbox }
            .Select(kind =>
            {
                var group = new WindowsAppGroup(kind);
                foreach (var info in Known.Where(k => k.Kind == kind))
                    group.Rows.Add(new WindowsAppRow(info));
                return group;
            })];

        RemoveCommand = new AsyncCommand(p => p is WindowsAppRow { CanRemove: true } row ? RunAsync([row], remove: true) : Task.CompletedTask,
            _ => !IsBusy);
        RestoreCommand = new AsyncCommand(p => p is WindowsAppRow { CanRestore: true } row ? RunAsync([row], remove: false) : Task.CompletedTask,
            _ => !IsBusy);
        // A group as the parameter means that group; none means the whole page.
        RestoreAllCommand = new AsyncCommand(p => RunAsync(
            [.. (p is WindowsAppGroup g ? g.Rows : Groups.SelectMany(x => x.Rows)).Where(r => r.CanRestore)], remove: false),
            _ => !IsBusy);
        RemoveAllCommand = new AsyncCommand(p => p is WindowsAppGroup { OffersRemoveAll: true } g
                ? RunAsync([.. g.Rows.Where(r => r.CanRemove)], remove: true)
                : Task.CompletedTask,
            _ => !IsBusy);
    }

    public ActivityTracker Activity { get; set; } = new();

    public IReadOnlyList<WindowsAppGroup> Groups { get; }

    public AsyncCommand RemoveCommand { get; }
    public AsyncCommand RestoreCommand { get; }
    public AsyncCommand RestoreAllCommand { get; }
    public AsyncCommand RemoveAllCommand { get; }

    /// <summary>Everything on the page the Store can bring back.</summary>
    public int RestorableCount => Groups.Sum(g => g.RestoreCount);

    public bool HasRestorable => RestorableCount > 0;

    public string RestoreEverythingText => Strings.Format("winapps.restoreeverything", RestorableCount);

    /// <summary>Raised after a change, so History and the list of installed programs follow.</summary>
    public event Func<Task>? Changed;

    public bool IsBusy
    {
        get;
        private set
        {
            if (!SetField(ref field, value))
                return;
            RemoveCommand.RaiseCanExecuteChanged();
            RestoreCommand.RaiseCanExecuteChanged();
            RestoreAllCommand.RaiseCanExecuteChanged();
            RemoveAllCommand.RaiseCanExecuteChanged();
        }
    }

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

    /// <summary>How many of the whole list are here and how many are not, so a group's button is not read as the total.</summary>
    public string Summary
    {
        get
        {
            var rows = Groups.SelectMany(g => g.Rows).ToList();
            var installed = rows.Count(r => r.IsInstalled);
            return Strings.Format("winapps.summary", installed, rows.Count, rows.Count - installed);
        }
    }

    /// <summary>Reads which are here. Quick: a registry read, no PowerShell.</summary>
    public void Load()
    {
        var installed = _source.Installed();
        foreach (var row in Groups.SelectMany(g => g.Rows))
            row.IsInstalled = installed.Contains(row.Info.Package);
        foreach (var group in Groups)
            group.RaiseBulk();
        Raise(nameof(Summary));
        Raise(nameof(RestorableCount));
        Raise(nameof(HasRestorable));
        Raise(nameof(RestoreEverythingText));

        _icons ??= LoadIconsAsync();
    }

    private Task? _icons;

    /// <summary>Finished once every row has the best logo there is. For tests.</summary>
    public Task IconsLoaded => _icons ?? Task.CompletedTask;

    /// <summary>
    /// Logos, once per visit: the installed ones from their packages, the rest from the Store.
    /// Read on the pool; only the bitmaps are made here, because Avalonia wants them made on the
    /// thread that draws them.
    /// </summary>
    private async Task LoadIconsAsync()
    {
        try
        {
            var rows = Groups.SelectMany(g => g.Rows).ToList();
            var local = await Task.Run(() => rows
                .Where(r => r.IsInstalled)
                .Select(r => (Row: r, File: _source.LocalLogo(r.Info.Package)))
                .Where(x => x.File is not null)
                .ToList()).ConfigureAwait(true);
            foreach (var (row, file) in local)
                row.Icon = Picture(file!);

            var missing = rows.Where(r => r.Icon is null && r.Info.CatalogueId is not null).ToList();
            if (missing.Count == 0)
                return;

            var store = await _source.StoreLogosAsync([.. missing.Select(r => r.Info.CatalogueId!)]).ConfigureAwait(true);
            foreach (var row in missing)
            {
                if (store.TryGetValue(row.Info.CatalogueId!, out var file))
                    row.Icon = Picture(file);
            }
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            // No logos is what the initials are for.
        }
    }

    private static Bitmap? Picture(string file)
    {
        try
        {
            using var stream = File.OpenRead(file);
            return Bitmap.DecodeToWidth(stream, 64, BitmapInterpolationMode.HighQuality);
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return null;
        }
    }

    private async Task RunAsync(IReadOnlyList<WindowsAppRow> rows, bool remove)
    {
        if (rows.Count == 0)
            return;

        IsBusy = true;
        Notice = null;
        await using var activity = Activity.Begin(
            Strings.Format(remove ? "winapps.activity.remove" : "winapps.activity.restore", rows.Count),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);

        var done = 0;
        try
        {
            for (var i = 0; i < rows.Count; i++)
            {
                var row = rows[i];
                activity.Report(i, rows.Count, Strings.Format(remove ? "winapps.step.remove" : "winapps.step.restore", i + 1, rows.Count, row.Name));
                row.Problem = null;
                row.IsWorking = true;

                string? problem;
                try
                {
                    problem = remove
                        ? await _source.RemoveAsync(row.Info.Package).ConfigureAwait(true)
                        : await _source.RestoreAsync(row.Info.StoreId!).ConfigureAwait(true) is { Succeeded: false } failed
                            ? failed.Message ?? Strings.Get("winapps.failed")
                            : null;
                }
                catch (Exception e) when (e is not OutOfMemoryException)
                {
                    problem = e.Message;
                }

                row.IsWorking = false;
                row.Problem = problem;
                if (problem is null)
                    done++;

                try
                {
                    await _record(row, remove, problem is null).ConfigureAwait(true);
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                {
                    // History not being written is no reason to stop.
                }
            }

            activity.Report(rows.Count, rows.Count, null);

            // What Windows says, not what was hoped: re-read rather than assumed.
            Load();
        }
        finally
        {
            IsBusy = false;
        }

        var failedCount = rows.Count - done;
        Notice = failedCount == 0
            ? Strings.Format(remove ? "winapps.done.removed" : "winapps.done.restored", done)
            : Strings.Format("winapps.done.some", done, failedCount);

        if (Changed is { } handler)
            await handler().ConfigureAwait(true);
    }

    public void RefreshText()
    {
        foreach (var group in Groups)
            group.RefreshText();
        Raise(nameof(Summary));
        Raise(nameof(RestoreEverythingText));
    }
}
