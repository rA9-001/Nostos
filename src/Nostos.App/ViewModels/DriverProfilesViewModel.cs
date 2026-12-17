using System.Globalization;
using Nostos.App.Backends;
using Nostos.Core;
using Nostos.Core.Engine;
using Nostos.Core.Journal;
using Nostos.Core.Localization;
using Nostos.Ipc;
using Nostos.Tweaks.Native;
using Nostos.Win32.Nvidia;

namespace Nostos.App.ViewModels;

/// <summary>
/// What the NVIDIA tab reads from the driver. An interface so the tab can be tested on a
/// machine, or a CI runner, that has no NVIDIA card.
/// </summary>
public interface IDriverProfileSource
{
    /// <summary>Null when the driver can be read, otherwise why not.</summary>
    string? Unavailable { get; }

    IReadOnlyList<DriverProfile> ListProfiles();

    /// <summary>One profile, re-read; null when it no longer exists.</summary>
    DriverProfile? ReadProfile(string profile);

    IReadOnlyList<DriverSetting> ReadProfileSettings(string profile);

    IReadOnlyDictionary<uint, DriverSetting?> ReadSettings(string profile, IEnumerable<uint> settingIds);

    IReadOnlyList<DriverSettingInfo> ListKnownSettings();
}

/// <summary>The real driver.</summary>
public sealed class NvidiaDriverProfileSource : IDriverProfileSource
{
    public static NvidiaDriverProfileSource Instance { get; } = new();

    public string? Unavailable => DriverProfiles.Unavailable;

    public IReadOnlyList<DriverProfile> ListProfiles() => DriverProfiles.ListProfiles();

    public DriverProfile? ReadProfile(string profile) => DriverProfiles.ReadProfile(profile);

    public IReadOnlyList<DriverSetting> ReadProfileSettings(string profile) => DriverProfiles.ReadProfileSettings(profile);

    public IReadOnlyDictionary<uint, DriverSetting?> ReadSettings(string profile, IEnumerable<uint> settingIds)
        => DriverProfiles.ReadSettings(profile, settingIds);

    public IReadOnlyList<DriverSettingInfo> ListKnownSettings() => DriverProfiles.ListKnownSettings();
}

/// <summary>
/// One change in the journal that has not been undone, as far as the NVIDIA tab cares.
/// </summary>
/// <param name="CreatedProfile">
/// True for a program whose attaching also created its profile. Undoing that one is what removes
/// the profile, so it has to be undone after any other program Nostos put on the same profile;
/// see <see cref="DriverProfilesViewModel"/>'s program removal.
/// </param>
public sealed record OutstandingChange(string Id, bool CreatedProfile = false);

/// <summary>Which of a profile's settings the middle column lists.</summary>
public enum DriverSettingsView
{
    /// <summary>What the profile stores, plus the common settings. The default.</summary>
    Stored,

    /// <summary>Every setting the driver knows, as this profile resolves it.</summary>
    All,

    /// <summary>Only values NVIDIA did not put there.</summary>
    Changed,

    /// <summary>Only values this profile stores that differ from what the global profile would give.</summary>
    DiffersFromGlobal,
}

/// <summary>One entry in the "show" picker.</summary>
public sealed record DriverSettingsViewOption(DriverSettingsView View, string Label)
{
    public override string ToString() => Label;
}

/// <summary>
/// The NVIDIA tab: every driver profile, every setting on it, and a way to change one.
///
/// Reads go straight to the driver from this process, the way the startup list does, because
/// they need no privilege. Writes go through the backend as tweaks with ids the registry
/// resolves (<see cref="DriverSettingTweak"/> and <see cref="DriverAppTweak"/>), which is what
/// puts each one in the journal before the driver is touched and makes it undoable from here,
/// from History, and by <c>nos revert --all</c>.
///
/// Nothing is read until the tab is first opened. Listing eight thousand profiles takes most
/// of a second, and somebody who never looks at this tab should never pay for it.
/// </summary>
public sealed class DriverProfilesViewModel : ObservableObject
{
    /// <summary>
    /// The settings people open this tab for, pinned at the top of every profile with a note on
    /// what each does. Only settings NVIDIA's SDK documents: the Control Panel's "Low Latency
    /// Mode" also has an undocumented half, and an id nobody publishes is not something to pin.
    /// </summary>
    public static readonly IReadOnlyList<uint> CommonSettings =
    [
        0x1057EB71, // Power management mode
        0x007BA09E, // Maximum pre-rendered frames
        0x10835002, // Frame Rate Limiter
        0x00A879CF, // Vertical Sync
        0x10A879CF, // G-SYNC (per application)
        0x0064B541, // Preferred refresh rate
        0x00CE2691, // Texture filtering - Quality
        0x00198FFF, // Shader Cache
    ];

    private readonly Func<IOptimizerBackend?> _backend;
    private readonly IDriverProfileSource _source;
    private readonly Func<CancellationToken, Task<IReadOnlyCollection<OutstandingChange>>> _outstanding;
    private readonly Func<int?> _refreshRate;
    private IReadOnlyList<DriverSuggestionRow>? _suggestions;

    private IReadOnlyList<DriverProfileRow> _allProfiles = [];
    private HashSet<string> _gameExes = new(StringComparer.OrdinalIgnoreCase);
    private HashSet<string> _gameNames = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// The games on this PC, by name and the programs that could be each one. Read when the
    /// tab loads, so the list can open on the profiles that matter here instead of the
    /// thousands the driver ships for games this PC has never seen.
    /// </summary>
    public Func<IReadOnlyList<(string Name, IReadOnlyList<string> Exes)>> Games { get; set; } = () => [];
    private IReadOnlyDictionary<uint, DriverSettingInfo> _known = new Dictionary<uint, DriverSettingInfo>();
    private HashSet<string> _changed = new(StringComparer.OrdinalIgnoreCase);
    private HashSet<string> _createdProfiles = new(StringComparer.OrdinalIgnoreCase);
    private List<DriverSettingRow> _allSettings = [];
    private bool _loaded;
    private int _settingsVersion;
    private string? _lastUnavailable;

