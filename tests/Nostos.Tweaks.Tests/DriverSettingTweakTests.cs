using Nostos.Core.Abstractions;
using Nostos.Tweaks.Native;
using Nostos.Win32.Nvidia;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// NVIDIA driver settings as tweaks.
///
/// Nothing here talks to a driver: CI has no NVIDIA card, and a test that edits the driver
/// database of whoever runs it is not a test anybody should run. What is covered is everything
/// that decides which setting on which profile gets which value -- the id, the value parsing,
/// the labels -- which is where a mistake would land on the wrong game.
/// </summary>
public sealed class DriverSettingTweakTests
{
    [Fact]
    public void An_id_round_trips_its_profile_and_setting()
    {
        var id = DriverSettingTweak.IdFor("Counter-strike 2", 0x1057EB71);

        Assert.Equal("nvidia:Counter-strike 2:1057EB71", id);
        Assert.True(DriverSettingTweak.TryParse(id, out var profile, out var setting));
        Assert.Equal("Counter-strike 2", profile);
        Assert.Equal(0x1057EB71u, setting);
    }

    [Fact]
    public void A_profile_name_with_a_colon_still_round_trips()
    {
        // Profile names are chosen by NVIDIA and by users, and some have colons in them. The
        // setting is always the last segment, so it is split from the right.
        var id = DriverSettingTweak.IdFor("Halo: The Master Chief Collection", 0x007BA09E);

        Assert.True(DriverSettingTweak.TryParse(id, out var profile, out var setting));
        Assert.Equal("Halo: The Master Chief Collection", profile);
        Assert.Equal(0x007BA09Eu, setting);
    }

    [Theory]
    [InlineData("power.ultimate-performance")]
    [InlineData("nvidia:")]
    [InlineData("nvidia:Base Profile")]
    [InlineData("nvidia:Base Profile:")]
    [InlineData("nvidia::1057EB71")]
    [InlineData("nvidia:Base Profile:not-hex")]
    public void Something_that_is_not_a_driver_setting_id_does_not_resolve(string id)
    {
        Assert.False(DriverSettingTweak.TryParse(id, out _, out _));
        Assert.Null(DriverSettingTweak.TryCreate(id));
    }

    [Fact]
    public void A_program_id_round_trips_even_when_the_profile_name_has_a_bar()
    {
        var id = DriverAppTweak.IdFor("Foo | Bar", "game.exe");

        Assert.Equal("nvidia-app:Foo | Bar|game.exe", id);
        Assert.True(DriverAppTweak.TryParse(id, out var profile, out var app));
        Assert.Equal("Foo | Bar", profile);
        Assert.Equal("game.exe", app);
        Assert.Equal("NVIDIA: game.exe on 'Foo | Bar'", NvidiaChanges.TitleFor(id));
    }

    [Theory]
    [InlineData("nvidia-app:")]
    [InlineData("nvidia-app:My Game")]
    [InlineData("nvidia-app:My Game|")]
    [InlineData("nvidia-app:|game.exe")]
    [InlineData("nvidia-app:My Game|C:/Games/game.exe")]
    [InlineData("nvidia-app:My Game|game")]
    [InlineData("nvidia:My Game:1057EB71")]
    public void Something_that_is_not_a_program_id_does_not_resolve_as_one(string id)
        => Assert.Null(DriverAppTweak.TryCreate(id));

    [Theory]
    [InlineData("game.exe", null)]
    [InlineData("Game Launcher.EXE", null)]
    [InlineData("", "app.empty")]
    [InlineData(" game.exe", "app.spaces")]
    [InlineData("C:\\Games\\game.exe", "app.folder")]
    [InlineData("bin/game.exe", "app.folder")]
    [InlineData("ga*me.exe", "app.invalid")]
    [InlineData("game", "app.notexe")]
    [InlineData(".exe", "app.notexe")]
    public void Only_a_bare_exe_file_name_can_be_attached(string app, string? problem)
        => Assert.Equal(problem, DriverAppTweak.CheckApplication(app)?.Key);

