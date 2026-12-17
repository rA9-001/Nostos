using System.Collections.ObjectModel;
using Nostos.Core.Engine;
using Nostos.Core.Localization;
using Nostos.Ipc;

namespace Nostos.App.ViewModels;

/// <summary>
/// Changes Nostos no longer offers that are still applied on this PC. They are not in the
/// list any more, so the Tweaks page says so in one card with one button that undoes them all.
/// </summary>
public sealed partial class MainWindowViewModel
{
    public ObservableCollection<TweakItemViewModel> RetiredApplied { get; } = [];

    public bool HasRetiredApplied => RetiredApplied.Count > 0;

    public string RetiredText => Strings.Format(
        "tweaks.retired.text", RetiredApplied.Count, string.Join(", ", RetiredApplied.Select(t => t.Title)));

    public AsyncCommand UndoRetiredCommand => field ??= new AsyncCommand(UndoRetiredAsync, () => !IsBusy && HasRetiredApplied);

    private void SyncRetired()
    {
        var wanted = _allTweaks.Where(t => t.IsRetired && t.IsManaged).OrderBy(t => t.Title, StringComparer.CurrentCulture).ToList();
        if (wanted.Select(t => t.Id).SequenceEqual(RetiredApplied.Select(t => t.Id), StringComparer.OrdinalIgnoreCase))
            return;

        RetiredApplied.Clear();
        foreach (var tweak in wanted)
            RetiredApplied.Add(tweak);

        Raise(nameof(HasRetiredApplied));
        Raise(nameof(RetiredText));
        UndoRetiredCommand.RaiseCanExecuteChanged();
    }

    private async Task UndoRetiredAsync()
    {
        if (_backend is null || !HasRetiredApplied)
            return;

        IsBusy = true;
        var activity = _activity.Begin(Strings.Get("tweaks.retired.undoing"));
        try
        {
            var results = new List<ChangeResult>();
            foreach (var tweak in RetiredApplied.ToList())
                results.AddRange(await _backend.RevertAsync(tweak.Id, _shutdown.Token).ConfigureAwait(true));

            Report(() => ChangeSummary.ForMany(results, Strings.Get("tweaks.retired.title")));
            await ReloadAsync().ConfigureAwait(true);
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }
}
