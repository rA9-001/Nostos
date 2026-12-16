using Microsoft.Win32;
using Nostos.Core.Abstractions;
using Nostos.Tweaks;
using Nostos.Tweaks.Native;
using Nostos.Win32.Games;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// Per-game graphics settings: the shared strings Windows keeps them in, the change that sets
/// one and puts it back, and finding the games and the program that is the game.
///
/// The registry half runs against a key of its own under HKCU\Software\Nostos.Tests, never
/// against the real settings, and the folders are built for the test.
/// </summary>
public sealed class GameSettingsTests : IDisposable
{
    private readonly string _key = $@"Software\Nostos.Tests\{Guid.NewGuid():n}";
    private readonly string _folder = Path.Combine(AppContext.BaseDirectory, "game-tests", Guid.NewGuid().ToString("n"));
    private readonly GameGraphicsStore _store;
    private readonly string _exe;

    public GameSettingsTests()
    {
        _store = new GameGraphicsStore(Registry.CurrentUser, _key + @"\Gpu", _key + @"\Layers");
        Directory.CreateDirectory(_folder);
        _exe = Path.Combine(_folder, "game.exe");
        File.WriteAllBytes(_exe, new byte[16]);
    }

    public void Dispose()
    {
        Registry.CurrentUser.DeleteSubKeyTree(_key, throwOnMissingSubKey: false);
        try
        {
            Directory.Delete(_folder, recursive: true);
        }
        catch (IOException)
        {
        }
    }

    private static TweakContext With(string? value) => value is null
        ? TweakContext.Default
        : TweakContext.Default.With(new Dictionary<string, string> { [GameSettingTweak.ValueOption] = value });

    // ------------------------------------------------------------------ the two string formats

    [Theory]
    [InlineData(null, "GpuPreference", "2", "GpuPreference=2;")]
    [InlineData("GpuPreference=1;", "GpuPreference", "2", "GpuPreference=2;")]
    [InlineData("GpuPreference=2;SwapEffectUpgradeEnable=1;", "GpuPreference", null, "SwapEffectUpgradeEnable=1;")]
    [InlineData("GpuPreference=2;", "SwapEffectUpgradeEnable", "0", "GpuPreference=2;SwapEffectUpgradeEnable=0;")]
    [InlineData("GpuPreference=2;", "GpuPreference", null, null)]
    public void One_field_changes_and_the_others_are_kept(string? before, string field, string? value, string? after)
    {
        Assert.Equal(after, GameGraphicsStore.SetField(before, field, value));
    }

    [Fact]
    public void A_compatibility_flag_is_added_and_removed_without_touching_the_others()
    {
        const string flag = GameGraphicsStore.FullscreenFlag;

        Assert.Equal($"~ {flag}", GameGraphicsStore.AddFlag(null, flag));
        Assert.Equal($"~ HIGHDPIAWARE {flag}", GameGraphicsStore.AddFlag("~ HIGHDPIAWARE", flag));
        Assert.Equal("~ HIGHDPIAWARE", GameGraphicsStore.RemoveFlag($"~ {flag} HIGHDPIAWARE", flag));
        Assert.Null(GameGraphicsStore.RemoveFlag($"~ {flag}", flag));
        Assert.True(GameGraphicsStore.HasFlag($"~ {flag.ToLowerInvariant()}", flag));
    }

    [Fact]
    public void The_store_writes_one_field_and_removes_the_value_when_nothing_is_left()
    {
        _store.Write(GameSetting.GpuPreference, _exe, "2");
        _store.Write(GameSetting.WindowedOptimizations, _exe, "1");
        Assert.Equal("2", _store.Read(GameSetting.GpuPreference, _exe));
        Assert.Equal("1", _store.Read(GameSetting.WindowedOptimizations, _exe));

        _store.Write(GameSetting.GpuPreference, _exe, null);
        Assert.Null(_store.Read(GameSetting.GpuPreference, _exe));
        Assert.Equal("1", _store.Read(GameSetting.WindowedOptimizations, _exe));

        _store.Write(GameSetting.WindowedOptimizations, _exe, null);
        using var key = Registry.CurrentUser.OpenSubKey(_key + @"\Gpu");
        Assert.Null(key?.GetValue(_exe));
    }

    // ------------------------------------------------------------------ the change

    [Fact]
    public void An_id_names_the_setting_and_the_program_and_round_trips()
    {
        var id = GameSettingTweak.IdFor(GameSetting.FullscreenOptimizationsOff, @"C:\Games\My: Game\game.exe");

        Assert.True(GameSettingTweak.TryParse(id, out var setting, out var exe));
        Assert.Equal(GameSetting.FullscreenOptimizationsOff, setting);
        Assert.Equal(@"C:\Games\My: Game\game.exe", exe);
        Assert.Equal("Game: fullscreen optimizations for game.exe", GameChanges.TitleFor(id));

        Assert.False(GameSettingTweak.TryParse("game:gpu:game.exe", out _, out _));          // not a full path
        Assert.False(GameSettingTweak.TryParse(@"game:gpu:C:\Games\notes.txt", out _, out _)); // not a program
        Assert.False(GameSettingTweak.TryParse(@"game:colour:C:\Games\game.exe", out _, out _));
    }