    /// <param name="outstanding">
    /// The journal's un-reverted ids, for the "changed by Nostos" marks and the undo buttons.
    /// Defaults to reading the journal file, which is what the app's own half writes these to.
    /// </param>
    public DriverProfilesViewModel(
        Func<IOptimizerBackend?> backend,
        IDriverProfileSource? source = null,
        Func<CancellationToken, Task<IReadOnlyCollection<OutstandingChange>>>? outstanding = null,
        Func<int?>? refreshRate = null)
    {
        _backend = backend;
        _refreshRate = refreshRate ?? Nostos.Win32.Services.DisplayInfo.PrimaryRefreshRate;
        _source = source ?? NvidiaDriverProfileSource.Instance;
        _outstanding = outstanding ?? ReadOutstandingAsync;

        RefreshCommand = new AsyncCommand(() => LoadAsync(force: true));
        ApplyCommand = new AsyncCommand(ApplyAsync, () => CanApply);
        UndoCommand = new AsyncCommand(UndoAsync, () => CanUndo);
        ResetCommand = new AsyncCommand(ResetAsync, () => CanReset);
        StartNewProfileCommand = new AsyncCommand(() =>
        {
            IsCreatingProfile = true;
            return Task.CompletedTask;
        });
        CancelNewProfileCommand = new AsyncCommand(() =>
        {
            IsCreatingProfile = false;
            NewProfileName = "";
            NewProfileApp = "";
            return Task.CompletedTask;
        });
        CreateProfileCommand = new AsyncCommand(CreateProfileAsync, () => !IsBusy);
        AddAppCommand = new AsyncCommand(AddAppAsync, () => !IsBusy && CanAttachPrograms);
        RemoveAppCommand = new AsyncCommand(p => p is string app ? RemoveAppAsync(app) : Task.CompletedTask, _ => !IsBusy);
        ShowSettingsCommand = new AsyncCommand(() =>
        {
            ShowSuggestions = false;
            return Task.CompletedTask;
        });
        ShowSuggestedCommand = new AsyncCommand(() =>
        {
            ShowSuggestions = true;
            return Task.CompletedTask;
        });
        ApplySuggestionCommand = new AsyncCommand(
            p => p is DriverSuggestionRow row ? ApplySuggestionAsync(row) : Task.CompletedTask, _ => !IsBusy);
        UndoSuggestionCommand = new AsyncCommand(
            p => p is DriverSuggestionRow row ? UndoSuggestionAsync(row) : Task.CompletedTask, _ => !IsBusy);

        SettingsViews = BuildViews();
        SelectedSettingsView = SettingsViews[0];
    }

    private static IReadOnlyList<DriverSettingsViewOption> BuildViews() =>
    [
        new(DriverSettingsView.Stored, Strings.Get("nvidia.view.stored")),
        new(DriverSettingsView.All, Strings.Get("nvidia.view.all")),
        new(DriverSettingsView.Changed, Strings.Get("nvidia.view.changed")),
        new(DriverSettingsView.DiffersFromGlobal, Strings.Get("nvidia.view.differs")),
    ];

    public AsyncCommand RefreshCommand { get; }

    /// <summary>
    /// Raised after every change this tab sends, whatever its outcome. The window listens so its
    /// History tab and its "changes managed" count include driver changes, which it would
    /// otherwise only learn about on its next full refresh.
    /// </summary>
    public event Func<Task>? ChangesMade;

    /// <summary>
    /// How many NVIDIA changes the journal holds that have not been undone. Read whether or not
    /// the tab has been opened: "Revert everything" has to know there is something to revert.
    /// </summary>
    public async Task<int> CountOutstandingAsync()
    {
        try
        {
            var changes = await _outstanding(CancellationToken.None).ConfigureAwait(true);
            return changes.Count(c => NvidiaChanges.Owns(c.Id));
        }
        catch
        {
            return 0;
        }
    }

    /// <summary>
    /// Re-reads everything after something outside this tab undid changes -- "Revert
    /// everything", or the removal flow -- so the marks and undo buttons are not left showing
    /// changes that are gone. Nothing happens for a tab nobody has opened.
    /// </summary>
    public Task RefreshAfterRevertAsync()
    {
        if (!_loaded || UnavailableText is not null)
            return Task.CompletedTask;

        // Whatever the last change on this tab said, it no longer describes the machine.
        Notice = null;
        Error = null;
        return LoadAsync(force: true);
    }

    public AsyncCommand ApplyCommand { get; }

    public AsyncCommand UndoCommand { get; }

    public AsyncCommand ResetCommand { get; }

    public AsyncCommand StartNewProfileCommand { get; }

    public AsyncCommand CancelNewProfileCommand { get; }

    public AsyncCommand CreateProfileCommand { get; }

    public AsyncCommand AddAppCommand { get; }

    public AsyncCommand RemoveAppCommand { get; }

    public AsyncCommand ShowSettingsCommand { get; }

    public AsyncCommand ShowSuggestedCommand { get; }

    public AsyncCommand ApplySuggestionCommand { get; }

    public AsyncCommand UndoSuggestionCommand { get; }

    // ------------------------------------------------------------- suggested

