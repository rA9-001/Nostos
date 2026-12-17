using Nostos.App.Backends;
using Nostos.App.ViewModels;
using Nostos.Core.Engine;
using Nostos.Core.Localization;
using Nostos.Ipc;
using Nostos.Tweaks.Native;
using Nostos.Win32.Nvidia;

namespace Nostos.App.Tests;

/// <summary>
/// The NVIDIA tab, driven against a driver that exists only in memory.
///
/// What matters is that the click lands on the right profile with the right value, through the
/// backend -- because the backend is what journals it -- and that the tab tells the truth about
/// where each value came from.
/// </summary>
public sealed class NvidiaTabTests
{
    private const uint PowerMode = 0x1057EB71;
    private const uint ShaderCache = 0x00198FFF;
    private const uint FrameRateLimiter = 0x10835002;
    private const uint Unnamed = 0x00ABCDEF;

    private static DriverSetting Stored(uint id, string name, uint value, bool predefined = false,
        uint? predefinedValue = null, bool changed = false)
        => new(id, name, DriverSettingType.Dword, DriverSettingSource.Profile, predefined, predefinedValue, value, null, changed);

    /// <summary>A driver database in memory. The backend below edits it the way the real one would.</summary>
    private sealed class FakeDriver : IDriverProfileSource
    {
        public string? Unavailable { get; init; }

        public int Reads { get; private set; }

        public List<DriverProfile> Profiles { get; } =
        [
            new(DriverProfiles.BaseProfileName, IsBase: true, IsGlobal: true, IsPredefined: true, SettingCount: 2, [], ChangedCount: 1),
            new("Counter-strike 2", IsBase: false, IsGlobal: false, IsPredefined: true, SettingCount: 3, ["cs2.exe"], ChangedCount: 1),
            new("Some Racing Game", IsBase: false, IsGlobal: false, IsPredefined: false, SettingCount: 0,
                ["racer.exe", "racer_dx12.exe", "launcher.exe"]),
        ];

        public Dictionary<string, List<DriverSetting>> Stored { get; } = new(StringComparer.OrdinalIgnoreCase)
        {
            [DriverProfiles.BaseProfileName] =
            [
                NvidiaTabTests.Stored(PowerMode, "Power management mode", 5),
                NvidiaTabTests.Stored(ShaderCache, "Shader Cache", 0, changed: true),
            ],
            ["Counter-strike 2"] =
            [
                NvidiaTabTests.Stored(Unnamed, "0x00ABCDEF", 4, predefined: true, predefinedValue: 4),
                NvidiaTabTests.Stored(PowerMode, "Power management mode", 1, predefinedValue: 5, changed: true),
                new(0x00F00BA4, "Some string", DriverSettingType.WString, DriverSettingSource.Profile, false, null, null, "text"),
            ],
            ["Some Racing Game"] = [],
        };

        public IReadOnlyList<DriverProfile> ListProfiles()
        {
            Reads++;
            return [.. Profiles];
        }

        public DriverProfile? ReadProfile(string profile)
            => Profiles.FirstOrDefault(p => string.Equals(p.Name, profile, StringComparison.OrdinalIgnoreCase));

        public IReadOnlyList<DriverSetting> ReadProfileSettings(string profile) => Stored[profile];

        /// <summary>Resolves the way the driver does: this profile, else global, else nothing.</summary>
        public IReadOnlyDictionary<uint, DriverSetting?> ReadSettings(string profile, IEnumerable<uint> settingIds)
            => settingIds.ToDictionary(id => id, id =>
            {
                if (Stored[profile].FirstOrDefault(s => s.Id == id) is { } own)
                    return own;
                return Stored[DriverProfiles.BaseProfileName].FirstOrDefault(s => s.Id == id) is { } global
                    ? global with { Source = DriverSettingSource.Global, IsChanged = false }
                    : null;
            });

        public IReadOnlyList<DriverSettingInfo> ListKnownSettings() =>
        [
            new(PowerMode, "Power management mode", DriverSettingType.Dword, 5, [0, 1, 2, 3, 4, 5]),
            new(ShaderCache, "Shader Cache", DriverSettingType.Dword, 1, [0, 1]),
            new(FrameRateLimiter, "Frame Rate Limiter", DriverSettingType.Dword, 0, [0]),
        ];
    }

    /// <summary>A backend whose changes land in the fake driver, so the tab can be watched reacting.</summary>
    private sealed class DriverBackend(FakeDriver driver) : FakeBackend
    {
        public HashSet<string> Outstanding { get; } = new(StringComparer.OrdinalIgnoreCase);

        /// <summary>Program changes whose attaching created the profile, as the journal would record.</summary>
        public HashSet<string> Creators { get; } = new(StringComparer.OrdinalIgnoreCase);

        public IReadOnlyCollection<OutstandingChange> Changes()
            => [.. Outstanding.Select(id => new OutstandingChange(id, Creators.Contains(id)))];

        /// <summary>Undoes a program the way the real tweak does: off the profile, and the profile gone if this created it and it is empty.</summary>
        public override Task<IReadOnlyList<ChangeResult>> RevertAsync(string tweakId, CancellationToken ct = default)
        {
            base.RevertAsync(tweakId, ct);
            Outstanding.Remove(tweakId);

            if (DriverAppTweak.TryParse(tweakId, out var profile, out var app) && driver.ReadProfile(profile) is { } existing)
            {
                var left = existing.Applications
                    .Where(a => !string.Equals(a, app, StringComparison.OrdinalIgnoreCase)).ToList();
                driver.Profiles.Remove(existing);
                if (left.Count > 0 || !Creators.Contains(tweakId))
                    driver.Profiles.Add(existing with { Applications = left });
                Creators.Remove(tweakId);
            }

            return Task.FromResult<IReadOnlyList<ChangeResult>>([new ChangeResult(tweakId, Outcome.Reverted, "ok", false)]);
        }