    [Fact]
    public void The_catalog_resolves_a_game_setting_and_the_service_leaves_it_alone()
    {
        var id = GameSettingTweak.IdFor(GameSetting.GpuPreference, _exe);

        var tweak = CatalogFactory.CreateRegistry().Find(id);

        Assert.NotNull(tweak);
        Assert.Equal(TweakScope.User, tweak.Metadata.Scope);
        Assert.False(tweak.Metadata.RequiresElevation);
        Assert.True(AppMadeChanges.Owns(id));
        Assert.DoesNotContain(CatalogFactory.CreateAll(), t => t.Metadata.Id == id);
    }

    [Fact]
    public async Task Setting_a_value_and_undoing_it_puts_back_exactly_what_was_there()
    {
        // Something else set windowed optimizations, and power saving, before Nostos.
        _store.Write(GameSetting.WindowedOptimizations, _exe, "0");
        _store.Write(GameSetting.GpuPreference, _exe, "1");
        var tweak = GameSettingTweak.TryCreate(GameSettingTweak.IdFor(GameSetting.GpuPreference, _exe), _store)!;

        var snapshot = await tweak.CaptureAsync(With("2"));
        await tweak.ApplyAsync(With("2"));

        Assert.True(await tweak.VerifyAsync(With("2")));
        Assert.Equal("2", _store.Read(GameSetting.GpuPreference, _exe));
        Assert.Equal("0", _store.Read(GameSetting.WindowedOptimizations, _exe));

        await tweak.RevertAsync(snapshot, TweakContext.Default);

        Assert.Equal("1", _store.Read(GameSetting.GpuPreference, _exe));
        Assert.Equal("0", _store.Read(GameSetting.WindowedOptimizations, _exe));
    }

    [Fact]
    public async Task Undoing_a_setting_that_was_never_there_takes_it_off_again()
    {
        var tweak = GameSettingTweak.TryCreate(GameSettingTweak.IdFor(GameSetting.FullscreenOptimizationsOff, _exe), _store)!;

        var snapshot = await tweak.CaptureAsync(With("1"));
        await tweak.ApplyAsync(With("1"));
        Assert.Equal("1", _store.Read(GameSetting.FullscreenOptimizationsOff, _exe));

        await tweak.RevertAsync(snapshot, TweakContext.Default);

        Assert.Null(_store.Read(GameSetting.FullscreenOptimizationsOff, _exe));
        using var key = Registry.CurrentUser.OpenSubKey(_key + @"\Layers");
        Assert.Null(key?.GetValue(_exe));
    }

    [Fact]
    public async Task Default_takes_the_setting_off_so_Windows_decides()
    {
        _store.Write(GameSetting.GpuPreference, _exe, "2");
        var tweak = GameSettingTweak.TryCreate(GameSettingTweak.IdFor(GameSetting.GpuPreference, _exe), _store)!;

        await tweak.ApplyAsync(With(GameSettingTweak.DefaultValue));

        Assert.Null(_store.Read(GameSetting.GpuPreference, _exe));
        Assert.True(await tweak.VerifyAsync(With(GameSettingTweak.DefaultValue)));
    }

    [Fact]
    public async Task A_value_the_setting_does_not_take_or_a_program_that_is_gone_is_refused_before_anything_is_written()
    {
        var gpu = GameSettingTweak.TryCreate(GameSettingTweak.IdFor(GameSetting.GpuPreference, _exe), _store)!;
        Assert.False((await gpu.CheckApplicabilityAsync(With("7"))).IsApplicable);
        Assert.True((await gpu.CheckApplicabilityAsync(With("2"))).IsApplicable);

        var gone = GameSettingTweak.TryCreate(
            GameSettingTweak.IdFor(GameSetting.GpuPreference, Path.Combine(_folder, "uninstalled.exe")), _store)!;
        Assert.False((await gone.CheckApplicabilityAsync(With("2"))).IsApplicable);

        // A status read carries no value and is not refused.
        Assert.True((await gone.CheckApplicabilityAsync(TweakContext.Default)).IsApplicable);
    }

    // ------------------------------------------------------------------ finding the games