    [Theory]
    [InlineData("My Game", null)]
    [InlineData("Halo: The Master Chief Collection", null)]
    [InlineData("", "profile.empty")]
    [InlineData("  ", "profile.empty")]
    [InlineData("My Game ", "profile.spaces")]
    public void A_profile_needs_a_name_without_stray_spaces(string profile, string? problem)
        => Assert.Equal(problem, DriverAppTweak.CheckProfile(profile)?.Key);

    [Fact]
    public void Every_nvidia_id_is_recognised_and_resolves_to_the_right_kind()
    {
        Assert.True(NvidiaChanges.Owns("nvidia:Base Profile:1057EB71"));
        Assert.True(NvidiaChanges.Owns("nvidia-app:My Game|game.exe"));
        Assert.False(NvidiaChanges.Owns("power.ultimate-performance"));

        Assert.IsType<DriverSettingTweak>(NvidiaChanges.TryCreate("nvidia:Base Profile:1057EB71"));
        var app = Assert.IsType<DriverAppTweak>(NvidiaChanges.TryCreate("nvidia-app:My Game|game.exe"));
        Assert.False(app.Metadata.ReappliesOnDrift);
        Assert.False(app.Metadata.RequiresElevation);
    }

    [Fact]
    public void The_catalog_resolves_driver_ids_without_listing_them()
    {
        var registry = CatalogFactory.CreateRegistry();
        var id = DriverSettingTweak.IdFor(DriverProfiles.BaseProfileName, 0x1057EB71);

        var tweak = Assert.IsType<DriverSettingTweak>(registry.Find(id));
        Assert.Equal(id, tweak.Metadata.Id);
        Assert.IsType<DriverAppTweak>(registry.Find(DriverAppTweak.IdFor("My Game", "game.exe")));
        Assert.DoesNotContain(registry.All, t => NvidiaChanges.Owns(t.Metadata.Id));
    }

    [Fact]
    public void A_driver_setting_is_never_reapplied_behind_the_users_back()
    {
        var tweak = DriverSettingTweak.TryCreate(DriverSettingTweak.IdFor("Base Profile", 0x1057EB71))!;

        Assert.False(tweak.Metadata.ReappliesOnDrift);
        Assert.False(tweak.Metadata.RequiresElevation);
    }