        public override Task<IReadOnlyList<ChangeResult>> ApplyAsync(
            string tweakId, IReadOnlyDictionary<string, string>? options = null, bool dryRun = false,
            TweakTarget? target = null, CancellationToken ct = default)
        {
            base.ApplyAsync(tweakId, options, dryRun, target, ct);
            Outstanding.Add(tweakId);

            if (DriverAppTweak.TryParse(tweakId, out var profile, out var app))
            {
                var existing = driver.ReadProfile(profile);
                if (existing is null)
                {
                    driver.Profiles.Add(new DriverProfile(profile, false, false, false, 0, [app]));
                    driver.Stored[profile] = [];
                    Creators.Add(tweakId);
                }
                else
                {
                    driver.Profiles[driver.Profiles.IndexOf(existing)] =
                        existing with { Applications = [.. existing.Applications, app] };
                }
            }

            return Task.FromResult<IReadOnlyList<ChangeResult>>([new ChangeResult(tweakId, Outcome.Applied, "ok", false)]);
        }
    }

    private static (DriverProfilesViewModel Tab, FakeDriver Driver, DriverBackend Backend) Build(string? unavailable = null)
    {
        Strings.Language = Language.English;
        var driver = new FakeDriver { Unavailable = unavailable };
        var backend = new DriverBackend(driver);
        var tab = new DriverProfilesViewModel(
            () => backend, driver, _ => Task.FromResult(backend.Changes()), refreshRate: () => 144);
        return (tab, driver, backend);
    }

    private static async Task<(DriverProfilesViewModel Tab, FakeDriver Driver, DriverBackend Backend)> Loaded(
        params string[] outstanding)
    {
        var built = Build();
        foreach (var id in outstanding)
            built.Backend.Outstanding.Add(id);
        await built.Tab.LoadAsync(force: false);
        await built.Tab.SettingsLoaded;
        return built;
    }

    private static async Task Open(DriverProfilesViewModel tab, string profile)
    {
        tab.SelectedProfile = tab.Profiles.Single(p => p.Name == profile);
        await tab.SettingsLoaded;
    }

    private static async Task Show(DriverProfilesViewModel tab, DriverSettingsView view)
    {
        tab.SelectedSettingsView = tab.SettingsViews.Single(v => v.View == view);
        await tab.SettingsLoaded;
    }

    // ----------------------------------------------------------------- loading

    [Fact]
    public void Nothing_is_read_from_the_driver_until_the_tab_is_opened()
    {
        var (_, driver, _) = Build();

        Assert.Equal(0, driver.Reads);
    }

    [Fact]
    public async Task Opening_the_tab_lists_every_profile_with_the_global_one_named_as_such()
    {
        var (tab, _, _) = await Loaded();

        Assert.True(tab.IsAvailable);
        Assert.Equal(3, tab.Profiles.Count);
        Assert.Equal("Global (Base Profile)", tab.Profiles[0].DisplayName);
        Assert.Same(tab.Profiles[0], tab.SelectedProfile);
        Assert.Equal("3 profiles", tab.ProfileCountText);
        Assert.Equal(DriverProfiles.BaseProfileName, tab.GlobalProfileName);
    }

    [Fact]
    public void A_global_profile_that_is_not_the_base_profile_is_named_for_what_it_is()
    {
        Strings.Language = Language.English;
        var global = new DriverProfileRow(new DriverProfile("3D App - Default Global Settings", false, true, true, 0, []));
        var baseProfile = new DriverProfileRow(new DriverProfile(DriverProfiles.BaseProfileName, true, false, true, 0, []));

        Assert.Equal("Global (3D App - Default Global Settings)", global.DisplayName);
        Assert.Equal("Base Profile", baseProfile.DisplayName);
    }

    [Fact]
    public async Task A_machine_without_an_nvidia_driver_says_why_and_shows_nothing_else()
    {
        var (tab, driver, _) = Build(unavailable: "no NVIDIA driver is installed (nvapi64.dll was not found)");

        await tab.LoadAsync(force: false);

        Assert.False(tab.IsAvailable);
        Assert.True(tab.IsUnavailable);
        Assert.Contains("nvapi64.dll was not found", tab.UnavailableText);
        Assert.Equal(0, driver.Reads);
    }

    // ---------------------------------------------------------------- profiles

    [Fact]
    public async Task A_profile_can_be_found_by_its_executable()
    {
        var (tab, _, _) = await Loaded();

        tab.ProfileFilter = "cs2.exe";

        Assert.Equal("Counter-strike 2", Assert.Single(tab.Profiles).Name);
    }

    [Fact]
    public async Task A_profile_with_many_programs_names_two_and_counts_the_rest()
    {
        var (tab, _, _) = await Loaded();

        var racer = tab.Profiles.Single(p => p.Name == "Some Racing Game");

        Assert.Equal("racer.exe, racer_dx12.exe and 1 more", racer.AppsText);
    }