    [Fact]
    public void A_steam_manifest_is_read_and_its_tools_are_not_games()
    {
        var steamapps = Path.Combine(_folder, "steamapps");
        Directory.CreateDirectory(Path.Combine(steamapps, "common", "Ready Or Not"));

        var fields = InstalledGames.ParseAcf("""
            "AppState"
            {
                "appid"		"1144200"
                "name"		"Ready or Not"
                "installdir"		"Ready Or Not"
                "SizeOnDisk"		"52446420992"
                "InstalledDepots" { "1144201" { "manifest" "1" "size" "1" } }
            }
            """);

        var game = InstalledGames.SteamGame(fields, steamapps);

        Assert.NotNull(game);
        Assert.Equal("steam:1144200", game.Id);
        Assert.Equal("Ready or Not", game.Name);
        Assert.Equal(52446420992, game.SizeBytes);

        var tool = new Dictionary<string, string> { ["appid"] = "228980", ["name"] = "Steamworks Common Redistributables", ["installdir"] = "Ready Or Not" };
        Assert.Null(InstalledGames.SteamGame(tool, steamapps));

        // Installs like a game and is a tool for other games.
        tool["appid"] = "993090";
        tool["name"] = "Lossless Scaling";
        Assert.Null(InstalledGames.SteamGame(tool, steamapps));
    }

    [Fact]
    public void An_epic_manifest_gives_a_game_and_an_engine_or_an_unfinished_install_does_not()
    {
        var folder = _folder.Replace(@"\", @"\\", StringComparison.Ordinal);

        var game = InstalledGames.EpicGame($$"""{"DisplayName":"Fortnite","AppName":"Fortnite","InstallLocation":"{{folder}}","LaunchExecutable":"game.exe","InstallSize":1000,"AppCategories":["public","games","applications"]}""");
        Assert.NotNull(game);
        Assert.Equal(_exe, game.Executable);

        Assert.Null(InstalledGames.EpicGame($$"""{"DisplayName":"Unreal Engine","InstallLocation":"{{folder}}","AppCategories":["engines"]}"""));
        Assert.Null(InstalledGames.EpicGame($$"""{"DisplayName":"Fortnite","InstallLocation":"{{folder}}","bIsIncompleteInstall":true}"""));
        Assert.Null(InstalledGames.EpicGame("not json"));
    }

    private string Program(string relative, int megabytes)
    {
        var path = Path.Combine(_folder, relative);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        using var file = File.Create(path);
        file.SetLength(megabytes * 1024L * 1024);
        return path;
    }

    [Fact]
    public void An_unreal_engine_games_shipping_build_wins_over_the_bootstrap_at_the_top()
    {
        Program("ReadyOrNot.exe", 3);
        var shipping = Program(@"ReadyOrNot\Binaries\Win64\ReadyOrNotSteam-Win64-Shipping.exe", 147);
        Program("EpicOnlineServicesInstaller.exe", 290);
        Program(@"Engine\Extras\Redist\en-us\UEPrereqSetup_x64.exe", 48);

        var candidates = InstalledGames.Candidates(_folder, "Ready or Not");
        var game = new InstalledGame("steam:1", "Ready or Not", "Steam", _folder, Path.Combine(_folder, "ReadyOrNot.exe"), 0);

        Assert.Equal(shipping, candidates[0].Path);
        Assert.Equal(shipping, InstalledGames.BestExecutable(game, candidates));
    }

    [Fact]
    public void Installers_and_crash_reporters_sink_and_the_game_named_after_its_folder_rises()
    {
        var uninstaller = Program("unins000.exe", 80);
        var crash = Program("UnityCrashHandler64.exe", 2);
        var game = Program("BloonsTD6.exe", 1);

        var candidates = InstalledGames.Candidates(_folder, "Bloons TD 6");

        Assert.Equal(game, candidates[0].Path);
        Assert.Equal([crash, uninstaller], candidates.TakeLast(2).Select(c => c.Path).Order());
    }

    [Fact]
    public void The_launchers_own_program_is_used_when_there_is_no_shipping_build()
    {
        Program("bigger.exe", 50);
        var named = Program("Game.exe", 10);
        var game = new InstalledGame("gog:1", "Something Else", "GOG", _folder, named, 0);

        Assert.Equal(named, InstalledGames.BestExecutable(game, InstalledGames.Candidates(_folder, game.Name)));
    }

    [Fact]
    public void A_path_is_put_in_the_case_it_has_on_disk()
    {
        // Everything after the drive letter as it is on disk; the drive letter in capitals.
        var cased = InstalledGames.TrueCase(_exe.ToLowerInvariant());
        Assert.Equal(_exe[1..], cased[1..]);
        Assert.True(char.IsUpper(cased[0]));
        Assert.Equal(@"C:\does\not\exist.exe", InstalledGames.TrueCase(@"C:\does\not\exist.exe"));
    }

    [Fact]
    public void Reading_this_machines_launchers_never_throws()
    {
        _ = InstalledGames.List();
    }
}
