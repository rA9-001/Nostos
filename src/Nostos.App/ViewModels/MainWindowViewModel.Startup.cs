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

/// <summary>What runs at sign-in: the Startup page.</summary>
public sealed partial class MainWindowViewModel
{
    // ------------------------------------------------------------------- startup

    /// <summary>
    /// Everything that runs when you sign in.
    ///
    /// Read in-process rather than over the pipe: it needs no privilege, so a round trip to be
    /// told what a plain registry read would have said is latency for nothing -- and it means
    /// the tab works before the service is installed. Only switching an entry goes through the
    /// backend, and only machine-wide ones actually leave this process.
    /// </summary>
    public ObservableCollection<StartupItemViewModel> StartupItems { get; } = [];

    /// <summary>
    /// Everything this program can do about Windows Update, on one page.
    ///
    /// Drawn from the "windows-update" tag rather than a category, because these tweaks are
    /// deliberately spread across three of them: stopping a driver swap is Crashes and Freezes,
    /// a restart toast is Interruptions, and a background download competing with the game for
    /// the link is Ping. A category is a claim about what a tweak does for the player, and
    /// "which part of Windows it writes to" is not one -- so the categories stay as they are
    /// and this tab is a second way in, for a reader who arrived thinking "Windows Update"
    /// rather than thinking "ping".
    ///
    /// The same view models as the Tweaks tab, not copies: a row switched here is the same
    /// object that is already on screen there, so the two can never disagree.
    /// </summary>
    public ObservableCollection<TweakItemViewModel> UpdateTweaks { get; } = [];

    /// <summary>
    /// The same rows as the page shows them: what suits nearly everybody first, what is a matter of
    /// taste next, and what can do harm folded away. See <see cref="UpdateSettingViewModel"/>.
    /// </summary>
    public IReadOnlyList<UpdateSettingGroup> UpdateGroups { get; } =
        [.. Enum.GetValues<UpdateSettingLevel>().Select(level => new UpdateSettingGroup(level))];

    public AsyncCommand ToggleUpdateDetailsCommand { get; }
    public AsyncCommand FoldUpdateGroupCommand { get; }
    public AsyncCommand ShowUpdateTweakCommand { get; }

    /// <summary>The cards: Windows' own way, the recommended way, and the monthly security updates with little else.</summary>
    public IReadOnlyList<UpdateModeViewModel> UpdateModes { get; } =
        [.. Enum.GetValues<UpdateMode>().Select(mode => new UpdateModeViewModel(mode))];

    /// <summary>Sets the page to one of the cards, given as the parameter.</summary>
    public AsyncCommand UseUpdateModeCommand { get; }

    public AsyncCommand ShowUpdateSwitchesCommand { get; }

    /// <summary>
    /// What the cards cannot show: that the PC matches none of them, or that switches no card
    /// covers are on as well. Empty when the marked card is the whole answer.
    /// </summary>
    public string UpdateModeNote
    {
        get
        {
            if (UpdateTweaks.Count == 0)
                return "";

            if (!UpdateModes.Any(m => m.IsCurrent))
                return Strings.Get("updates.mode.custom");

            var extra = UpdateTweaks.Count(t =>
                t.ShowsAsApplied && UpdateModeViewModel.Wants(UpdateMode.Recommended, t.Id) is null);
            return extra > 0 ? Strings.Format("updates.mode.extra", extra) : "";
        }
    }

    public bool HasUpdateModeNote => UpdateModeNote.Length > 0;

    /// <summary>The single switches, folded away until somebody wants to choose for themselves.</summary>
    public bool ShowUpdateSwitches
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(UpdateSwitchesLabel));
        }
    }

    public string UpdateSwitchesLabel => Strings.Get(ShowUpdateSwitches ? "updates.fold.hide" : "updates.switches.show");

    public bool CanUseUpdateMode => !UpdatesNeedAdmin && !IsBusy;

    /// <summary>
    /// Said once above the list. Every switch on the page needs the same rights, so a note on each
    /// row was the same sentence ten times over.
    /// </summary>
    public bool UpdatesNeedAdmin => UpdateTweaks.Any(t => t.NeedsAdmin);

    public string UpdatesAdminNote => Strings.Get("updates.needsadmin");

    /// <summary>
    /// Turns on what the mode has on and undoes what it has off, touching nothing already right.
    ///
    /// Undoing needs the value from before, and Nostos only has that for what it turned on itself.
    /// A switch something else turned on therefore stays on, and the summary says so: the card the
    /// reader pressed will not be the one marked, and that needs a reason next to it.
    /// </summary>
    private async Task UseUpdateModeAsync(UpdateModeViewModel? card)
    {
        if (card is null || !card.IsAvailable || _backend is null || !CanUseUpdateMode)
            return;

        IsBusy = true;
        var activity = _activity.Begin(Strings.Format("activity.applying", card.Title));
        try
        {
            var results = new List<ChangeResult>();
            foreach (var tweak in UpdateTweaks.Where(t => t.IsApplicable).ToList())
            {
                if (UpdateModeViewModel.Wants(card.Mode, tweak.Id) is not { } wanted
                    || wanted == tweak.IsApplied)
                {
                    continue;
                }

                results.AddRange(wanted
                    ? await _backend.ApplyAsync(tweak.Id, tweak.SelectedOptions, ct: _shutdown.Token)
                    : await _backend.RevertAsync(tweak.Id, _shutdown.Token));
            }

            var kept = results.Count(r => r.Outcome == Outcome.NothingToRevert);
            var failed = results.Any(r => r.Outcome is Outcome.Failed or Outcome.RolledBack or Outcome.Unverified);
            Report(() => kept > 0 && !failed
                ? new ChangeSummary(
                    Strings.Format("updates.mode.kept", kept), Strings.Get("updates.mode.kept.detail"), IsProblem: false)
                : ChangeSummary.ForMany(results, card.Title));

            await ReloadAsync();
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    private void RaiseUpdateSettings()
    {
        Raise(nameof(UpdateSummary));

        // One card at most: the first that fits, where too little applies here to tell them apart.
        var found = false;
        foreach (var mode in UpdateModes)
        {
            mode.Update(UpdateTweaks, found);
            found |= mode.IsCurrent;
        }

        Raise(nameof(UpdateModeNote));
        Raise(nameof(HasUpdateModeNote));
        Raise(nameof(CanUseUpdateMode));
        Raise(nameof(UpdatesNeedAdmin));
        Raise(nameof(UpdatesAdminNote));
    }

    /// <summary>The tag that puts a tweak on the Windows Update tab.</summary>
    public const string UpdateTag = "windows-update";

    /// <summary>How many of them are on, for the chip above the list.</summary>
    public string UpdateSummary => Strings.Format(
        "updates.summary", UpdateTweaks.Count(t => t.ShowsAsApplied), UpdateTweaks.Count);

    /// <summary>
    /// Switch one tweak the way the Startup tab switches a program: on if it is off, off if it
    /// is on. The Tweaks tab keeps Apply, Dry run and Revert as separate buttons, because that
    /// is a page for reading a tweak before deciding. This is a page for deciding.
    /// </summary>
    public AsyncCommand ToggleTweakCommand { get; }

    public AsyncCommand ToggleStartupCommand { get; }

    public AsyncCommand RefreshStartupCommand { get; }
}