    [Fact]
    public async Task The_list_opens_on_the_profiles_that_matter_on_this_PC()
    {
        // The driver ships thousands of profiles for games this PC has never seen. The list
        // shows the global one, the installed games' (by program or by name), and any created
        // or changed; the rest are one tick away, and a search always looks at all of them.
        var (tab, driver, _) = Build();
        driver.Profiles.Add(new DriverProfile("Elden Ring", false, false, true, 4, ["eldenring.exe"]));
        driver.Profiles.Add(new DriverProfile("Hollow Knight: Silksong", false, false, true, 2, ["unrelated.exe"]));
        driver.Profiles.Add(new DriverProfile("Some Old Game", false, false, true, 5, ["old.exe"]));
        tab.Games = () => [("ELDEN RING", [@"D:\Games\ELDEN RING\Game\eldenring.exe"]), ("Hollow Knight Silksong", [])];

        await tab.LoadAsync(force: false);
        await tab.SettingsLoaded;

        Assert.Equal(
            ["Base Profile", "Counter-strike 2", "Elden Ring", "Hollow Knight: Silksong", "Some Racing Game"],
            tab.Profiles.Select(p => p.Name).Order());
        Assert.True(tab.SelectedProfile!.IsGlobal);
        Assert.Equal("Show all 6 profiles", tab.ShowAllProfilesText);

        tab.ProfileFilter = "old";
        Assert.Equal("Some Old Game", Assert.Single(tab.Profiles).Name);

        tab.ProfileFilter = "";
        tab.ShowAllProfiles = true;
        Assert.Equal(6, tab.Profiles.Count);
    }

    // ---------------------------------------------------------------- settings

    [Fact]
    public async Task The_common_settings_are_pinned_first_in_their_own_order_with_a_note()
    {
        var (tab, _, _) = await Loaded();

        var common = tab.Settings.TakeWhile(s => s.IsCommon).Select(s => s.Id).ToList();

        // Every one of them, even those this profile does not store, and in the order chosen.
        Assert.Equal(DriverProfilesViewModel.CommonSettings, common);
        Assert.All(tab.Settings.Where(s => s.IsCommon), s => Assert.False(string.IsNullOrWhiteSpace(s.Note)));
        Assert.Null(tab.Settings.FirstOrDefault(s => !s.IsCommon)?.Note);
    }

    [Fact]
    public async Task Settings_say_where_their_value_comes_from()
    {
        var (tab, _, _) = await Loaded();
        await Open(tab, "Counter-strike 2");

        var predefined = tab.Settings.Single(s => s.Id == Unnamed);
        Assert.Equal("NVIDIA's value for this profile", predefined.SourceText);
        Assert.True(predefined.IsEditable);

        // String settings are shown, because hiding part of a profile would misdescribe it, but
        // they cannot be edited here.
        var text = tab.Settings.Single(s => s.Id == 0x00F00BA4);
        Assert.False(text.IsEditable);
        tab.SelectedSetting = text;
        Assert.False(tab.CanApply);
        Assert.Null(tab.ResetText);
        Assert.Contains("WSTRING", tab.ReadOnlyText);
    }

    [Fact]
    public async Task A_setting_nobody_names_says_so_and_sorts_after_the_named_ones()
    {
        // The base profile on a real driver stores one of these, 0x207514C5. Its id used to be
        // its title, in among the named settings, and read like a setting called "0x207514C5".
        var (tab, driver, _) = await Loaded();
        driver.Stored[DriverProfiles.BaseProfileName].Add(Stored(0x207514C5, "0x207514C5", 0));
        driver.Stored[DriverProfiles.BaseProfileName].Add(Stored(0x00AAAAAA, "Ambient Occlusion", 0));
        await tab.LoadAsync(force: true);

        var unnamed = tab.Settings.Single(s => s.Id == 0x207514C5);
        Assert.True(unnamed.IsUndocumented);
        Assert.Equal("Undocumented setting", unnamed.DisplayName);
        Assert.True(unnamed.ShowsId);
        Assert.Equal(unnamed, tab.Settings[^1]);
        Assert.True(tab.Settings.ToList().IndexOf(tab.Settings.Single(s => s.Id == 0x00AAAAAA))
                    < tab.Settings.ToList().IndexOf(unnamed));

        tab.SelectedSetting = unnamed;
        Assert.StartsWith("Neither the driver nor NVIDIA's SDK names this setting", tab.UndocumentedText);

        tab.SelectedSetting = tab.Settings.Single(s => s.Id == 0x00AAAAAA);
        Assert.Null(tab.UndocumentedText);

        tab.SettingFilter = "undocumented";
        Assert.Equal([0x207514C5u], tab.Settings.Select(s => s.Id));
    }

    [Fact]
    public async Task A_value_that_is_not_nvidias_is_marked_and_says_which_kind_it_is()
    {
        var (tab, _, _) = await Loaded();

        var cache = tab.Settings.Single(s => s.Id == ShaderCache);
        Assert.True(cache.IsChanged);
        Assert.Equal("Not the driver default", cache.ChangedText);

        await Open(tab, "Counter-strike 2");
        var power = tab.Settings.Single(s => s.Id == PowerMode);
        Assert.True(power.IsChanged);
        Assert.Equal("Not NVIDIA's value", power.ChangedText);
    }