    /// <summary>
    /// Which half of the tab is showing for the open profile: every setting, or the few changes
    /// with evidence behind them. Switching reads nothing it does not need: the suggestions are
    /// three settings' worth of reading.
    /// </summary>
    public bool ShowSuggestions
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            Raise(nameof(ShowSettings));
            if (value)
                SuggestionsLoaded = LoadSuggestionsAsync();
        }
    } = true;

    public bool ShowSettings => !ShowSuggestions;

    /// <summary>
    /// The suggestions, built the first time they are shown. The display's refresh rate is read
    /// then, once: the frame cap is prefilled from it.
    /// </summary>
    public IReadOnlyList<DriverSuggestionRow> Suggestions
        => _suggestions ??= [.. DriverSuggestion.All.Select(s => new DriverSuggestionRow(s, _refreshRate()))];

    /// <summary>The last read of where the suggestions stand. What a test waits on.</summary>
    public Task SuggestionsLoaded { get; private set; } = Task.CompletedTask;

    private async Task LoadSuggestionsAsync()
    {
        if (SelectedProfile is not { } profile || !_loaded || UnavailableText is not null)
            return;

        var rows = Suggestions;
        var ids = rows.SelectMany(r => r.Suggestion.Values.Select(v => v.SettingId)).Distinct().ToList();
        try
        {
            var current = await Task.Run(() => _source.ReadSettings(profile.Name, ids)).ConfigureAwait(true);

            // Read for a profile somebody has since clicked away from: not this one's to show.
            if (!ReferenceEquals(profile, SelectedProfile))
                return;

            var defaults = ids.ToDictionary(id => id, DefaultFor);
            foreach (var row in rows)
            {
                var nostos = row.Suggestion.Values.Any(v =>
                    _changed.Contains(DriverSettingTweak.IdFor(profile.Name, v.SettingId)));
                row.Update(current, defaults, profile.IsGlobal, nostos);
            }
        }
        catch (Exception e)
        {
            Error = e.Message;
        }
    }

    private async Task ApplySuggestionAsync(DriverSuggestionRow row)
    {
        if (SelectedProfile is not { } profile)
            return;

        Error = null;
        Notice = null;

        uint? cap = null;
        if (row.TakesFrameCap)
        {
            if (!uint.TryParse(row.FrameCap.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out var typed)
                || typed < 1 || typed > 1023)
            {
                Error = Strings.Get("nvidia.suggest.badcap");
                return;
            }

            // A cap at or over the refresh rate does not keep the frame rate inside the G-SYNC
            // range, which is the whole point of having one in this recipe.
            if (row.RefreshRate is { } hz && typed >= hz)
            {
                Error = Strings.Format("nvidia.suggest.capabove", typed, hz, hz - DriverSuggestion.CapMargin);
                return;
            }

            cap = typed;
        }

        // Only what is not already so. A value the profile already inherits needs no copy of its
        // own: writing one would turn a profile NVIDIA ships into one with changes, for nothing.
        var writes = row.Suggestion.Values
            .Select(v => (v.SettingId, Value: v.Value ?? cap!.Value))
            .Where(t => row.Resolved(t.SettingId) != t.Value)
            .ToList();

        if (writes.Count == 0)
        {
            Notice = Strings.Get("nvidia.already");
            return;
        }

        await ChangeAsync(
                async backend =>
                {
                    IReadOnlyList<ChangeResult> last = [];
                    foreach (var (id, value) in writes)
                    {
                        last = await backend.ApplyAsync(
                            DriverSettingTweak.IdFor(profile.Name, id),
                            Options((DriverSettingTweak.ValueOption, $"0x{value:X8}"))).ConfigureAwait(true);
                        if (last.FirstOrDefault() is { Outcome: Outcome.Failed or Outcome.RolledBack or Outcome.Skipped or Outcome.Unverified })
                            break;
                    }
                    return last;
                },
                Strings.Format("nvidia.suggest.applied", row.Title, profile.DisplayName),
                settingId: null)
            .ConfigureAwait(true);
    }

    private async Task UndoSuggestionAsync(DriverSuggestionRow row)
    {
        if (SelectedProfile is not { } profile)
            return;

        // Only the settings Nostos changed. One the person set themselves, before or since, is
        // theirs, and undoing a suggestion is not a reason to touch it.
        var ids = row.Suggestion.Values
            .Select(v => DriverSettingTweak.IdFor(profile.Name, v.SettingId))
            .Where(_changed.Contains)
            .ToList();

        if (ids.Count == 0)
        {
            Error = null;
            Notice = Strings.Get("nvidia.suggest.nothingtoundo");
            return;
        }

        await ChangeAsync(
                async backend =>
                {
                    IReadOnlyList<ChangeResult> last = [];
                    foreach (var id in ids)
                    {
                        last = await backend.RevertAsync(id).ConfigureAwait(true);
                        if (last.FirstOrDefault() is { Outcome: Outcome.Failed or Outcome.Skipped })
                            break;
                    }
                    return last;
                },
                Strings.Format("nvidia.suggest.undone", row.Title),
                settingId: null)
            .ConfigureAwait(true);
    }

    // ------------------------------------------------------------------ state

    /// <summary>
    /// Bound to the tab's IsSelected. Opening the tab the first time is what starts the read.
    /// </summary>
    public bool IsActive
    {
        get;
        set
        {
            if (SetField(ref field, value) && value && !_loaded)
                _ = LoadAsync(force: false);
        }
    }

    public bool IsLoading
    {
        get;
        private set => SetField(ref field, value);
    }

    public bool IsBusy
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseCommands();
        }
    }

    /// <summary>Why the driver cannot be read here, already worded for the reader. Null when it can.</summary>
    public string? UnavailableText
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(IsUnavailable));
                Raise(nameof(IsAvailable));
            }
        }
    }

    public bool IsUnavailable => UnavailableText is not null;

    /// <summary>
    /// Asks only whether there is an NVIDIA driver to talk to, without reading any profile, so
    /// the window can leave the page out on a PC that has none.
    /// </summary>
    public async Task ProbeAsync()
    {
        if (_loaded)
            return;
        try
        {
            if (await Task.Run(() => _source.Unavailable).ConfigureAwait(true) is { } reason)
                UnavailableText = Strings.Format("nvidia.unavailable", reason);
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException or InvalidOperationException)
        {
            UnavailableText = Strings.Format("nvidia.unavailable", e.Message);
        }
    }

    public bool IsAvailable => _loaded && UnavailableText is null;

    /// <summary>A refused or failed change, shown as a banner above the lists.</summary>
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

    /// <summary>What the last change did, in one line.</summary>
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

    public string ProfileCountText => Strings.Format("nvidia.count", _allProfiles.Count);

    /// <summary>The name of the profile Global Settings edits, which "differs from global" compares with.</summary>
    public string GlobalProfileName
        => _allProfiles.FirstOrDefault(p => p.IsGlobal)?.Name ?? DriverProfiles.BaseProfileName;

    // --------------------------------------------------------------- profiles

    public string ProfileFilter
    {
        get;
        set
        {
            if (SetField(ref field, value ?? ""))
                FilterProfiles();
        }
    } = "";

    /// <summary>
    /// Every profile the driver has, rather than the ones that matter on this PC: the global
    /// one, the installed games', and any created or changed. A search always looks at all.
    /// </summary>
    public bool ShowAllProfiles
    {
        get;
        set
        {
            if (SetField(ref field, value))
                FilterProfiles();
        }
    }

    public string ShowAllProfilesText => Strings.Format("nvidia.showall", _allProfiles.Count);

    /// <summary>Whether a profile belongs in the short list: see <see cref="ShowAllProfiles"/>.</summary>
    public bool IsRelevant(DriverProfileRow profile)
        => profile.IsGlobal || profile.IsBase || profile.HasChanges || !profile.IsPredefined
           || _gameNames.Contains(Simplify(profile.Name))
           || profile.Applications.Any(app => _gameExes.Contains(Path.GetFileName(app)));

    /// <summary>"Counter-Strike 2" and "counter strike 2" are the same game.</summary>
    private static string Simplify(string name)
        => string.Concat(name.Where(char.IsLetterOrDigit)).ToLowerInvariant();

    /// <summary>
    /// The profiles matching the filter. Replaced as a whole list rather than edited in place:
    /// eight thousand removes and adds per keystroke is what makes a search box feel broken.
    /// </summary>
    public IReadOnlyList<DriverProfileRow> Profiles
    {
        get;
        private set => SetField(ref field, value);
    } = [];

    public DriverProfileRow? SelectedProfile
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            Raise(nameof(HasProfile));
            Raise(nameof(SelectedProfileIsGlobal));
            Raise(nameof(CanAttachPrograms));
            AddAppName = "";
            RefreshAppChips();
            SelectedSetting = null;
            AddAppCommand.RaiseCanExecuteChanged();
            SettingsLoaded = LoadSettingsAsync();
            if (ShowSuggestions)
                SuggestionsLoaded = LoadSuggestionsAsync();
        }
    }

    public bool HasProfile => SelectedProfile is not null;

    public bool SelectedProfileIsGlobal => SelectedProfile?.IsGlobal ?? false;

    /// <summary>
    /// Whether programs can be attached to the open profile. Not to the global or base profile:
    /// every game already inherits from those.
    /// </summary>
    public bool CanAttachPrograms => SelectedProfile is { IsGlobal: false, IsBase: false };

    // --------------------------------------------------------------- programs

    /// <summary>Programs on the selected profile that Nostos attached, each with an undo.</summary>
    public IReadOnlyList<string> NostosApps
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasNostosApps));
        }
    } = [];

    public bool HasNostosApps => NostosApps.Count > 0;

    /// <summary>A program to attach to the selected profile.</summary>
    public string AddAppName
    {
        get;
        set => SetField(ref field, value ?? "");
    } = "";

    public bool IsCreatingProfile
    {
        get;
        private set => SetField(ref field, value);
    }

    public string NewProfileName
    {
        get;
        set => SetField(ref field, value ?? "");
    } = "";

    public string NewProfileApp
    {
        get;
        set => SetField(ref field, value ?? "");
    } = "";

    // --------------------------------------------------------------- settings

    public IReadOnlyList<DriverSettingsViewOption> SettingsViews
    {
        get;
        private set => SetField(ref field, value);
    }

    public DriverSettingsViewOption SelectedSettingsView
    {
        get;
        set
        {
            if (value is null || !SetField(ref field, value))
                return;
            Raise(nameof(SettingsView));
            if (_loaded)
                SettingsLoaded = LoadSettingsAsync();
        }
    } = null!;

    public DriverSettingsView SettingsView => SelectedSettingsView.View;

    /// <summary>
    /// The settings read the last selection started. Selecting a profile cannot wait for its
    /// settings -- a setter cannot be awaited -- so this is what a test, or anything else that
    /// needs the list, waits on.
    /// </summary>
    public Task SettingsLoaded { get; private set; } = Task.CompletedTask;

    public string SettingFilter
    {
        get;
        set
        {
            if (SetField(ref field, value ?? ""))
                FilterSettings();
        }
    } = "";

    public IReadOnlyList<DriverSettingRow> Settings
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(HasNoSettings));
                Raise(nameof(EmptyText));
            }
        }
    } = [];

    /// <summary>True when a profile is open and the list in front of the reader is empty.</summary>
    public bool HasNoSettings => SelectedProfile is not null && !IsLoadingSettings && Settings.Count == 0;

    /// <summary>Why the list is empty, which depends on what it was asked to show.</summary>
    public string EmptyText => SettingFilter.Trim().Length > 0
        ? Strings.Get("nvidia.empty.filter")
        : SettingsView switch
        {
            DriverSettingsView.Changed => Strings.Get("nvidia.empty.changed"),
            DriverSettingsView.DiffersFromGlobal when SelectedProfileIsGlobal => Strings.Get("nvidia.empty.isglobal"),
            DriverSettingsView.DiffersFromGlobal => Strings.Get("nvidia.empty.differs"),
            _ => Strings.Get("nvidia.nosettings"),
        };

    public bool IsLoadingSettings
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasNoSettings));
        }
    }

    // ----------------------------------------------------------------- editor

    public DriverSettingRow? SelectedSetting
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            ValueOptions = value is null ? [] : BuildOptions(value);
            SelectedOption = ValueOptions.FirstOrDefault(o => value?.Dword == o.Value);
            CustomValue = "";
            Raise(nameof(HasSetting));
            Raise(nameof(HasNoSetting));
            Raise(nameof(PredefinedText));
            Raise(nameof(DefaultText));
            Raise(nameof(ReadOnlyText));
            Raise(nameof(RangeText));
            Raise(nameof(ResetText));
            Raise(nameof(UndocumentedText));
            RaiseCommands();
        }
    }

    /// <summary>Said in the editor for a setting nobody names, so an unexplained id is not mistaken for an oversight.</summary>
    public string? UndocumentedText => SelectedSetting is { IsUndocumented: true }
        ? Strings.Get("nvidia.editor.undocumented")
        : null;

    public bool HasSetting => SelectedSetting is not null;

    public bool HasNoSetting => SelectedSetting is null;

    public IReadOnlyList<DriverValueOption> ValueOptions
    {
        get;
        private set => SetField(ref field, value);
    } = [];

    public DriverValueOption? SelectedOption
    {
        get;
        set
        {
            if (SetField(ref field, value))
                RaiseCommands();
        }
    }

    /// <summary>A value typed by hand, for the many settings whose values nobody has named.</summary>
    public string CustomValue
    {
        get;
        set
        {
            if (SetField(ref field, value ?? ""))
                RaiseCommands();
        }
    } = "";

    public string? PredefinedText => SelectedSetting?.PredefinedDword is { } predefined
        ? Strings.Format("nvidia.editor.predefined", DriverSettingLabels.Describe(SelectedSetting.Id, predefined))
        : null;

    public string? DefaultText => SelectedSetting is { } row && DefaultFor(row.Id) is { } d
        ? Strings.Format("nvidia.editor.default", DriverSettingLabels.Describe(row.Id, d))
        : null;

    /// <summary>Set for string and binary settings, which are shown but cannot be changed here.</summary>
    public string? ReadOnlyText => SelectedSetting is { IsEditable: false } row
        ? Strings.Format("nvidia.editor.readonly", row.TypeText)
        : null;

    /// <summary>"Takes a number from 0 to 1023", for a setting whose SDK entry declares a range.</summary>
    public string? RangeText => SelectedSetting is { IsEditable: true } row
                                && DriverSettingLabels.RangeOf(row.Id) is { } range
        ? Strings.Format("nvidia.editor.range", range.Min, range.Max)
        : null;

    /// <summary>
    /// What resetting the selected setting would do, which is one of three different things:
    /// NVIDIA's value for this profile back, the driver default on the base profile, or the
    /// value removed so the game inherits again. Null when there is nothing to reset.
    ///
    /// Offered only for a value the tab calls changed. On the base profile the driver reports
    /// every value as user-set, NVIDIA's own included, so "stored and not predefined" would have
    /// offered to delete values NVIDIA put there -- including undocumented ones, whose default
    /// nobody knows. There, changed means it differs from a default the driver documents.
    /// </summary>
    public string? ResetText => SelectedSetting is { IsEditable: true, IsStored: true, IsPredefined: false, IsChanged: true } row
        ? row.PredefinedDword is not null
            ? Strings.Get("nvidia.editor.reset.predefined")
            : SelectedProfile?.IsBase == true
                ? Strings.Get("nvidia.editor.reset.default")
                : Strings.Get("nvidia.editor.reset.inherit")
        : null;

    public bool CanApply => !IsBusy && SelectedSetting is { IsEditable: true }
                            && (CustomValue.Trim().Length > 0 || SelectedOption is not null);

    public bool CanUndo => !IsBusy && SelectedSetting is { IsChangedByNostos: true };

    public bool CanReset => !IsBusy && ResetText is not null;

    // ------------------------------------------------------------------ loading

    /// <summary>
    /// Opens one profile by name, loading the tab first if it has not been. What a game's
    /// "Open in the NVIDIA tab" does. The filter is set to the name so the row is in view.
    /// </summary>
    public async Task ShowProfileAsync(string name)
    {
        await LoadAsync(force: false).ConfigureAwait(true);
        ProfileFilter = name;
        SelectedProfile = _allProfiles.FirstOrDefault(p => string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase))
                          ?? SelectedProfile;
    }

    /// <summary>The window's activity panel, where what this page is doing shows from anywhere.</summary>
    public ActivityTracker Activity { get; set; } = new();

    public async Task LoadAsync(bool force)
    {
        if (_loaded && !force)
            return;

        IsLoading = true;
        Error = null;
        await using var activity = Activity.Begin(Strings.Get("nvidia.activity"), page: MainWindowViewModel.NvidiaTab, holdsRefresh: false);
        try
        {
            var unavailable = await Task.Run(() => _source.Unavailable).ConfigureAwait(true);
            _lastUnavailable = unavailable;
            if (unavailable is not null)
            {
                _loaded = true;
                UnavailableText = Strings.Format("nvidia.unavailable", unavailable);
                Raise(nameof(IsAvailable));
                return;
            }

            var (profiles, known, games) = await Task.Run(() => (_source.ListProfiles(), _source.ListKnownSettings(), ReadGames()))
                .ConfigureAwait(true);
            _gameNames = games.Select(g => Simplify(g.Name)).ToHashSet(StringComparer.OrdinalIgnoreCase);
            _gameExes = games.SelectMany(g => g.Exes).Select(Path.GetFileName).OfType<string>()
                .ToHashSet(StringComparer.OrdinalIgnoreCase);
            _changed = await ReadChangedAsync().ConfigureAwait(true);

            _known = known.GroupBy(k => k.Id).ToDictionary(g => g.Key, g => g.First());
            _allProfiles = [.. profiles.Select(p => new DriverProfileRow(p))];
            _loaded = true;
            UnavailableText = null;
            Raise(nameof(IsAvailable));
            Raise(nameof(ProfileCountText));
            Raise(nameof(ShowAllProfilesText));

            var keep = SelectedProfile?.Name;
            FilterProfiles();
            var reselect = _allProfiles.FirstOrDefault(p => string.Equals(p.Name, keep, StringComparison.OrdinalIgnoreCase))
                           ?? Profiles.FirstOrDefault(p => p.IsGlobal)
                           ?? Profiles.FirstOrDefault();

            // A refresh lands on the same profile, which the setter would treat as no change;
            // its settings still have to be read again.
            if (ReferenceEquals(reselect, SelectedProfile) || reselect is null)
            {
                SettingsLoaded = LoadSettingsAsync();
                if (ShowSuggestions)
                    SuggestionsLoaded = LoadSuggestionsAsync();
            }
            else
                SelectedProfile = reselect;
            await SettingsLoaded.ConfigureAwait(true);
        }
        catch (Exception e)
        {
            Error = e.Message;
        }
        finally
        {
            IsLoading = false;
        }
    }

    private IReadOnlyList<(string Name, IReadOnlyList<string> Exes)> ReadGames()
    {
        try
        {
            return Games();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            return [];
        }
    }

    private async Task LoadSettingsAsync()
    {
        var profile = SelectedProfile;
        var version = ++_settingsVersion;
        if (profile is null)
        {
            _allSettings = [];
            Settings = [];
            return;
        }

        IsLoadingSettings = true;
        try
        {
            var view = SettingsView;
            var known = _known;
            var changed = _changed;
            var global = GlobalProfileName;
            var rows = await Task.Run(() => ReadRows(profile, view, known, changed, global)).ConfigureAwait(true);

            // A slower read for a profile somebody has already clicked away from must not
            // overwrite the list for the one they are looking at now.
            if (version != _settingsVersion)
                return;

            _allSettings = rows;
            FilterSettings();
        }
        catch (Exception e)
        {
            if (version == _settingsVersion)
                Error = e.Message;
        }
        finally
        {
            if (version == _settingsVersion)
                IsLoadingSettings = false;
        }
    }

    private List<DriverSettingRow> ReadRows(
        DriverProfileRow profile,
        DriverSettingsView view,
        IReadOnlyDictionary<uint, DriverSettingInfo> known,
        HashSet<string> changed,
        string globalProfile)
    {
        var name = profile.Name;
        bool Changed(uint id) => changed.Contains(DriverSettingTweak.IdFor(name, id));

        var stored = _source.ReadProfileSettings(name);
        var rows = stored.Select(s => new DriverSettingRow(name, profile.IsBase, s, Changed(s.Id))).ToList();
        var have = rows.Select(r => r.Id).ToHashSet();

        // The common settings are always resolved, so the section at the top is never missing a
        // row just because this profile inherits that value. Every known setting only when asked.
        var wanted = view == DriverSettingsView.All
            ? CommonSettings.Concat(known.Keys)
            : CommonSettings;
        var missing = wanted.Where(have.Add).ToList();
        if (missing.Count > 0)
        {
            foreach (var (id, setting) in _source.ReadSettings(name, missing))
            {
                rows.Add(setting is null
                    ? DriverSettingRow.Unset(name, profile.IsBase, id, NameFor(id, known), DefaultFor(id, known), Changed(id))
                    : new DriverSettingRow(name, profile.IsBase, setting, Changed(id)));
            }
        }

        if (view == DriverSettingsView.DiffersFromGlobal && !profile.IsGlobal)
        {
            var mine = rows.Where(r => r.IsStored).ToList();
            var theirs = _source.ReadSettings(globalProfile, mine.Select(r => r.Id));
            foreach (var row in mine)
            {
                // Global storing nothing means the driver default is what global gives.
                theirs.TryGetValue(row.Id, out var g);
                row.DiffersFromGlobal = g is null
                    ? !(row.Type == DriverSettingType.Dword && row.Dword is { } v && DefaultFor(row.Id, known) == v)
                    : !row.SameValueAs(g);
            }
        }

        IEnumerable<DriverSettingRow> shown = view switch
        {
            DriverSettingsView.Stored => rows.Where(r => r.IsStored || r.IsCommon),
            DriverSettingsView.Changed => rows.Where(r => r.IsChanged),
            DriverSettingsView.DiffersFromGlobal => rows.Where(r => r.DiffersFromGlobal),
            _ => rows,
        };

        // Common first, then everything NVIDIA names, then what nobody names. An id among the
        // names read as though it were a setting called "0x207514C5".
        return [.. shown
            .OrderBy(r => r.IsCommon ? r.CommonOrder : int.MaxValue)
            .ThenBy(r => r.IsUndocumented)
            .ThenBy(r => r.Name, StringComparer.OrdinalIgnoreCase)
            .ThenBy(r => r.Id)];
    }

    private void FilterProfiles()
    {
        var filter = ProfileFilter.Trim();
        Profiles = filter.Length > 0 ? [.. _allProfiles.Where(p => p.Matches(filter))]
            : ShowAllProfiles ? _allProfiles
            : [.. _allProfiles.Where(IsRelevant)];
    }

    private void FilterSettings()
    {
        var filter = SettingFilter.Trim();
        var keep = SelectedSetting?.Id;
        Settings = filter.Length == 0
            ? _allSettings
            : [.. _allSettings.Where(s => s.Matches(filter))];
        Raise(nameof(EmptyText));

        SelectedSetting = keep is { } id ? Settings.FirstOrDefault(s => s.Id == id) : null;
    }

    private void RefreshAppChips()
    {
        if (SelectedProfile is not { } profile)
        {
            NostosApps = [];
            return;
        }

        NostosApps = [.. profile.Applications.Where(app =>
            _changed.Contains(DriverAppTweak.IdFor(profile.Name, app)))];
    }

    // ------------------------------------------------------------------ changes

    private async Task ApplyAsync()
    {
        if (SelectedSetting is not { IsEditable: true } row || SelectedProfile is not { } profile)
            return;

        uint value;
        if (CustomValue.Trim().Length > 0)
        {
            if (DriverSettingTweak.ParseValue(CustomValue) is not { } typed)
            {
                Error = Strings.Format("nvidia.editor.badvalue", CustomValue.Trim());
                return;
            }
            value = typed;
        }
        else if (SelectedOption is { } option)
        {
            value = option.Value;
        }
        else
        {
            Error = Strings.Get("nvidia.editor.nochoice");
            return;
        }

        // Refused here as well as in the tweak, so the reason is in the reader's language.
        if (!DriverSettingLabels.IsKnownValue(row.Id, value) && DriverSettingLabels.RangeOf(row.Id) is { } range)
        {
            Error = Strings.Format("nvidia.editor.outofrange", value, range.Min, range.Max);
            return;
        }

        await ChangeAsync(
                backend => backend.ApplyAsync(
                    DriverSettingTweak.IdFor(profile.Name, row.Id),
                    Options((DriverSettingTweak.ValueOption, $"0x{value:X8}"))),
                Strings.Format("nvidia.applied", row.Name, DriverSettingLabels.Describe(row.Id, value)),
                row.Id)
            .ConfigureAwait(true);
    }

    private Task ResetAsync()
        => SelectedSetting is { } row && SelectedProfile is { } profile && CanReset
            ? ChangeAsync(
                backend => backend.ApplyAsync(
                    DriverSettingTweak.IdFor(profile.Name, row.Id),
                    Options((DriverSettingTweak.ValueOption, DriverSettingTweak.ResetValue))),
                Strings.Format("nvidia.reset.done", row.Name),
                row.Id)
            : Task.CompletedTask;

    private Task UndoAsync()
        => SelectedSetting is { } row && SelectedProfile is { } profile
            ? ChangeAsync(
                backend => backend.RevertAsync(DriverSettingTweak.IdFor(profile.Name, row.Id)),
                Strings.Format("nvidia.undone", row.Name),
                row.Id)
            : Task.CompletedTask;

    private async Task CreateProfileAsync()
    {
        var name = NewProfileName.Trim();
        var app = NewProfileApp.Trim();
        Error = null;
        Notice = null;

        if (DriverAppTweak.CheckProfile(name) is { } badName)
        {
            Error = Describe(badName, name);
            return;
        }

        if (DriverAppTweak.CheckApplication(app) is { } badApp)
        {
            Error = Describe(badApp, app);
            return;
        }

        if (_allProfiles.FirstOrDefault(p => string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase)) is { } clash)
        {
            Error = Strings.Format("nvidia.create.exists", clash.Name);
            return;
        }

        if (OwnerOf(app) is { } owner)
        {
            Error = Strings.Format("nvidia.app.taken", app, owner.DisplayName);
            return;
        }

        var created = await ChangeAsync(
                backend => backend.ApplyAsync(
                    DriverAppTweak.IdFor(name, app), Options((DriverAppTweak.CreateOption, "true"))),
                Strings.Format("nvidia.create.done", name, app),
                settingId: null,
                reloadProfiles: true)
            .ConfigureAwait(true);

        if (!created)
            return;

        IsCreatingProfile = false;
        NewProfileName = "";
        NewProfileApp = "";
        ProfileFilter = "";
        SelectedProfile = _allProfiles.FirstOrDefault(p => string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase))
                          ?? SelectedProfile;
        await SettingsLoaded.ConfigureAwait(true);
    }

    private async Task AddAppAsync()
    {
        if (SelectedProfile is not { } profile || !CanAttachPrograms)
            return;

        var app = AddAppName.Trim();
        Error = null;
        Notice = null;
        if (DriverAppTweak.CheckApplication(app) is { } problem)
        {
            Error = Describe(problem, app);
            return;
        }

        // Said here, in the reader's language, from the list already on screen. The tweak checks
        // again against the live database, which is the check that counts.
        if (OwnerOf(app) is { } owner)
        {
            if (ReferenceEquals(owner, profile))
                Notice = Strings.Get("nvidia.already");
            else
                Error = Strings.Format("nvidia.app.taken", app, owner.DisplayName);
            return;
        }

        if (await ChangeAsync(
                backend => backend.ApplyAsync(DriverAppTweak.IdFor(profile.Name, app), Options()),
                Strings.Format("nvidia.app.added", app, profile.DisplayName),
                settingId: null)
            .ConfigureAwait(true))
        {
            AddAppName = "";
        }
    }

    private async Task RemoveAppAsync(string app)
    {
        if (SelectedProfile is not { } profile)
            return;

        var id = DriverAppTweak.IdFor(profile.Name, app);

        // Undoing the program whose attaching created the profile is what removes the profile,
        // and only once nothing is left on it. Any other program Nostos put on the same profile
        // is undone first, so that order holds here the way it holds for "revert everything",
        // which goes newest first. Programs somebody else attached keep the profile alive, and
        // are not touched.
        var order = new List<string>();
        if (_createdProfiles.Contains(id))
        {
            order.AddRange(NostosApps
                .Where(other => !string.Equals(other, app, StringComparison.OrdinalIgnoreCase))
                .Select(other => DriverAppTweak.IdFor(profile.Name, other)));
        }
        order.Add(id);

        await ChangeAsync(
                async backend =>
                {
                    IReadOnlyList<ChangeResult> last = [];
                    foreach (var next in order)
                    {
                        last = await backend.RevertAsync(next).ConfigureAwait(true);
                        if (last.FirstOrDefault() is { Outcome: Outcome.Failed or Outcome.Skipped })
                            break;
                    }
                    return last;
                },
                order.Count > 1
                    ? Strings.Format("nvidia.app.removedall", app, profile.DisplayName)
                    : Strings.Format("nvidia.app.removed", app, profile.DisplayName),
                settingId: null,
                reloadProfiles: true)
            .ConfigureAwait(true);
    }

    /// <returns>True when the change went through.</returns>
    private async Task<bool> ChangeAsync(
        Func<IOptimizerBackend, Task<IReadOnlyList<ChangeResult>>> change,
        string success,
        uint? settingId,
        bool reloadProfiles = false)
    {
        Error = null;
        Notice = null;
        if (_backend() is not { } backend)
        {
            Error = Strings.Get("nvidia.error.nobackend");
            return false;
        }

        IsBusy = true;
        var succeeded = false;
        try
        {
            var results = await change(backend).ConfigureAwait(true);
            await NotifyChangesMadeAsync().ConfigureAwait(true);
            var result = results.FirstOrDefault();
            switch (result?.Outcome)
            {
                case null:
                    Error = Strings.Get("nvidia.error.nothing");
                    break;
                case Outcome.Failed or Outcome.RolledBack or Outcome.Skipped or Outcome.Unverified:
                    Error = result.Message;
                    break;
                case Outcome.AlreadyApplied:
                    Notice = Strings.Get("nvidia.already");
                    succeeded = true;
                    break;
                case Outcome.NothingToRevert:
                    Notice = Strings.Get("nvidia.nothingtoundo");
                    break;
                default:
                    Notice = success;
                    succeeded = true;
                    break;
            }

            _changed = await ReadChangedAsync().ConfigureAwait(true);

            if (reloadProfiles)
            {
                // A profile may have appeared or gone; only a fresh list knows.
                var errorBefore = Error;
                var noticeBefore = Notice;
                await LoadAsync(force: true).ConfigureAwait(true);
                Error ??= errorBefore;
                Notice ??= noticeBefore;
            }
            else
            {
                await RefreshSelectedProfileAsync().ConfigureAwait(true);
                await (SettingsLoaded = LoadSettingsAsync()).ConfigureAwait(true);
                if (settingId is { } id)
                    SelectedSetting = Settings.FirstOrDefault(s => s.Id == id);
            }

            if (ShowSuggestions)
                await (SuggestionsLoaded = LoadSuggestionsAsync()).ConfigureAwait(true);

            RefreshAppChips();
        }
        catch (Exception e)
        {
            Error = e.Message;
            succeeded = false;
        }
        finally
        {
            IsBusy = false;
        }

        return succeeded;
    }

    private async Task NotifyChangesMadeAsync()
    {
        if (ChangesMade is not { } handler)
            return;

        try
        {
            await handler().ConfigureAwait(true);
        }
        catch
        {
            // The window's bookkeeping failing must not turn a change that went through into an
            // error on this tab. The window shows its own problems.
        }
    }

    /// <summary>
    /// Re-reads the open profile's row: its programs and how many of its values are changed.
    /// The rest of the list cannot have been touched by a change to this one profile.
    /// </summary>
    private async Task RefreshSelectedProfileAsync()
    {
        if (SelectedProfile is not { } row)
            return;

        var fresh = await Task.Run(() => _source.ReadProfile(row.Name)).ConfigureAwait(true);
        if (fresh is not null)
            row.Update(fresh);
        Raise(nameof(ShowAllProfilesText));
    }

    // ------------------------------------------------------------------ helpers

    /// <summary>
    /// Re-words everything on the tab after a language switch. Called by the window, which owns
    /// the subscription, like every other page's RefreshText. Nothing is read from the driver
    /// that the cache does not already hold.
    /// </summary>
    public void RefreshText()
    {
        var view = SettingsView;
        SettingsViews = BuildViews();

        // A new option with the same view and a new label: the picker shows the new words, and
        // the setter reloads the settings rows, whose words are plain properties.
        SelectedSettingsView = SettingsViews.First(v => v.View == view);

        foreach (var profile in _allProfiles)
            profile.RefreshText();

        if (_suggestions is not null)
        {
            foreach (var suggestion in _suggestions)
                suggestion.RefreshText();
            if (ShowSuggestions)
                SuggestionsLoaded = LoadSuggestionsAsync();
        }

        if (_lastUnavailable is { } reason)
            UnavailableText = Strings.Format("nvidia.unavailable", reason);

        Raise(nameof(ProfileCountText));
        Raise(nameof(ShowAllProfilesText));
        Raise(nameof(EmptyText));
        Raise(nameof(PredefinedText));
        Raise(nameof(DefaultText));
        Raise(nameof(ReadOnlyText));
        Raise(nameof(RangeText));
        Raise(nameof(ResetText));
    }

    /// <summary>The profile a program is attached to, from the list in memory. Null when none.</summary>
    private DriverProfileRow? OwnerOf(string app)
        => _allProfiles.FirstOrDefault(p => p.Applications.Contains(app, StringComparer.OrdinalIgnoreCase));

    /// <summary>A refused name, in the reader's language when there is a translation for the reason.</summary>
    private static string Describe(NameProblem problem, string value)
    {
        var key = $"nvidia.name.{problem.Key}";
        var text = Strings.GetOr(key, problem.Message);
        return text.Contains("{0}", StringComparison.Ordinal) ? Strings.Format(key, value) : text;
    }

    private static Dictionary<string, string> Options(params (string Key, string Value)[] pairs)
    {
        var options = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var (key, value) in pairs)
            options[key] = value;
        return options;
    }

    /// <summary>
    /// The NVIDIA changes the journal has not seen undone, as a set of ids. Also refreshes which
    /// program changes created their profile, which only program removal needs.
    /// </summary>
    private async Task<HashSet<string>> ReadChangedAsync()
    {
        try
        {
            var changes = (await _outstanding(CancellationToken.None).ConfigureAwait(true))
                .Where(c => NvidiaChanges.Owns(c.Id))
                .ToList();
            _createdProfiles = new HashSet<string>(
                changes.Where(c => c.CreatedProfile).Select(c => c.Id), StringComparer.OrdinalIgnoreCase);
            return new HashSet<string>(changes.Select(c => c.Id), StringComparer.OrdinalIgnoreCase);
        }
        catch
        {
            // The marks are a convenience. A journal that cannot be read right now must not
            // stop somebody looking at their driver settings.
            _createdProfiles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            return new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        }
    }

    private static async Task<IReadOnlyCollection<OutstandingChange>> ReadOutstandingAsync(CancellationToken ct)
    {
        if (!File.Exists(AppPaths.JournalPath))
            return [];

        var outstanding = await new JsonlJournal(AppPaths.JournalPath).GetOutstandingAsync(ct).ConfigureAwait(false);

        // The snapshot kept is the oldest one, which is the one that knows whether the profile
        // existed before Nostos first attached this program to it.
        return [.. outstanding.Select(pair => new OutstandingChange(
            pair.Key,
            DriverAppTweak.Owns(pair.Key)
            && pair.Value.Data["profileExisted"] is { } existed
            && existed.GetValue<bool>() == false))];
    }

    private uint? DefaultFor(uint id) => DefaultFor(id, _known);

    private static uint? DefaultFor(uint id, IReadOnlyDictionary<uint, DriverSettingInfo> known)
        => known.TryGetValue(id, out var info) && info.DefaultDword is { } d ? d : DriverSettingLabels.DefaultOf(id);

    private static string NameFor(uint id, IReadOnlyDictionary<uint, DriverSettingInfo> known)
        => known.TryGetValue(id, out var info) ? info.Name : DriverSettingLabels.NameOf(id) ?? $"0x{id:X8}";

    private IReadOnlyList<DriverValueOption> BuildOptions(DriverSettingRow row)
    {
        if (!row.IsEditable)
            return [];

        // Every value anybody can vouch for: the ones the driver lists, the ones NVIDIA's SDK
        // names, and whatever is in force now -- which is often none of those, and has to be
        // in the list or selecting the row would appear to change it.
        var values = new SortedSet<uint>();
        if (_known.TryGetValue(row.Id, out var info))
            values.UnionWith(info.Values);
        values.UnionWith(DriverSettingLabels.ValuesOf(row.Id).Keys);
        if (row.Dword is { } current)
            values.Add(current);
        if (DefaultFor(row.Id) is { } fallback)
            values.Add(fallback);

        var defaultValue = DefaultFor(row.Id);
        return [.. values.Select(v => new DriverValueOption(
            v,
            DriverSettingLabels.Describe(row.Id, v)
            + (v == defaultValue ? " · " + Strings.Get("nvidia.editor.isdefault") : "")))];
    }

    private void RaiseCommands()
    {
        Raise(nameof(CanApply));
        Raise(nameof(CanUndo));
        Raise(nameof(CanReset));
        ApplyCommand.RaiseCanExecuteChanged();
        UndoCommand.RaiseCanExecuteChanged();
        ResetCommand.RaiseCanExecuteChanged();
        CreateProfileCommand.RaiseCanExecuteChanged();
        AddAppCommand.RaiseCanExecuteChanged();
        RemoveAppCommand.RaiseCanExecuteChanged();
        ApplySuggestionCommand.RaiseCanExecuteChanged();
        UndoSuggestionCommand.RaiseCanExecuteChanged();
    }
}

