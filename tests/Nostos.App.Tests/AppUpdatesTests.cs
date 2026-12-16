using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Win32.Apps;

namespace Nostos.App.Tests;

/// <summary>The Updates view of the Apps page, over a winget that exists only in memory.</summary>
public sealed class AppUpdatesTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private sealed class FakeWinget(params AppUpdate[] updates) : IAppUpdateSource
    {
        public bool IsAvailable { get; init; } = true;
        public bool IsElevated { get; init; }
        public int Lists { get; private set; }
        public List<string> Updated { get; } = [];
        public Dictionary<string, AppUpdateResult> Results { get; } = [];
        public Action<string>? During { get; set; }

        /// <summary>What winget lists after an update. Unset, what it did before, minus what was updated.</summary>
        public IReadOnlyList<AppUpdate>? After { get; set; }

        public Task<IReadOnlyList<AppUpdate>> ListAsync(CancellationToken ct)
        {
            Lists++;
            var listed = Updated.Count == 0 && Together.Count == 0
                ? updates
                : After ?? [.. updates.Where(u => !Updated.Concat(Together).Any(x => x.EndsWith(u.Id, StringComparison.Ordinal))
                                                  || (Results.TryGetValue(u.Id, out var r) && !r.Succeeded))];
            return Task.FromResult<IReadOnlyList<AppUpdate>>(listed);
        }

        public List<string> Together { get; } = [];
        public bool Declines { get; set; }

        public Task<bool> UpdateTogetherAsync(
            IReadOnlyList<string> ids, Action<string> started, Action<AppUpdateResult> finished, Func<bool> stop)
        {
            if (Declines)
                return Task.FromResult(false);

            foreach (var id in ids)
            {
                Together.Add(id);
                started(id);
                finished(Results.GetValueOrDefault(id) ?? new AppUpdateResult(id, AppUpdateOutcome.Updated));
            }

            return Task.FromResult(true);
        }

        public Task<AppUpdateResult> UpdateAsync(string id, CancellationToken ct)
        {
            Updated.Add(id);
            During?.Invoke(id);
            return Task.FromResult(Results.GetValueOrDefault(id) ?? new AppUpdateResult(id, AppUpdateOutcome.Updated));
        }
    }

    private static readonly AppUpdate[] Three =
    [
        new("Git", "Git.Git", "2.55", "2.56"),
        new("Blender", "BlenderFoundation.Blender", "5.2", "5.3", ForEveryone: true),
        new("Discord", "Discord.Discord", "1.0", "1.1", ExplicitOnly: true),
    ];

    private static async Task<(AppUpdatesViewModel Page, FakeWinget Winget, List<string> Recorded)> CheckedAsync(FakeWinget? winget = null)
    {
        winget ??= new FakeWinget(Three);
        var recorded = new List<string>();
        var page = new AppUpdatesViewModel(winget, record: (row, result) =>
        {
            recorded.Add($"{row.Id}:{result.Outcome}");
            return Task.CompletedTask;
        });
        await page.CheckCommand.ExecuteAsync(null);
        return (page, winget, recorded);
    }

    [Fact]
    public async Task Nothing_is_asked_until_the_button_and_programs_that_update_themselves_are_left_out()
    {
        var winget = new FakeWinget(Three);
        var page = new AppUpdatesViewModel(winget);
        Assert.True(page.IsFresh);
        Assert.Equal(0, winget.Lists);

        await page.CheckCommand.ExecuteAsync(null);

        Assert.Equal(["Blender", "Git"], page.Rows.Select(r => r.Name));
        Assert.Equal([true, true], page.Rows.Select(r => r.IsSelected));
        Assert.Equal("2 updates", page.SummaryText);
        Assert.Equal("Update selected (2)", page.UpdateSelectedText);
    }

    [Fact]
    public async Task Update_selected_updates_only_the_ticked_ones_one_at_a_time_and_records_each()
    {
        var (page, winget, recorded) = await CheckedAsync();
        page.Rows[0].IsSelected = false;

        await page.UpdateSelectedCommand.ExecuteAsync(null);

        Assert.Equal(["Git.Git"], winget.Updated);
        Assert.Empty(winget.Together);
        Assert.Equal(["Git.Git:Updated"], recorded);
        Assert.Equal(AppUpdateState.Updated, page.Rows[1].State);
        Assert.Equal("Done: 1 updated.", page.Notice);
        Assert.Equal("1 update", page.SummaryText);
    }

    [Fact]
    public async Task Update_all_leaves_out_what_updates_itself()
    {
        var (page, winget, _) = await CheckedAsync();

        await page.UpdateAllCommand.ExecuteAsync(null);

        Assert.Equal(["BlenderFoundation.Blender"], winget.Together);
        Assert.Equal(["Git.Git"], winget.Updated);
    }

    [Fact]
    public async Task A_failure_says_why_in_words_and_stays_ticked_to_try_again()
    {
        var winget = new FakeWinget(Three);
        winget.Results["Git.Git"] = new AppUpdateResult("Git.Git", AppUpdateOutcome.Failed, "in use:tail.exe, grep.exe");
        var (page, _, _) = await CheckedAsync(winget);

        await page.UpdateAllCommand.ExecuteAsync(null);

        var git = page.Rows.Single(r => r.Id == "Git.Git");
        Assert.True(git.IsFailed);
        Assert.Equal("These are using it: tail.exe, grep.exe. Close them and try again.", git.FailureText);
        Assert.True(git.IsSelected && git.CanSelect);
        Assert.Equal("1 updated, 1 failed. The reason is under each one that failed.", page.Notice);
    }

    [Fact]
    public async Task Stop_lets_the_running_update_finish_and_starts_no_other()
    {
        var winget = new FakeWinget(Three);
        AppUpdatesViewModel? page = null;
        var two = new FakeWinget(new("Git", "Git.Git", "1", "2"), new("Node", "Node.js", "1", "2"));
        two.During = _ => page!.StopCommand.Execute(null);
        (page, _, _) = await CheckedAsync(two);

        await page.UpdateAllCommand.ExecuteAsync(null);

        Assert.Single(two.Updated);
        Assert.Equal(AppUpdateState.Updated, page.Rows[0].State);
        Assert.Equal(AppUpdateState.Waiting, page.Rows[1].State);
    }

    [Fact]
    public void Without_winget_the_page_says_so()
    {
        Assert.True(new AppUpdatesViewModel(new FakeWinget { IsAvailable = false }).IsWingetMissing);
    }

    [Fact]
    public async Task What_is_installed_for_everyone_goes_through_one_prompt_and_the_rest_through_none()
    {
        var (page, winget, recorded) = await CheckedAsync();
        Assert.True(page.MayAsk);

        await page.UpdateAllCommand.ExecuteAsync(null);

        Assert.Equal(["BlenderFoundation.Blender"], winget.Together);
        Assert.Equal(["Git.Git"], winget.Updated);
        Assert.Equal(2, recorded.Count);
    }

    [Fact]
    public async Task Declining_the_prompt_says_so_on_each_of_those_and_still_updates_the_rest()
    {
        var (page, winget, _) = await CheckedAsync(new FakeWinget(Three) { Declines = true });

        await page.UpdateAllCommand.ExecuteAsync(null);

        var blender = page.Rows.Single(r => r.Id == "BlenderFoundation.Blender");
        Assert.True(blender.IsFailed);
        Assert.StartsWith("Windows was not given permission", blender.FailureText, StringComparison.Ordinal);
        Assert.Equal(["Git.Git"], winget.Updated);
    }

    [Fact]
    public async Task Run_as_administrator_what_is_installed_for_one_account_goes_to_a_copy_with_ordinary_rights()
    {
        var (page, winget, _) = await CheckedAsync(new FakeWinget(Three) { IsElevated = true });
        Assert.True(page.Rows.All(r => r.CanSelect));
        Assert.False(page.MayAsk);

        await page.UpdateAllCommand.ExecuteAsync(null);

        Assert.Equal(["BlenderFoundation.Blender"], winget.Updated);
        Assert.Equal(["Git.Git"], winget.Together);
    }

    [Fact]
    public async Task A_failed_update_can_be_tried_again_with_its_installer_window()
    {
        var winget = new FakeWinget(Three);
        winget.Results["Git.Git"] = new AppUpdateResult("Git.Git", AppUpdateOutcome.Failed, "installer:6");
        var (page, _, _) = await CheckedAsync(winget);
        await page.UpdateAllCommand.ExecuteAsync(null);
        var git = page.Rows.Single(r => r.Id == "Git.Git");
        Assert.False(git.CanReplace);

        winget.Results.Clear();
        await page.RetryWithWindowCommand.ExecuteAsync(git);

        Assert.Equal("window:Git.Git", winget.Updated[^1]);
        Assert.Equal(AppUpdateState.Updated, git.State);
    }

    [Fact]
    public async Task Another_edition_is_offered_to_be_replaced_and_only_on_request()
    {
        var winget = new FakeWinget(Three);
        winget.Results["Git.Git"] = new AppUpdateResult("Git.Git", AppUpdateOutcome.Failed, "technology");
        var (page, _, _) = await CheckedAsync(winget);
        await page.UpdateAllCommand.ExecuteAsync(null);
        var git = page.Rows.Single(r => r.Id == "Git.Git");
        Assert.True(git.CanReplace);
        Assert.StartsWith("The installed edition is a different kind", git.FailureText, StringComparison.Ordinal);
        Assert.DoesNotContain(winget.Updated, u => u.StartsWith("replace:", StringComparison.Ordinal));

        await page.ReplaceCommand.ExecuteAsync(git);
        Assert.True(git.ConfirmingReplace);
        Assert.DoesNotContain(winget.Updated, u => u.StartsWith("replace:", StringComparison.Ordinal));
        Assert.Contains("removes Git", git.ReplaceWarning, StringComparison.Ordinal);
        Assert.Contains("no data folders", git.ReplaceWarning, StringComparison.Ordinal);

        await page.ReplaceCommand.ExecuteAsync(git);

        Assert.Equal("replace:Git.Git", winget.Updated[^1]);
    }

    [Fact]
    public async Task An_update_winget_cannot_install_here_is_not_called_done_and_not_offered_again()
    {
        var winget = new FakeWinget(Three);
        winget.Results["Git.Git"] = new AppUpdateResult("Git.Git", AppUpdateOutcome.Failed, "notapplicable");
        var memory = new MemoryAppUpdateMemory();
        var page = new AppUpdatesViewModel(winget, memory: memory);
        await page.CheckCommand.ExecuteAsync(null);

        await page.UpdateAllCommand.ExecuteAsync(null);

        var git = page.Rows.Single(r => r.Id == "Git.Git");
        Assert.Equal(AppUpdateState.Failed, git.State);
        Assert.True(git.CannotUpdate);
        Assert.False(git.CanRetryWithWindow);
        Assert.Contains("cannot be updated in place", git.FailureText, StringComparison.Ordinal);
        Assert.True(git.CanReplace);
        Assert.Equal("Reinstall for every user", git.ReplaceLabel);

        await page.CheckCommand.ExecuteAsync(null);
        var again = page.Rows.Single(r => r.Id == "Git.Git");
        Assert.True(again.CannotUpdate);
        Assert.False(again.IsSelected);
        Assert.Equal("Up to date", page.SummaryText);

        winget.Updated.Clear();
        await page.UpdateAllCommand.ExecuteAsync(null);
        Assert.DoesNotContain("Git.Git", winget.Updated);

        // Reinstalled for every user, it is no longer held back.
        winget.Results.Clear();
        await page.ReplaceCommand.ExecuteAsync(again);
        await page.CancelReplaceCommand.ExecuteAsync(again);
        Assert.False(again.ConfirmingReplace);
        await page.ReplaceCommand.ExecuteAsync(again);
        await page.ReplaceCommand.ExecuteAsync(again);
        Assert.Equal("replace:Git.Git", winget.Updated[^1]);
        Assert.Empty(memory.Load());
    }

    [Fact]
    public async Task History_names_the_program_and_the_version()
    {
        var entry = Assert.Single(JournalEntryViewModel.Build(
            [new Nostos.Ipc.JournalLine(DateTimeOffset.Now, "app-update:Git.Git", "ApplyCommitted", "app-update", "Git 2.56", null)],
            id => id));

        Assert.Equal("Updated Git 2.56", entry.Headline);
        await Task.CompletedTask;
    }

    private sealed class FakeGuard : IReinstallGuard
    {
        public List<string> Steps { get; } = [];
        public bool InUse { get; init; }

        public IReadOnlyList<string> DataFolders(string name) => [@"C:\Users\me\AppData\Local\Docker", @"C:\Users\me\.docker"];

        public Task<IReadOnlyList<string>> CloseAsync(string name)
        {
            Steps.Add("close");
            return Task.FromResult<IReadOnlyList<string>>([name]);
        }

        public IReadOnlyList<SetAside> SetAsideAll(IReadOnlyList<string> folders)
        {
            if (InUse)
                throw new IOException(folders[0]);
            Steps.Add("aside");
            return [.. folders.Select(f => new SetAside(f, f + ".saved"))];
        }

        public IReadOnlyList<SetAside> PutBackAll(IReadOnlyList<SetAside> moved)
        {
            Steps.Add("back");
            return [];
        }

        public IReadOnlyList<string> Recover() => [];
    }

    private static async Task<(AppUpdatesViewModel Page, FakeWinget Winget, FakeGuard Guard, AppUpdateRow Row)> RefusedAsync(FakeGuard guard)
    {
        var winget = new FakeWinget(Three);
        winget.Results["Git.Git"] = new AppUpdateResult("Git.Git", AppUpdateOutcome.Failed, "notapplicable");
        var page = new AppUpdatesViewModel(winget, guard: guard);
        await page.CheckCommand.ExecuteAsync(null);
        await page.UpdateAllCommand.ExecuteAsync(null);
        winget.Results.Clear();
        winget.During = id => guard.Steps.Add("winget " + id);
        return (page, winget, guard, page.Rows.Single(r => r.Id == "Git.Git"));
    }

    [Fact]
    public async Task A_reinstall_closes_the_program_and_keeps_its_data_aside_until_the_new_one_is_in()
    {
        var (page, _, guard, git) = await RefusedAsync(new FakeGuard());

        await page.ReplaceCommand.ExecuteAsync(git);
        Assert.Contains(@"C:\Users\me\.docker", git.ReplaceWarning, StringComparison.Ordinal);
        Assert.Empty(guard.Steps);

        await page.ReplaceCommand.ExecuteAsync(git);

        Assert.Equal(["close", "aside", "winget replace:Git.Git", "close", "back"], guard.Steps);
        Assert.StartsWith("Git: your data is back", page.Notice, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_data_folder_in_use_stops_the_reinstall_before_anything_is_removed()
    {
        var (page, winget, guard, git) = await RefusedAsync(new FakeGuard { InUse = true });

        await page.ReplaceCommand.ExecuteAsync(git);
        await page.ReplaceCommand.ExecuteAsync(git);

        Assert.DoesNotContain(winget.Updated, u => u.StartsWith("replace:", StringComparison.Ordinal));
        Assert.Contains("nothing was removed", git.FailureText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task An_update_that_changed_nothing_is_called_a_failure_and_one_already_current_is_said_and_left_out()
    {
        var winget = new FakeWinget(Three);
        winget.After = Three;
        var memory = new MemoryAppUpdateMemory();
        var page = new AppUpdatesViewModel(winget, memory: memory,
            filesAt: (name, wanted) => name == "Blender" ? wanted : null);
        await page.CheckCommand.ExecuteAsync(null);

        await page.UpdateAllCommand.ExecuteAsync(null);

        var blender = page.Rows.Single(r => r.Id == "BlenderFoundation.Blender");
        Assert.Equal(AppUpdateState.Updated, blender.State);
        Assert.StartsWith("Already up to date: its files are version 5.3", blender.Note, StringComparison.Ordinal);

        var git = page.Rows.Single(r => r.Id == "Git.Git");
        Assert.Equal(AppUpdateState.Failed, git.State);
        Assert.Contains("still version 2.55", git.FailureText, StringComparison.Ordinal);

        await page.CheckCommand.ExecuteAsync(null);
        Assert.DoesNotContain(page.Rows, r => r.Id == "BlenderFoundation.Blender");
    }
}
