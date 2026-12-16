using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Ipc;

namespace Nostos.App.Tests;

/// <summary>
/// The startup tab.
///
/// It is deliberately not a tweak list. There is no catalog entry per program, no risk rating
/// and no evidence claim, because the catalog cannot know what is installed on a machine: the
/// question here is "do I want Razer Synapse running before I have asked for it", which is a
/// fact about the reader rather than about Windows.
///
/// What the tests hold is the part that could quietly lie -- the row showing a state the machine
/// does not actually have.
/// </summary>
public sealed class StartupTabTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private static StartupEntry Entry(
        string id = "user-run:Steam",
        string name = "Steam",
        bool enabled = true,
        bool machineWide = false)
        => new(id, name, "UserRun", $@"C:\Games\{name}.exe -silent",
            $@"C:\Games\{name}.exe", enabled, @"HKCU\...\CurrentVersion\Run", machineWide);

    private static StartupItemViewModel Row(
        StartupEntry entry, Func<StartupItemViewModel, bool, Task>? toggle = null)
        => new(entry, toggle ?? ((_, _) => Task.CompletedTask));

    [Fact]
    public void A_row_shows_the_program_rather_than_the_registry_value_name()
    {
        // A Run value's name is chosen by whoever wrote the installer: "RtkAudUService" and
        // "Update.exe" identify nothing on their own. The name is still the best short label,
        // so the path goes underneath it and does the identifying.
        var row = Row(Entry());

        Assert.Equal("Steam", row.Name);
        Assert.Equal(@"C:\Games\Steam.exe", row.Path);
    }

    [Fact]
    public void A_command_that_could_not_be_resolved_still_shows_something()
    {
        // Better than a blank cell: the raw command line is what the reader would have seen in
        // regedit, and it is enough to identify the program even when it cannot be resolved.
        var row = Row(Entry() with { ExecutablePath = null, Command = "rundll32 something,Entry" });

        Assert.Equal("rundll32 something,Entry", row.Path);
    }

    [Fact]
    public void A_disabled_row_is_dimmed_rather_than_only_labelled()
    {
        // The list's whole job is answering "what starts with my PC". The first version drew on
        // and off rows identically apart from a small pill at the far right, which made that
        // answer take fifteen edge-to-edge reads instead of one glance down the column.
        Assert.Equal(1.0, Row(Entry(enabled: true)).RowOpacity);
        Assert.True(Row(Entry(enabled: false)).RowOpacity < 0.6);
    }

    [Fact]
    public void The_scope_badge_says_who_an_entry_applies_to()
    {
        Assert.Equal("This account", Row(Entry(machineWide: false)).ScopeText);
        Assert.Equal("All users", Row(Entry(machineWide: true)).ScopeText);
    }

    [Fact]
    public void The_scope_badge_is_translated()
    {
        var row = Row(Entry(machineWide: true));

        Strings.Language = Language.German;
        row.RefreshText();

        Assert.Equal("Alle Benutzer", row.ScopeText);
    }

    [Fact]
    public void The_switch_crossfades_rather_than_blinking_between_two_words()
    {
        // Both halves of the switch are always in the tree and one of them is transparent, so a
        // flipped row animates. That is the affordance doing its job: a control that visibly
        // moves when clicked is one people believe they can click, and the first version -- a
        // word at the far right that silently changed from "On" to "Off" -- was not.
        var on = Row(Entry(enabled: true));
        var off = Row(Entry(enabled: false));

        Assert.Equal(1, on.OnOpacity);
        Assert.Equal(0, on.OffOpacity);
        Assert.Equal(0, off.OnOpacity);
        Assert.Equal(1, off.OffOpacity);
    }

    [Fact]
    public void The_row_says_what_clicking_it_will_do()
    {
        // On the tooltip rather than the row, because it is the same sentence fifteen times and
        // printing it on every line would bury the program names it is there to help with.
        Assert.Contains("stop Steam", Row(Entry(enabled: true)).ToggleHint, StringComparison.Ordinal);
        Assert.Contains("let Steam", Row(Entry(enabled: false)).ToggleHint, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Switching_a_row_asks_for_the_opposite_of_what_it_currently_is()
    {
        var asked = new List<bool>();
        var row = Row(Entry(enabled: true), (_, enabled) =>
        {
            asked.Add(enabled);
            return Task.CompletedTask;
        });

        await row.ToggleAsync();

        Assert.Equal([false], asked);
    }

    [Fact]
    public async Task A_row_cannot_be_switched_twice_while_the_first_write_is_in_flight()
    {
        // Two writes racing to the same approval value is a way to end up with a row and a
        // machine that disagree, and the second click buys nothing anyway.
        var gate = new TaskCompletionSource();
        var calls = 0;

        var row = Row(Entry(), (_, _) =>
        {
            calls++;
            return gate.Task;
        });

        var first = row.ToggleAsync();
        Assert.False(row.IsInteractive);

        await row.ToggleAsync();
        Assert.Equal(1, calls);

        gate.SetResult();
        await first;
        Assert.True(row.IsInteractive);
    }

    [Fact]
    public void A_row_takes_the_state_the_machine_reports_not_the_one_that_was_asked_for()
    {
        // The important one. A machine-wide entry goes to the service and can be refused -- an
        // unelevated app with no service installed cannot write HKLM -- and a row that flipped
        // anyway would be claiming something about the machine that is not true.
        var row = Row(Entry(enabled: true));

        row.Update(Entry(enabled: true));

        Assert.True(row.IsEnabled);
        Assert.Equal(1.0, row.RowOpacity);
    }

    [Fact]
    public async Task The_window_lists_what_is_on_the_machine_without_asking_the_backend()
    {
        // Reading the list needs no privilege, so it is done in-process. That is why the tab
        // works before the service is installed, and it is why nothing here is stubbed: the
        // backend is only ever asked to *write*.
        var backend = new FakeBackend();
        var viewModel = new MainWindowViewModel(backend);

        await viewModel.InitialiseAsync();

        Assert.NotNull(viewModel.StartupItems);
        Assert.Empty(backend.StartupSets);
    }

    [Fact]
    public void The_summary_counts_what_will_actually_run()
    {
        var backend = new FakeBackend();
        var viewModel = new MainWindowViewModel(backend);

        // Whatever this machine has, the line has to agree with the rows on screen.
        var enabled = viewModel.StartupItems.Count(i => i.IsEnabled);
        Assert.Contains(enabled.ToString(), viewModel.StartupSummary, StringComparison.Ordinal);
        Assert.Contains(
            viewModel.StartupItems.Count.ToString(), viewModel.StartupSummary, StringComparison.Ordinal);
    }

    [Fact]
    public void What_starts_comes_first_and_both_halves_are_by_name()
    {
        static StartupEntry Entry(string name, bool enabled)
            => new("user-run:" + name, name, "UserRun", name, name, enabled, "Run", false);

        var ordered = MainWindowViewModel.StartupOrder(
            [Entry("Zoom", true), Entry("adobe", false), Entry("Steam", false), Entry("discord", true), Entry("Argus", true)],
            e => e);

        Assert.Equal(["Argus", "discord", "Zoom", "adobe", "Steam"], ordered.Select(e => e.Name));
    }

    [Fact]
    public async Task The_window_shows_them_in_that_order()
    {
        var viewModel = new MainWindowViewModel(new FakeBackend());
        await viewModel.InitialiseAsync();

        Assert.Equal(
            MainWindowViewModel.StartupOrder(viewModel.StartupItems, i => i.Entry).Select(i => i.Id),
            viewModel.StartupItems.Select(i => i.Id));
    }

    // ------------------------------------------------------------ what each entry costs

    private static readonly DateTime SignIn = new(2026, 12, 16, 11, 1, 49, DateTimeKind.Utc);

    private static Nostos.Win32.Services.RunningProgram Running(double secondsAfterSignIn, long megabytes)
        => new(@"C:\Games\Steam.exe", SignIn.AddSeconds(secondsAfterSignIn), megabytes << 20, 1);

    [Fact]
    public void A_running_entry_says_when_it_started_and_what_it_holds()
    {
        var row = Row(Entry());
        row.SetRuntime(Running(4.2, 212), SignIn);

        Assert.Equal("Started 4.2 s after sign-in · 212 MB in use now", row.RuntimeText);
    }

    [Fact]
    public void Something_opened_by_hand_later_is_not_credited_to_the_start()
    {
        var row = Row(Entry());
        row.SetRuntime(Running(3600, 168), SignIn);

        Assert.Equal("Running · 168 MB in use now", row.RuntimeText);
        Assert.Null(row.SecondsAfterSignIn);
    }

    [Fact]
    public void An_entry_that_is_off_has_no_cost_even_when_its_program_is_running()
    {
        var row = Row(Entry(enabled: false));
        row.SetRuntime(Running(3600, 168), SignIn);

        Assert.False(row.HasRuntime);
    }

    [Fact]
    public void A_service_seen_only_by_name_says_what_it_holds_without_a_start_time()
    {
        var row = Row(Entry() with { Source = "Service" });
        row.SetRuntime(new Nostos.Win32.Services.RunningProgram("mullvad-daemon", null, 41L << 20, 1), SignIn);

        Assert.Equal("Running · 41 MB in use now", row.RuntimeText);
        Assert.Equal(StartupKind.Service, row.Kind);
    }

    [Fact]
    public void The_boot_card_adds_up_what_started_after_sign_in()
    {
        var steam = Row(Entry());
        steam.SetRuntime(Running(9.9, 100), SignIn);
        var off = Row(Entry(id: "user-run:Zoom", name: "Zoom", enabled: false));
        off.SetRuntime(Running(2, 500), SignIn);
        var task = Row(Entry(id: "task:\\RTSS", name: "RTSS") with { Source = "TaskAtSignIn" });
        task.SetRuntime(Running(0.3, 4), SignIn);

        var boots = new Nostos.Win32.Services.BootTimeline(
        [
            new(SignIn.AddSeconds(-16.5), SignIn, Nostos.Win32.Services.BootKind.Full),
            new(SignIn.AddDays(-1), SignIn.AddDays(-1).AddSeconds(10), Nostos.Win32.Services.BootKind.Full),
            new(SignIn.AddDays(-2), SignIn.AddDays(-2).AddHours(2), Nostos.Win32.Services.BootKind.Full),   // walked away
        ], 9.079);

        var card = new BootSummaryViewModel();
        card.Update(boots, [steam, off, task]);

        Assert.Equal("9.1 s", card.FirmwareText);
        Assert.Equal("16.5 s", card.SignInText);
        Assert.Equal("2 running", card.ProgramsText);
        Assert.Equal("104 MB in use; the last started 9.9 s after sign-in.", card.ProgramsDetail);
        Assert.Equal("Over the last 2 starts: 13.3 s to sign-in on average, 10.0 s at the fastest.", card.AverageText);
        Assert.False(card.WasFastStartup);
    }
}