    [Fact]
    public async Task Every_setting_adds_the_inherited_ones()
    {
        var (tab, _, _) = await Loaded();
        await Open(tab, "Some Racing Game");
        Assert.All(tab.Settings, s => Assert.True(s.IsCommon));

        await Show(tab, DriverSettingsView.All);

        var power = tab.Settings.Single(s => s.Id == PowerMode);
        Assert.Equal("From the global profile", power.SourceText);
        Assert.False(power.IsStored);

        var limiter = tab.Settings.Single(s => s.Id == FrameRateLimiter);
        Assert.Equal("Driver default", limiter.SourceText);
    }

    [Fact]
    public async Task Not_nvidias_values_shows_only_those()
    {
        var (tab, _, _) = await Loaded();
        await Open(tab, "Counter-strike 2");

        await Show(tab, DriverSettingsView.Changed);

        Assert.Equal([PowerMode], tab.Settings.Select(s => s.Id));
    }

    [Fact]
    public async Task Differs_from_global_compares_with_what_global_would_give()
    {
        var (tab, driver, _) = await Loaded();
        driver.Stored["Counter-strike 2"].Add(Stored(ShaderCache, "Shader Cache", 0));
        await Open(tab, "Counter-strike 2");

        await Show(tab, DriverSettingsView.DiffersFromGlobal);

        // Power: 1 here against 5 globally, so it differs. Shader cache: 0 here and 0 globally,
        // so it does not. The unnamed setting: global stores nothing and it has no known
        // default, so there is nothing to say it is the same.
        var ids = tab.Settings.Select(s => s.Id).ToHashSet();
        Assert.Contains(PowerMode, ids);
        Assert.DoesNotContain(ShaderCache, ids);
    }

    [Fact]
    public async Task Differs_from_global_on_the_global_profile_explains_why_it_is_empty()
    {
        var (tab, _, _) = await Loaded();

        await Show(tab, DriverSettingsView.DiffersFromGlobal);

        Assert.Empty(tab.Settings);
        Assert.True(tab.HasNoSettings);
        Assert.Equal("This is the global profile, so there is nothing to compare it with.", tab.EmptyText);
    }

    // ------------------------------------------------------------------ editor

    [Fact]
    public async Task Applying_sends_the_profile_the_setting_and_the_value_through_the_backend()
    {
        var (tab, _, backend) = await Loaded();
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);

        tab.SelectedOption = tab.ValueOptions.Single(o => o.Value == 1);
        Assert.Equal("Prefer max (1)", tab.SelectedOption.Label);
        await tab.ApplyCommand.ExecuteAsync(null);

