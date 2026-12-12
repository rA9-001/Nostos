using System.Globalization;
using Nostos.Core.Abstractions;
using Nostos.Core.Localization;
using Nostos.Win32.Nvidia;

namespace Nostos.App.ViewModels;

/// <summary>One driver setting a suggestion writes. A null value is the frame cap, which the person sets.</summary>
public sealed record SuggestedValue(uint SettingId, uint? Value);

/// <summary>
/// A change to NVIDIA driver settings that has evidence behind it, and the conditions it holds in.
///
/// Deliberately few. Most of what circulates as "best NVIDIA settings" changes nothing anybody
/// has measured, and a list that mixed those in with these would launder them. Each one here is
/// rated the way the catalog rates tweaks, says when it does nothing, and is made of settings
/// NVIDIA documents -- so the Control Panel's "Ultra" low latency mode, whose other half is
/// undocumented, is not here.
/// </summary>
/// <param name="Key">Names its text, under <c>nvidia.suggest.&lt;key&gt;</c>.</param>
/// <param name="GlobalWarning">Said when the open profile is the global one, for a suggestion that should not be global.</param>
public sealed record DriverSuggestion(
    string Key,
    Evidence Evidence,
    IReadOnlyList<SuggestedValue> Values,
    bool GlobalWarning = false)
{
    public const uint PreRenderedFrames = 0x007BA09E;
    public const uint VerticalSync = 0x00A879CF;
    public const uint VerticalSyncForceOn = 0x47814940;
    public const uint GsyncPerApplication = 0x10A879CF;
    public const uint GsyncAllow = 0x00000000;
    public const uint FrameRateLimiter = 0x10835002;
    public const uint PowerManagement = 0x1057EB71;
    public const uint PowerPreferMaximum = 0x00000001;

    /// <summary>Blur Busters' margin below the refresh rate, in frames per second.</summary>
    public const int CapMargin = 3;

    /// <summary>True for the suggestion that carries a frame cap the person chooses.</summary>
    public bool TakesFrameCap => Values.Any(v => v.Value is null);

    public static IReadOnlyList<DriverSuggestion> All { get; } =
    [
        // NVIDIA: "On" is a queue of one frame, the old Maximum pre-rendered frames = 1. Measured
        // by NVIDIA and by Blur Busters; overridden by Reflex in games that have it.
        new("lowlatency", Evidence.Measured, [new(PreRenderedFrames, 1)]),

        // Blur Busters, G-SYNC 101: G-SYNC on, V-Sync on in the driver, and a cap at least
        // 3 FPS below the refresh rate. The three are one recipe; any of them alone is not it.
        new("gsync", Evidence.Measured,
        [
            new(VerticalSync, VerticalSyncForceOn),
            new(GsyncPerApplication, GsyncAllow),
            new(FrameRateLimiter, null),
        ]),

        // No controlled frame-time study of this was found, so plausible rather than measured.
        new("power", Evidence.Plausible, [new(PowerManagement, PowerPreferMaximum)], GlobalWarning: true),
    ];
}

/// <summary>A suggestion as it stands on the open profile.</summary>
public sealed class DriverSuggestionRow : ObservableObject
{
    private IReadOnlyDictionary<uint, DriverSetting?> _current = new Dictionary<uint, DriverSetting?>();
    private IReadOnlyDictionary<uint, uint?> _defaults = new Dictionary<uint, uint?>();

    public DriverSuggestionRow(DriverSuggestion suggestion, int? refreshRate)
    {
        Suggestion = suggestion;
        RefreshRate = refreshRate;
        FrameCap = refreshRate is { } hz && hz > DriverSuggestion.CapMargin
            ? (hz - DriverSuggestion.CapMargin).ToString(CultureInfo.InvariantCulture)
            : "";
    }

    public DriverSuggestion Suggestion { get; }

    public int? RefreshRate { get; }

    public string Key => Suggestion.Key;

    public string Title => Strings.Get($"nvidia.suggest.{Key}.title");

    public string What => Strings.Get($"nvidia.suggest.{Key}.what");

    public string When => Strings.Get($"nvidia.suggest.{Key}.when");

    public string Cost => Strings.Get($"nvidia.suggest.{Key}.cost");

    public string SourceText => Strings.Format("nvidia.suggest.source", Strings.Get($"nvidia.suggest.{Key}.source"));

