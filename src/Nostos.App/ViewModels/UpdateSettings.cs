using System.Collections.ObjectModel;
using Nostos.App.Localization;
using Nostos.Core.Localization;

namespace Nostos.App.ViewModels;

/// <summary>How much somebody needs to know before switching one of these.</summary>
public enum UpdateSettingLevel
{
    /// <summary>Good for nearly every PC, with next to nothing given up. The same two the Basic profile turns on.</summary>
    Recommended,

    /// <summary>Worth it for somebody the thing bothers, and harmless otherwise.</summary>
    Optional,

    /// <summary>Can leave a PC without updates or drivers it needed, or does nothing on most PCs.</summary>
    Advanced,
}

/// <summary>
/// One switch on the Windows Update page: a tweak, said in plain words.
///
/// The tweak is the same object the Tweaks tab shows, so the two can never disagree about whether
/// it is on. Only the wording is this page's own. The catalog's is written for somebody comparing
/// mechanisms; here the reader wants to know what they get and what it costs.
/// </summary>
public sealed class UpdateSettingViewModel(TweakItemViewModel tweak) : ObservableObject
{
    private static readonly Dictionary<string, UpdateSettingLevel> Levels = new(StringComparer.OrdinalIgnoreCase)
    {
        ["update.no-auto-restart"] = UpdateSettingLevel.Recommended,
        ["update.delivery-optimization-off"] = UpdateSettingLevel.Recommended,
        ["update.delay-feature-updates"] = UpdateSettingLevel.Optional,
        ["update.active-hours"] = UpdateSettingLevel.Optional,
        ["update.store-auto-download-off"] = UpdateSettingLevel.Optional,
        ["update.no-restart-notifications"] = UpdateSettingLevel.Optional,
    };

    /// <summary>A tweak nobody has placed goes with the advanced ones, never among the recommended.</summary>
    public static UpdateSettingLevel LevelOf(string id) => Levels.GetValueOrDefault(id, UpdateSettingLevel.Advanced);

    public TweakItemViewModel Tweak { get; } = tweak;

    public string Title => Text("title", Tweak.Title);

    /// <summary>One sentence: what changes for the person at the PC.</summary>
    public string Benefit => Text("line", Tweak.Summary);

    /// <summary>What there is to know before switching it. Behind Details.</summary>
    public string Cost => Text("cost", "");

    public bool HasCost => Cost.Length > 0;

    /// <summary>What it is set to, for the ones that can be set to more than one thing.</summary>
    public string ChoiceText => string.Join(", ", Tweak.Choices.Select(c => c.Selected.Title));

    public bool HasChoices => Tweak.HasChoices;

    /// <summary>The ratings every tweak carries, as words on one line rather than as chips on every row.</summary>
    public string RatingText => Strings.Format("updates.rating", Tweak.Title, Tweak.RiskText, Tweak.EvidenceText);

    public bool IsOpen
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            Raise(nameof(ToggleLabel));

            // The choice can have been changed on the Tweaks tab since this was last looked at.
            Raise(nameof(ChoiceText));
        }
    }

    public string ToggleLabel => Strings.Get(IsOpen ? "check.less" : "check.more");

    public void RefreshText() => Raise(null);

    private string Text(string part, string otherwise) => Strings.GetOr($"updates.set.{Tweak.Id}.{part}", otherwise);
}

/// <summary>A heading on the page and the switches under it.</summary>
public sealed class UpdateSettingGroup(UpdateSettingLevel level) : ObservableObject
{
    private string Key => level.ToString().ToLowerInvariant();

    public UpdateSettingLevel Level => level;

    public ObservableCollection<UpdateSettingViewModel> Rows { get; } = [];

    public string Heading => Strings.Get($"updates.group.{Key}");

    public string Note => Strings.Get($"updates.group.{Key}.note");

    /// <summary>The advanced ones are folded away until asked for.</summary>
    public bool CanFold => level == UpdateSettingLevel.Advanced;

    public bool HasRows => Rows.Count > 0;