        var (id, options) = Assert.Single(backend.Applies);
        Assert.Equal("nvidia:Base Profile:1057EB71", id);
        Assert.Equal("0x00000001", options![DriverSettingTweak.ValueOption]);
        Assert.Equal("Power management mode is now Prefer max (1).", tab.Notice);
    }

    [Fact]
    public async Task The_picker_marks_the_default_and_starts_on_the_value_in_force()
    {
        var (tab, _, _) = await Loaded();

        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);

        Assert.Equal(5u, tab.SelectedOption!.Value);
        Assert.EndsWith("· default", tab.SelectedOption.Label);
        Assert.Equal([0u, 1, 2, 3, 4, 5], tab.ValueOptions.Select(o => o.Value));
    }

    [Fact]
    public async Task A_typed_value_wins_over_the_picker_and_a_bad_one_is_refused()
    {
        var (tab, _, backend) = await Loaded();
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == ShaderCache);

        tab.CustomValue = "ten";
        await tab.ApplyCommand.ExecuteAsync(null);
        Assert.Empty(backend.Applies);
        Assert.Contains("\"ten\" is not a value", tab.Error);

        tab.CustomValue = "0x2710";
        await tab.ApplyCommand.ExecuteAsync(null);
        Assert.Equal("0x00002710", Assert.Single(backend.Applies).Options![DriverSettingTweak.ValueOption]);
    }

    [Fact]
    public async Task A_number_outside_the_documented_range_is_refused_before_anything_is_sent()
    {
        var (tab, _, backend) = await Loaded();
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == FrameRateLimiter);
        Assert.Equal("Takes a number from 0 to 1023.", tab.RangeText);

        tab.CustomValue = "2000";
        await tab.ApplyCommand.ExecuteAsync(null);

        Assert.Empty(backend.Applies);
        Assert.Equal("2000 is outside the range NVIDIA documents for this setting (0 to 1023).", tab.Error);

        tab.CustomValue = "141";
        await tab.ApplyCommand.ExecuteAsync(null);
        Assert.Equal("0x0000008D", Assert.Single(backend.Applies).Options![DriverSettingTweak.ValueOption]);
    }

    [Fact]
    public async Task Undo_is_offered_only_for_what_nostos_changed_and_goes_through_revert()
    {
        var (tab, _, backend) = await Loaded(DriverSettingTweak.IdFor(DriverProfiles.BaseProfileName, PowerMode));

        var cache = tab.Settings.Single(s => s.Id == ShaderCache);
        tab.SelectedSetting = cache;
        Assert.False(cache.IsChangedByNostos);
        Assert.False(tab.CanUndo);

        var power = tab.Settings.Single(s => s.Id == PowerMode);
        tab.SelectedSetting = power;
        Assert.True(power.IsChangedByNostos);
        Assert.True(tab.CanUndo);

        await tab.UndoCommand.ExecuteAsync(null);

        Assert.Equal(["nvidia:Base Profile:1057EB71"], backend.Reverted);
    }

    [Fact]
    public async Task Reset_says_what_it_will_do_and_asks_for_nvidias_state()
    {
        var (tab, _, backend) = await Loaded();

        // Base profile, no predefined value: back to the driver default.
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == ShaderCache);
        Assert.Equal("Reset to driver default", tab.ResetText);

        await Open(tab, "Counter-strike 2");

        // A predefined value exists: NVIDIA's value for this profile.
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);
        Assert.Equal("Reset to NVIDIA's value", tab.ResetText);

        // Already NVIDIA's: nothing to reset.
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == Unnamed);
        Assert.Null(tab.ResetText);
        Assert.False(tab.CanReset);

        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);
        await tab.ResetCommand.ExecuteAsync(null);

        var (id, options) = Assert.Single(backend.Applies);
        Assert.Equal("nvidia:Counter-strike 2:1057EB71", id);
        Assert.Equal(DriverSettingTweak.ResetValue, options![DriverSettingTweak.ValueOption]);
    }

    [Fact]
    public async Task Reset_is_not_offered_for_a_base_profile_value_nobody_has_shown_to_be_changed()
    {
        // The driver calls every base-profile value user-set. Offering to reset one that matches
        // its default, or one nobody documents, would delete a value NVIDIA put there.
        var (tab, driver, backend) = await Loaded();
        driver.Stored[DriverProfiles.BaseProfileName].Add(Stored(0x207514C5, "0x207514C5", 0));
        await tab.LoadAsync(force: true);

        tab.SelectedSetting = tab.Settings.Single(s => s.Id == 0x207514C5);
        Assert.Null(tab.ResetText);
        Assert.False(tab.CanReset);

        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);
        Assert.Null(tab.ResetText);

        await tab.ResetCommand.ExecuteAsync(null);
        Assert.Empty(backend.Applies);
    }

    [Fact]
    public async Task Reset_on_a_game_profile_without_nvidias_value_removes_it_so_it_inherits()
    {
        var (tab, driver, _) = await Loaded();
        driver.Stored["Some Racing Game"].Add(Stored(PowerMode, "Power management mode", 1, changed: true));
        await Open(tab, "Some Racing Game");

        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);

        Assert.Equal("Remove from this profile", tab.ResetText);
    }

    [Fact]
    public async Task A_refused_change_is_shown_as_an_error_not_a_success()
    {
        var driver = new FakeDriver();
        var backend = new RefusingBackend();
        var tab = new DriverProfilesViewModel(() => backend, driver, _ => Task.FromResult<IReadOnlyCollection<OutstandingChange>>([]));
        await tab.LoadAsync(false);
        await tab.SettingsLoaded;
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);
        tab.CustomValue = "1";

        await tab.ApplyCommand.ExecuteAsync(null);

        Assert.Equal("apply failed and was rolled back: SaveSettings failed", tab.Error);
        Assert.Null(tab.Notice);
    }

    // ---------------------------------------------------------------- programs

    [Fact]
    public async Task Creating_a_profile_sends_one_change_that_creates_it_and_then_opens_it()
    {
        var (tab, _, backend) = await Loaded();
        await tab.StartNewProfileCommand.ExecuteAsync(null);
        Assert.True(tab.IsCreatingProfile);

        tab.NewProfileName = "My Game";
        tab.NewProfileApp = "mygame.exe";
        await tab.CreateProfileCommand.ExecuteAsync(null);

        var (id, options) = Assert.Single(backend.Applies);
        Assert.Equal("nvidia-app:My Game|mygame.exe", id);
        Assert.Equal("true", options![DriverAppTweak.CreateOption]);

        Assert.Null(tab.Error);
        Assert.False(tab.IsCreatingProfile);
        Assert.Equal("My Game", tab.SelectedProfile!.Name);
        Assert.Equal(["mygame.exe"], tab.NostosApps);
        Assert.Equal("Created the profile My Game for mygame.exe.", tab.Notice);
    }

    [Theory]
    [InlineData("My Game", "C:\\Games\\mygame.exe", "Enter the file name only, such as mygame.exe, without a folder.")]
    [InlineData("My Game", "mygame", "The program's name has to end in .exe.")]
    [InlineData("", "mygame.exe", "Enter a name for the profile.")]
    [InlineData("Counter-strike 2", "mygame.exe", "A profile called Counter-strike 2 already exists. Pick it in the list and add the program there.")]
    [InlineData("My Game", "CS2.EXE", "CS2.EXE already belongs to the profile Counter-strike 2. A program can only be in one profile, so change that profile's settings instead.")]
    public async Task A_new_profile_that_cannot_be_made_is_refused_with_the_reason(string name, string app, string reason)
    {
        var (tab, _, backend) = await Loaded();
        tab.NewProfileName = name;
        tab.NewProfileApp = app;

        await tab.CreateProfileCommand.ExecuteAsync(null);

        Assert.Empty(backend.Applies);
        Assert.Equal(reason, tab.Error);
    }

    [Fact]
    public async Task A_program_is_added_to_the_open_profile_without_creating_anything()
    {
        var (tab, _, backend) = await Loaded();
        await Open(tab, "Some Racing Game");

        tab.AddAppName = "racer_vk.exe";
        await tab.AddAppCommand.ExecuteAsync(null);

        var (id, options) = Assert.Single(backend.Applies);
        Assert.Equal("nvidia-app:Some Racing Game|racer_vk.exe", id);
        Assert.False(options!.ContainsKey(DriverAppTweak.CreateOption));
        Assert.Equal("", tab.AddAppName);
        Assert.Contains("racer_vk.exe", tab.SelectedProfile!.Applications);
        Assert.Equal(["racer_vk.exe"], tab.NostosApps);
    }

    [Fact]
    public async Task Programs_cannot_be_attached_to_the_global_profile()
    {
        var (tab, _, backend) = await Loaded();
        Assert.True(tab.SelectedProfile!.IsGlobal);
        Assert.False(tab.CanAttachPrograms);
        Assert.False(tab.AddAppCommand.CanExecute(null));

        tab.AddAppName = "mygame.exe";
        await tab.AddAppCommand.ExecuteAsync(null);
        Assert.Empty(backend.Applies);

        await Open(tab, "Some Racing Game");
        Assert.True(tab.CanAttachPrograms);
    }

    [Fact]
    public async Task Adding_a_program_that_is_already_there_says_so_and_sends_nothing()
    {
        var (tab, _, backend) = await Loaded();
        await Open(tab, "Counter-strike 2");

        tab.AddAppName = "cs2.exe";
        await tab.AddAppCommand.ExecuteAsync(null);

        Assert.Empty(backend.Applies);
        Assert.Null(tab.Error);
        Assert.Equal("Nothing to do: that is already the case.", tab.Notice);
    }

    [Fact]
    public async Task Only_programs_nostos_attached_can_be_taken_off_and_that_goes_through_revert()
    {
        var (tab, _, backend) = await Loaded(DriverAppTweak.IdFor("Some Racing Game", "racer.exe"));
        await Open(tab, "Some Racing Game");

        // Three programs on the profile; one of them Nostos put there.
        Assert.Equal(["racer.exe"], tab.NostosApps);

        await tab.RemoveAppCommand.ExecuteAsync("racer.exe");

        Assert.Equal(["nvidia-app:Some Racing Game|racer.exe"], backend.Reverted);
    }

    [Fact]
    public async Task Undoing_the_program_that_created_a_profile_undoes_the_others_first_so_the_profile_goes()
    {
        var (tab, driver, backend) = await Loaded();
        tab.NewProfileName = "My Game";
        tab.NewProfileApp = "mygame.exe";
        await tab.CreateProfileCommand.ExecuteAsync(null);
        tab.AddAppName = "mygame_dx12.exe";
        await tab.AddAppCommand.ExecuteAsync(null);
        Assert.Equal(2, tab.NostosApps.Count);

        await tab.RemoveAppCommand.ExecuteAsync("mygame.exe");

        // The other one first, then the creator, which leaves the profile empty and so removes it.
        Assert.Equal(
            ["nvidia-app:My Game|mygame_dx12.exe", "nvidia-app:My Game|mygame.exe"],
            backend.Reverted);
        Assert.Null(driver.ReadProfile("My Game"));
        Assert.DoesNotContain(tab.Profiles, p => p.Name == "My Game");
        Assert.Null(tab.Error);
    }

    [Fact]
    public async Task Undoing_a_program_that_did_not_create_the_profile_takes_only_that_one_off()
    {
        var (tab, driver, backend) = await Loaded();
        tab.NewProfileName = "My Game";
        tab.NewProfileApp = "mygame.exe";
        await tab.CreateProfileCommand.ExecuteAsync(null);
        tab.AddAppName = "mygame_dx12.exe";
        await tab.AddAppCommand.ExecuteAsync(null);

        await tab.RemoveAppCommand.ExecuteAsync("mygame_dx12.exe");

        Assert.Equal(["nvidia-app:My Game|mygame_dx12.exe"], backend.Reverted);
        Assert.Equal(["mygame.exe"], driver.ReadProfile("My Game")!.Applications);
        Assert.Equal(["mygame.exe"], tab.NostosApps);
    }

    // ------------------------------------------------------------------ window

    [Fact]
    public async Task The_window_counts_nvidia_changes_so_revert_everything_is_offered_for_them()
    {
        // Driver changes are not in the catalog, so the window's status read cannot see them.
        // Without counting them from the journal, a machine whose only changes were NVIDIA ones
        // showed "0 changes" and a disabled Revert everything.
        var driver = new FakeDriver();
        var backend = new DriverBackend(driver);
        backend.Outstanding.Add(DriverSettingTweak.IdFor(DriverProfiles.BaseProfileName, PowerMode));
        backend.Outstanding.Add(DriverAppTweak.IdFor("My Game", "mygame.exe"));
        var tab = new DriverProfilesViewModel(() => backend, driver, _ => Task.FromResult(backend.Changes()));
        var window = new MainWindowViewModel(backend, nvidia: tab);

        await window.InitialiseAsync();

        Assert.Equal(2, window.OutstandingCount);
        Assert.True(window.RevertAllCommand.CanExecute(null));
    }

    [Fact]
    public async Task A_change_on_the_nvidia_tab_reaches_the_windows_count_and_history()
    {
        var driver = new FakeDriver();
        var backend = new DriverBackend(driver);
        var tab = new DriverProfilesViewModel(() => backend, driver, _ => Task.FromResult(backend.Changes()));
        var window = new MainWindowViewModel(backend, nvidia: tab);
        await window.InitialiseAsync();
        Assert.Equal(0, window.OutstandingCount);
        backend.JournalLines.Add(new JournalLine(
            DateTimeOffset.UtcNow, "nvidia:Base Profile:1057EB71", "ApplyCommitted", "gui", "Power management mode = Prefer max (1)", null));

        await tab.LoadAsync(force: false);
        await tab.SettingsLoaded;
        tab.SelectedSetting = tab.Settings.Single(s => s.Id == PowerMode);
        tab.CustomValue = "1";
        await tab.ApplyCommand.ExecuteAsync(null);

        Assert.Equal(1, window.OutstandingCount);
        var entry = Assert.Single(window.Journal);
        Assert.Equal("NVIDIA: Power management mode (Base Profile)", entry.TweakTitle);
    }

    [Fact]
    public async Task Revert_everything_refreshes_an_open_nvidia_tab()
    {
        var driver = new FakeDriver();
        var backend = new DriverBackend(driver);
        backend.Outstanding.Add(DriverSettingTweak.IdFor(DriverProfiles.BaseProfileName, PowerMode));
        var tab = new DriverProfilesViewModel(() => backend, driver, _ => Task.FromResult(backend.Changes()));
        var window = new MainWindowViewModel(backend, nvidia: tab);
        await window.InitialiseAsync();
        await tab.LoadAsync(force: false);
        await tab.SettingsLoaded;
        Assert.True(tab.Settings.Single(s => s.Id == PowerMode).IsChangedByNostos);
        var reads = driver.Reads;

        // What the backend's revert-all would have done to the journal.
        backend.Outstanding.Clear();
        await window.RevertEverythingAsync();

        Assert.True(driver.Reads > reads);
        Assert.False(tab.Settings.Single(s => s.Id == PowerMode).IsChangedByNostos);
    }

    // --------------------------------------------------------------- suggested

    private static async Task<DriverSuggestionRow> Suggest(DriverProfilesViewModel tab, string profile, string key)
    {
        await Open(tab, profile);
        tab.ShowSuggestions = true;
        await tab.SuggestionsLoaded;
        return tab.Suggestions.Single(s => s.Key == key);
    }

    [Fact]
    public async Task Suggested_lists_the_three_changes_with_their_ratings_and_where_each_stands()
    {
        var (tab, _, _) = await Loaded();
        Assert.True(tab.ShowSuggestions);   // what most people came for, so it opens first

        await Suggest(tab, "Some Racing Game", "lowlatency");

        Assert.False(tab.ShowSettings);
        Assert.Equal(["lowlatency", "gsync", "power"], tab.Suggestions.Select(s => s.Key));
        Assert.Equal(["measured", "measured", "plausible"], tab.Suggestions.Select(s => s.EvidenceText));

        // Nothing stored on this profile: pre-rendered frames and power are at their defaults,
        // and G-SYNC is already allowed by default -- one part of three.
        Assert.Equal(SuggestionState.Off, tab.Suggestions[0].State);
        Assert.Equal(SuggestionState.Partly, tab.Suggestions[1].State);
        Assert.Equal(SuggestionState.Off, tab.Suggestions[2].State);
        Assert.All(tab.Suggestions, s => Assert.False(string.IsNullOrWhiteSpace(s.When)));
    }

    [Fact]
    public async Task The_frame_cap_is_prefilled_three_below_the_refresh_rate()
    {
        var (tab, _, _) = await Loaded();

        var gsync = await Suggest(tab, "Some Racing Game", "gsync");

        Assert.True(gsync.TakesFrameCap);
        Assert.Equal("141", gsync.FrameCap);
        Assert.Contains("144 Hz", gsync.FrameCapHint);
    }

    [Fact]
    public async Task Low_latency_writes_one_frame_of_queue_to_the_open_profile()
    {
        var (tab, _, backend) = await Loaded();
        var row = await Suggest(tab, "Some Racing Game", "lowlatency");

        await tab.ApplySuggestionCommand.ExecuteAsync(row);

        var (id, options) = Assert.Single(backend.Applies);
        Assert.Equal("nvidia:Some Racing Game:007BA09E", id);
        Assert.Equal("0x00000001", options![DriverSettingTweak.ValueOption]);
        Assert.Equal("Low Latency Mode: On: applied to Some Racing Game.", tab.Notice);
    }

    [Fact]
    public async Task The_gsync_recipe_writes_what_is_missing_and_leaves_what_is_already_so()
    {
        var (tab, _, backend) = await Loaded();
        var row = await Suggest(tab, "Some Racing Game", "gsync");

        await tab.ApplySuggestionCommand.ExecuteAsync(row);

        // V-Sync on and the cap; G-SYNC is already allowed by default, and writing a copy of a
        // default would turn a profile NVIDIA ships into one with changes, for nothing.
        Assert.Equal(
            ["nvidia:Some Racing Game:00A879CF", "nvidia:Some Racing Game:10835002"],
            backend.Applies.Select(a => a.TweakId));
        Assert.Equal("0x47814940", backend.Applies[0].Options![DriverSettingTweak.ValueOption]);
        Assert.Equal("0x0000008D", backend.Applies[1].Options![DriverSettingTweak.ValueOption]);
    }

    [Theory]
    [InlineData("150", "A cap of 150 is not below this display's 144 Hz, so it would not keep G-SYNC in range. Blur Busters recommends 141.")]
    [InlineData("144", "A cap of 144 is not below this display's 144 Hz, so it would not keep G-SYNC in range. Blur Busters recommends 141.")]
    [InlineData("fast", "The frame cap has to be a whole number from 1 to 1023.")]
    [InlineData("0", "The frame cap has to be a whole number from 1 to 1023.")]
    [InlineData("", "The frame cap has to be a whole number from 1 to 1023.")]
    public async Task A_cap_that_would_not_keep_gsync_in_range_is_refused(string cap, string reason)
    {
        var (tab, _, backend) = await Loaded();
        var row = await Suggest(tab, "Some Racing Game", "gsync");
        row.FrameCap = cap;

        await tab.ApplySuggestionCommand.ExecuteAsync(row);

        Assert.Empty(backend.Applies);
        Assert.Equal(reason, tab.Error);
    }

    [Fact]
    public async Task Prefer_maximum_performance_warns_on_the_global_profile_only()
    {
        var (tab, _, _) = await Loaded();

        var onGlobal = await Suggest(tab, DriverProfiles.BaseProfileName, "power");
        Assert.True(onGlobal.HasGlobalWarning);

        var onGame = await Suggest(tab, "Some Racing Game", "power");
        Assert.False(onGame.HasGlobalWarning);

        // Only the power suggestion carries the warning.
        await Suggest(tab, DriverProfiles.BaseProfileName, "power");
        Assert.False(tab.Suggestions.Single(s => s.Key == "lowlatency").HasGlobalWarning);
    }

    [Fact]
    public async Task A_suggestion_already_in_force_says_so_and_writes_nothing()
    {
        var (tab, driver, backend) = await Loaded();
        driver.Stored["Some Racing Game"].Add(Stored(DriverSuggestion.PreRenderedFrames, "Maximum pre-rendered frames", 1));

        var row = await Suggest(tab, "Some Racing Game", "lowlatency");
        Assert.Equal(SuggestionState.InForce, row.State);
        Assert.True(row.IsInForce);

        await tab.ApplySuggestionCommand.ExecuteAsync(row);

        Assert.Empty(backend.Applies);
        Assert.Equal("Nothing to do: that is already the case.", tab.Notice);
    }

    [Fact]
    public async Task Undo_puts_back_only_what_nostos_changed_for_that_suggestion()
    {
        var vsync = DriverSettingTweak.IdFor("Some Racing Game", DriverSuggestion.VerticalSync);
        var (tab, _, backend) = await Loaded(vsync);

        var row = await Suggest(tab, "Some Racing Game", "gsync");
        Assert.True(row.IsChangedByNostos);
        Assert.False(tab.Suggestions.Single(s => s.Key == "power").IsChangedByNostos);

        await tab.UndoSuggestionCommand.ExecuteAsync(row);

        Assert.Equal([vsync], backend.Reverted);
    }

    [Fact]
    public async Task Undo_with_nothing_of_nostos_to_put_back_says_so()
    {
        var (tab, _, backend) = await Loaded();
        var row = await Suggest(tab, "Some Racing Game", "power");

        await tab.UndoSuggestionCommand.ExecuteAsync(row);

        Assert.Empty(backend.Reverted);
        Assert.Equal("Nostos has not changed any of these settings on this profile.", tab.Notice);
    }

    [Fact]
    public async Task Without_a_known_refresh_rate_the_cap_is_left_for_the_person_to_fill()
    {
        Strings.Language = Language.English;
        var driver = new FakeDriver();
        var backend = new DriverBackend(driver);
        var tab = new DriverProfilesViewModel(
            () => backend, driver, _ => Task.FromResult(backend.Changes()), refreshRate: () => null);
        await tab.LoadAsync(false);
        await tab.SettingsLoaded;

        var row = await Suggest(tab, "Some Racing Game", "gsync");

        Assert.Equal("", row.FrameCap);
        Assert.Equal("FPS, at least 3 below the display's refresh rate.", row.FrameCapHint);

        // With no refresh rate to compare against, any valid cap is taken.
        row.FrameCap = "117";
        await tab.ApplySuggestionCommand.ExecuteAsync(row);
        Assert.Contains(backend.Applies, a => a.Options![DriverSettingTweak.ValueOption] == "0x00000075");
    }

    // ---------------------------------------------------------------- language

    [Fact]
    public async Task A_language_switch_rewords_the_tab_without_reading_the_profiles_again()
    {
        var (tab, driver, _) = await Loaded();
        var reads = driver.Reads;
        try
        {
            Strings.Language = Language.German;
            tab.RefreshText();
            await tab.SettingsLoaded;

            Assert.Equal("Alle Einstellungen", tab.SettingsViews.Single(v => v.View == DriverSettingsView.All).Label);
            Assert.Equal(DriverSettingsView.Stored, tab.SettingsView);
            Assert.Equal("Global (Basisprofil)", tab.Profiles[0].DisplayName);
            Assert.Equal("Treiberstandard", tab.Settings.Single(s => s.Id == FrameRateLimiter).SourceText);
            Assert.Equal(reads, driver.Reads);
        }
        finally
        {
            Strings.Language = Language.English;
        }
    }

    private sealed class RefusingBackend : FakeBackend
    {
        public override Task<IReadOnlyList<ChangeResult>> ApplyAsync(
            string tweakId, IReadOnlyDictionary<string, string>? options = null, bool dryRun = false,
            TweakTarget? target = null, CancellationToken ct = default)
            => Task.FromResult<IReadOnlyList<ChangeResult>>(
                [new ChangeResult(tweakId, Outcome.RolledBack, "apply failed and was rolled back: SaveSettings failed", false)]);
    }
}