    public string EvidenceText => Strings.GetOr(
        $"evidence.{Suggestion.Evidence.ToString().ToLowerInvariant()}",
        Suggestion.Evidence.ToString().ToLowerInvariant());

    public string EvidenceBrushKey => Suggestion.Evidence == Evidence.Measured ? "EvidenceMeasured" : "EvidencePlausible";

    public bool TakesFrameCap => Suggestion.TakesFrameCap;

    /// <summary>The cap the G-SYNC recipe writes, as typed. Prefilled with the refresh rate less the margin.</summary>
    public string FrameCap
    {
        get;
        set => SetField(ref field, value ?? "");
    }

    public string FrameCapHint => RefreshRate is { } hz
        ? Strings.Format("nvidia.suggest.gsync.caphint", hz)
        : Strings.Get("nvidia.suggest.gsync.caphint.unknown");

    /// <summary>Said on the global profile, for a suggestion that belongs on a game's profile instead.</summary>
    public string? GlobalWarning
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasGlobalWarning));
        }
    }

    public bool HasGlobalWarning => GlobalWarning is not null;

    /// <summary>True when Nostos changed at least one of this suggestion's settings on this profile.</summary>
    public bool IsChangedByNostos
    {
        get;
        private set => SetField(ref field, value);
    }

    public SuggestionState State
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(StateText));
                Raise(nameof(IsInForce));
            }
        }
    }

    public bool IsInForce => State == SuggestionState.InForce;

    public string StateText => Strings.Get(State switch
    {
        SuggestionState.InForce => "nvidia.suggest.state.inforce",
        SuggestionState.Partly => "nvidia.suggest.state.partly",
        _ => "nvidia.suggest.state.off",
    });

    /// <summary>What each of its settings is now, on this profile, inheritance included.</summary>
    public string NowText
    {
        get;
        private set => SetField(ref field, value);
    } = "";

    /// <summary>The value a setting resolves to on this profile: stored, inherited, or the driver default.</summary>
    public uint? Resolved(uint settingId)
        => _current.TryGetValue(settingId, out var setting) && setting?.Dword is { } value
            ? value
            : _defaults.TryGetValue(settingId, out var fallback) ? fallback : null;

    /// <summary>Whether a value is already what the suggestion wants, the frame cap included.</summary>
    public bool Satisfied(SuggestedValue target)
    {
        var now = Resolved(target.SettingId);
        if (target.Value is { } wanted)
            return now == wanted;

        // The cap: any cap below the refresh rate keeps G-SYNC in range. Off (0) does not.
        return now is { } cap && cap > 0
               && (RefreshRate is not { } hz || cap < hz);
    }

    /// <summary>Takes a fresh read of the open profile and works out where this suggestion stands.</summary>
    public void Update(
        IReadOnlyDictionary<uint, DriverSetting?> current,
        IReadOnlyDictionary<uint, uint?> defaults,
        bool profileIsGlobal,
        bool changedByNostos)
    {
        _current = current;
        _defaults = defaults;

        var met = Suggestion.Values.Count(Satisfied);
        State = met == Suggestion.Values.Count
            ? SuggestionState.InForce
            : met == 0 ? SuggestionState.Off : SuggestionState.Partly;

        IsChangedByNostos = changedByNostos;
        GlobalWarning = Suggestion.GlobalWarning && profileIsGlobal
            ? Strings.Get($"nvidia.suggest.{Key}.global")
            : null;

        NowText = Strings.Format("nvidia.suggest.now", string.Join("; ", Suggestion.Values.Select(v =>
        {
            var name = DriverSettingLabels.NameOf(v.SettingId) ?? $"0x{v.SettingId:X8}";
            return Resolved(v.SettingId) is { } value
                ? $"{name} {DriverSettingLabels.Describe(v.SettingId, value)}"
                : $"{name} {Strings.Get("nvidia.value.unset")}";
        })));
    }

    public void RefreshText()
    {
        Raise(nameof(Title));
        Raise(nameof(What));
        Raise(nameof(When));
        Raise(nameof(Cost));
        Raise(nameof(SourceText));
        Raise(nameof(EvidenceText));
        Raise(nameof(FrameCapHint));
        Raise(nameof(StateText));
    }
}

public enum SuggestionState
{
    Off,
    Partly,
    InForce,
}