/// <summary>One profile in the left-hand list.</summary>
public sealed class DriverProfileRow : ObservableObject
{
    private DriverProfile _profile;

    public DriverProfileRow(DriverProfile profile) => _profile = profile;

    public string Name => _profile.Name;

    public bool IsBase => _profile.IsBase;

    public bool IsGlobal => _profile.IsGlobal;

    public bool IsPredefined => _profile.IsPredefined;

    public IReadOnlyList<string> Applications => _profile.Applications;

    public int ChangedCount => _profile.ChangedCount;

    public bool HasChanges => _profile.ChangedCount > 0;

    /// <summary>"3 changed", for the chip on the row.</summary>
    public string ChangedText => Strings.Format("nvidia.profile.changed", _profile.ChangedCount);

    /// <summary>
    /// The global profile is what the Control Panel calls Global Settings, so it says so. It is
    /// normally the base profile; when it is not, the base profile keeps its own name.
    /// </summary>
    public string DisplayName => _profile switch
    {
        { IsGlobal: true, IsBase: true } => Strings.Get("nvidia.profile.global"),
        { IsGlobal: true } => Strings.Format("nvidia.profile.globalnamed", _profile.Name),
        _ => _profile.Name,
    };

    /// <summary>The executables under the name, because a profile is usually found by its .exe.</summary>
    public string AppsText => _profile.Applications.Count switch
    {
        0 when _profile.IsGlobal => Strings.Get("nvidia.profile.everything"),
        0 => Strings.Get("nvidia.profile.apps.none"),
        <= 2 => string.Join(", ", _profile.Applications),
        _ => Strings.Format("nvidia.profile.apps.more",
            string.Join(", ", _profile.Applications.Take(2)), _profile.Applications.Count - 2),
    };