    [Theory]
    [InlineData("0x00000001", 1u)]
    [InlineData("0X1", 1u)]
    [InlineData("5", 5u)]
    [InlineData(" 0x96861077 ", 0x96861077u)]
    [InlineData("4294967295", uint.MaxValue)]
    public void Values_are_read_as_hex_or_decimal(string text, uint expected)
        => Assert.Equal(expected, DriverSettingTweak.ParseValue(text));

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("0x")]
    [InlineData("-1")]
    [InlineData("1.5")]
    [InlineData("4294967296")]
    [InlineData("prefer max")]
    public void Anything_else_is_not_a_value(string? text)
        => Assert.Null(DriverSettingTweak.ParseValue(text));

    [Fact]
    public async Task Applying_without_a_value_is_refused_rather_than_guessed()
    {
        var tweak = DriverSettingTweak.TryCreate(DriverSettingTweak.IdFor("Base Profile", 0x1057EB71))!;

        await Assert.ThrowsAsync<ArgumentException>(() => tweak.ApplyAsync(TweakContext.Default));
    }

    [Fact]
    public void A_journal_line_gets_a_title_a_person_can_read()
    {
        Assert.Equal(
            "NVIDIA: Power management mode (Base Profile)",
            DriverSettingTweak.TitleFor("nvidia:Base Profile:1057EB71"));
        Assert.Equal("NVIDIA: 0x00ABCDEF (Some Game)", DriverSettingTweak.TitleFor("nvidia:Some Game:00ABCDEF"));
        Assert.Null(DriverSettingTweak.TitleFor("power.ultimate-performance"));
    }

    [Fact]
    public void Value_names_come_from_nvidias_sdk()
    {
        Assert.Equal("Power management mode", DriverSettingLabels.NameOf(0x1057EB71));
        Assert.Equal("Prefer max", DriverSettingLabels.LabelOf(0x1057EB71, 1));
        Assert.Equal("Optimal power", DriverSettingLabels.LabelOf(0x1057EB71, 5));
        Assert.Equal(5u, DriverSettingLabels.DefaultOf(0x1057EB71));
        Assert.Equal("Prefer max (1)", DriverSettingLabels.Describe(0x1057EB71, 1));
    }

    [Fact]
    public void A_value_nobody_named_is_shown_as_its_number()
    {
        Assert.Null(DriverSettingLabels.LabelOf(0x1057EB71, 0xDEAD));
        Assert.Equal("0x0000DEAD", DriverSettingLabels.Describe(0x00A879CF, 0xDEAD));
        Assert.Equal("0x00000001", DriverSettingLabels.Describe(0x00ABCDEF, 1));
    }

    [Fact]
    public void A_setting_that_takes_a_number_is_shown_in_decimal_and_a_code_in_hex()
    {
        // Frames per second mean something as 141 and nothing as 0x0000008D. Vertical Sync's
        // values are codes, and NVIDIA writes those in hex.
        Assert.Equal("141", DriverSettingLabels.Describe(0x10835002, 141));
        Assert.Equal("Disabled (0)", DriverSettingLabels.Describe(0x10835002, 0));
        Assert.Equal("Passive (0x60925292)", DriverSettingLabels.Describe(0x00A879CF, 0x60925292));
    }

    [Fact]
    public void The_documented_range_decides_what_a_number_setting_accepts()
    {
        Assert.Equal((0u, 1023u), DriverSettingLabels.RangeOf(0x10835002));
        Assert.True(DriverSettingLabels.IsKnownValue(0x10835002, 1023));
        Assert.False(DriverSettingLabels.IsKnownValue(0x10835002, 1024));

        // A setting with no declared range takes anything, because nothing says what it may not.
        Assert.Null(DriverSettingLabels.RangeOf(0x00A879CF));
        Assert.True(DriverSettingLabels.IsKnownValue(0x00A879CF, 0xDEADBEEF));
        Assert.True(DriverSettingLabels.IsKnownValue(0x00ABCDEF, 12345));
    }

    [Fact]
    public void Bit_masks_and_shift_counts_are_not_offered_as_values()
    {
        // NVIDIA's header describes packed fields with _MASK and _SHIFT members. They are not
        // values anybody sets, and the generator must not list them as if they were.
        foreach (var id in new uint[] { 0x10ECDB82, 0x0064B541 })
        {
            Assert.DoesNotContain(DriverSettingLabels.ValuesOf(id).Values,
                v => v.Contains("mask", StringComparison.OrdinalIgnoreCase)
                     || v.Contains("shift", StringComparison.OrdinalIgnoreCase));
        }
    }

    [Fact]
    public void A_number_outside_the_range_is_refused_with_the_range_in_the_reason()
    {
        var limiter = (DriverSettingTweak)DriverSettingTweak.TryCreate(DriverSettingTweak.IdFor("Base Profile", 0x10835002))!;

        Assert.Null(limiter.RefusalFor(141));
        Assert.Equal("2000 is outside the range NVIDIA documents for this setting (0 to 1023)", limiter.RefusalFor(2000));
    }

    [Theory]
    [InlineData("reset", true)]
    [InlineData(" RESET ", true)]
    [InlineData("0x1", false)]
    [InlineData(null, false)]
    public void Reset_is_asked_for_by_name(string? value, bool expected)
    {
        var options = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        if (value is not null)
            options[DriverSettingTweak.ValueOption] = value;

        Assert.Equal(expected, DriverSettingTweak.IsReset(new TweakContext { Options = options }));
    }

    [Fact]
    public void The_label_table_is_not_empty_or_lopsided()
    {
        // Guards the generator. A regression in it would quietly ship a table with names but no
        // values, or the enum bookkeeping members as if they were values.
        var labelled = 0;
        foreach (var id in new uint[] { 0x1057EB71, 0x00198FFF, 0x005A375C, 0x10835002 })
        {
            var values = DriverSettingLabels.ValuesOf(id);
            Assert.NotEmpty(values);
            Assert.DoesNotContain(values.Values, v => v is "Num values" or "Default" or "Min" or "Max");
            labelled++;
        }
        Assert.Equal(4, labelled);
    }
}