    public bool IsOpen
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(FoldLabel));
        }
    } = level != UpdateSettingLevel.Advanced;

    public string FoldLabel => IsOpen
        ? Strings.Get("updates.fold.hide")
        : Strings.Format("updates.fold.show", Rows.Count);

    /// <summary>Brought in line with the catalog, touching nothing when nothing has changed: this runs every few seconds.</summary>
    public void Sync(IEnumerable<TweakItemViewModel> tweaks)
    {
        var wanted = tweaks.Where(t => UpdateSettingViewModel.LevelOf(t.Id) == level).ToList();
        if (wanted.SequenceEqual(Rows.Select(r => r.Tweak)))
            return;

        Rows.Clear();
        foreach (var tweak in wanted)
            Rows.Add(new UpdateSettingViewModel(tweak));

        Raise(nameof(HasRows));
        Raise(nameof(FoldLabel));
    }

    public void RefreshText()
    {
        foreach (var row in Rows)
            row.RefreshText();

        Raise(null);
    }
}

/// <summary>The ready-made answers to "how should Windows Update behave".</summary>
public enum UpdateMode
{
    /// <summary>Nothing on this page is on.</summary>
    Default,

    /// <summary>Updates as usual, without the restarts and the uploading. Everything in it is rated Safe.</summary>
    Recommended,

    /// <summary>The monthly updates with the security fixes, and as little else as Windows allows.</summary>
    SecurityOnly,
}

/// <summary>
/// One of the cards at the top of the page: a whole set of switches as a single choice.
///
/// There is no card for turning updates off. There is none for security fixes alone either, in the
/// strict sense: Windows ships them in one monthly update with the ordinary fixes. The third card
/// keeps that update and holds back the rest.
/// </summary>
public sealed class UpdateModeViewModel(UpdateMode mode) : ObservableObject
{
    private string Key => $"updates.mode.{mode.ToString().ToLowerInvariant()}";

    public UpdateMode Mode => mode;

    public string Title => Strings.Get(Key);

    public string Line => Strings.Get($"{Key}.line");

    public IReadOnlyList<string> Points => [.. Enumerable.Range(1, 3).Select(i => Strings.Get($"{Key}.{i}"))];

    public bool IsSuggested => mode == UpdateMode.Recommended;

    /// <summary>True when this is how the PC is set up now.</summary>
    public bool IsCurrent
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(CanPick));
        }
    }

    public bool CanPick => IsAvailable && !IsCurrent;

    /// <summary>
    /// False where Windows ignores what the card is made of. The delays are Pro policies, and on
    /// Home this card would change drivers and little else while promising much more.
    /// </summary>
    public bool IsAvailable
    {
        get;
        set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(IsProMissing));
                Raise(nameof(CanPick));
            }
        }
    } = true;

    public bool IsProMissing => !IsAvailable;

    /// <summary>
    /// What each card turns on. Between them, also everything they have an opinion on: a switch in
    /// neither is somebody's own choice, and is left as it is except by going back to the default.
    /// </summary>
    private static readonly string[] Calm = ["update.no-auto-restart", "update.delivery-optimization-off"];

    private static readonly string[] HoldBack =
        ["update.delay-feature-updates", "update.delay-monthly-updates", "stability.driver-search-off"];

    /// <summary>Whether a switch is on in this mode, or null when the mode leaves it alone.</summary>
    public static bool? Wants(UpdateMode mode, string id)
    {
        if (mode == UpdateMode.Default)
            return false;

        if (Calm.Contains(id, StringComparer.OrdinalIgnoreCase))
            return true;

        return HoldBack.Contains(id, StringComparer.OrdinalIgnoreCase) ? mode == UpdateMode.SecurityOnly : null;
    }

    public static bool Matches(UpdateMode mode, IEnumerable<TweakItemViewModel> tweaks) => tweaks
        .Where(t => t.IsApplicable)
        .All(t => Wants(mode, t.Id) is not { } wanted || wanted == t.IsApplied);

    /// <summary>Brings the card in line with the machine. A card that cannot work is never the one in use.</summary>
    public void Update(IReadOnlyCollection<TweakItemViewModel> tweaks, bool anotherFits)
    {
        IsAvailable = mode != UpdateMode.SecurityOnly
                      || tweaks.All(t => t.Id != "update.delay-feature-updates" || t.IsApplicable);
        IsCurrent = !anotherFits && tweaks.Count > 0 && IsAvailable && Matches(mode, tweaks);
    }

    public void RefreshText() => Raise(null);
}