    public string OriginText => Strings.Get(_profile.IsPredefined ? "nvidia.profile.predefined" : "nvidia.profile.user");

    public bool Matches(string filter)
        => Name.Contains(filter, StringComparison.OrdinalIgnoreCase)
           || DisplayName.Contains(filter, StringComparison.OrdinalIgnoreCase)
           || _profile.Applications.Any(a => a.Contains(filter, StringComparison.OrdinalIgnoreCase));

    public void RefreshText()
    {
        Raise(nameof(DisplayName));
        Raise(nameof(AppsText));
        Raise(nameof(OriginText));
        Raise(nameof(ChangedText));
    }

    /// <summary>Takes a re-read of the same profile, after a change to it.</summary>
    public void Update(DriverProfile fresh)
    {
        _profile = fresh;
        Raise(nameof(Applications));
        Raise(nameof(ChangedCount));
        Raise(nameof(HasChanges));
        Raise(nameof(ChangedText));
        Raise(nameof(AppsText));
    }
}

/// <summary>One setting in the middle list, as the selected profile resolves it.</summary>
public sealed class DriverSettingRow
{
    public DriverSettingRow(string profile, bool profileIsBase, DriverSetting setting, bool changedByNostos)
    {
        Profile = profile;
        ProfileIsBase = profileIsBase;
        Id = setting.Id;
        Name = setting.Name;
        Type = setting.Type;
        Source = setting.Source;
        IsPredefined = setting.IsPredefined;
        PredefinedDword = setting.PredefinedDword;
        Dword = setting.Dword;
        Text = setting.Text;
        IsChanged = setting.IsChanged;
        IsChangedByNostos = changedByNostos;
        ValueText = setting.Type == DriverSettingType.Dword && setting.Dword is { } dword
            ? DriverSettingLabels.Describe(setting.Id, dword)
            : setting.Text ?? "";
    }

    private DriverSettingRow(string profile, bool profileIsBase, uint id, string name, uint? defaultValue, bool changedByNostos)
    {
        Profile = profile;
        ProfileIsBase = profileIsBase;
        Id = id;
        Name = name;
        Type = DriverSettingType.Dword;
        Source = DriverSettingSource.Default;
        Dword = defaultValue;
        IsChangedByNostos = changedByNostos;
        ValueText = defaultValue is { } d ? DriverSettingLabels.Describe(id, d) : Strings.Get("nvidia.value.unset");
    }

    /// <summary>A setting nothing stores, so the driver's built-in default applies.</summary>
    public static DriverSettingRow Unset(
        string profile, bool profileIsBase, uint id, string name, uint? defaultValue, bool changedByNostos)
        => new(profile, profileIsBase, id, name, defaultValue, changedByNostos);

    public string Profile { get; }

    public bool ProfileIsBase { get; }

    public uint Id { get; }

    public string IdText => $"0x{Id:X8}";

    /// <summary>
    /// True for a setting neither the driver nor NVIDIA's SDK names: its name is only its id.
    /// Most of what NVIDIA predefines for a game is like that, and so is one setting on the
    /// base profile. Nobody has published what they do, which is worth saying in so many words.
    /// </summary>
    public bool IsUndocumented => string.Equals(Name, IdText, StringComparison.OrdinalIgnoreCase);

    /// <summary>The row's title: the setting's name, or "Undocumented setting" with the id underneath.</summary>
    public string DisplayName => IsUndocumented ? Strings.Get("nvidia.undocumented") : Name;

    /// <summary>The id line under the title. Always shown now that an unnamed setting no longer uses its id as its title.</summary>
    public bool ShowsId => !string.Equals(DisplayName, IdText, StringComparison.OrdinalIgnoreCase);

    public string Name { get; }

    public DriverSettingType Type { get; }

    public string TypeText => Type.ToString().ToUpperInvariant();

    public DriverSettingSource Source { get; }

    public bool IsPredefined { get; }

    public uint? PredefinedDword { get; }

    public uint? Dword { get; }

    public string? Text { get; }

    public string ValueText { get; }

    public bool IsChangedByNostos { get; }

    /// <summary>True when this profile holds a value NVIDIA did not put there. See <see cref="DriverSetting.IsChanged"/>.</summary>
    public bool IsChanged { get; }

    /// <summary>"Not NVIDIA's value", or on the base profile, "Not the driver default".</summary>
    public string ChangedText => Strings.Get(ProfileIsBase ? "nvidia.changed.base" : "nvidia.changed.other");

    /// <summary>Set by the "differs from global" view: this profile's value is not what global would give.</summary>
    public bool DiffersFromGlobal { get; set; }

    private static readonly Dictionary<uint, int> CommonIndex = DriverProfilesViewModel.CommonSettings
        .Select((id, index) => (id, index))
        .ToDictionary(p => p.id, p => p.index);

    /// <summary>Position in <see cref="DriverProfilesViewModel.CommonSettings"/>, or -1.</summary>
    public int CommonOrder => CommonIndex.TryGetValue(Id, out var index) ? index : -1;

    public bool IsCommon => CommonOrder >= 0;

    /// <summary>What a common setting does, in the reader's language. Null for the rest.</summary>
    public string? Note => IsCommon ? Strings.Get($"nvidia.common.{Id:X8}") : null;

    public bool IsEditable => Type == DriverSettingType.Dword;

    /// <summary>True when this profile itself stores the value, rather than inheriting it.</summary>
    public bool IsStored => Source == DriverSettingSource.Profile;

    /// <summary>Where the value comes from, which is what tells an override from an inheritance.</summary>
    public string SourceText => Source switch
    {
        DriverSettingSource.Profile when IsPredefined => Strings.Get("nvidia.source.predefined"),
        DriverSettingSource.Profile => Strings.Get("nvidia.source.profile"),
        DriverSettingSource.Global => Strings.Get("nvidia.source.global"),
        DriverSettingSource.Base => Strings.Get("nvidia.source.base"),
        _ => Strings.Get("nvidia.source.default"),
    };

    public double RowOpacity => IsStored ? 1.0 : 0.62;

    /// <summary>Whether another reading of the same setting holds the same value. Null means "not set".</summary>
    public bool SameValueAs(DriverSetting? other)
        => other is null
            ? false
            : Type == DriverSettingType.Dword ? other.Dword == Dword : string.Equals(other.Text, Text, StringComparison.Ordinal);

    public bool Matches(string filter)
        => Name.Contains(filter, StringComparison.OrdinalIgnoreCase)
           || DisplayName.Contains(filter, StringComparison.OrdinalIgnoreCase)
           || IdText.Contains(filter, StringComparison.OrdinalIgnoreCase)
           || ValueText.Contains(filter, StringComparison.OrdinalIgnoreCase);
}

/// <summary>One entry in the value picker.</summary>
public sealed record DriverValueOption(uint Value, string Label)
{
    public override string ToString() => Label;
}
