using Nostos.Win32.Apps;

namespace Nostos.Tweaks.Tests;

/// <summary>Reading what winget says, from its own output on a real PC.</summary>
public sealed class WingetTests
{
    private const string Output = """
        Name                                                         Id                                 Version       Available
        ---------------------------------------------------------------------------------------------------------------------------
        Git                                                          Git.Git                            2.55.0.2      2.56.1.2
        Microsoft Visual C++ v14 Redistributable (x64) - 14.51.36247 Microsoft.VCRedist.2015+.x64       14.51.36247.0 14.52.37029.0
        Tesseract-OCR - open source OCR engine                       tesseract-ocr.tesseract            < 5.5.3       5.5.3
        Battle.net                                                   Blizzard.BattleNet                 Unknown       2.0.0.4232
        4 upgrades available.

        The following packages have an upgrade available, but require explicit targeting for upgrade:
        Name    Id              Version Available
        ------------------------------------------
        Discord Discord.Discord 1.0.9   1.0.9200
        """;

    [Fact]
    public void Every_row_of_both_tables_is_read_with_spaces_inside_names_and_versions()
    {
        var found = Winget.ParseUpgrades(Output);

        Assert.Equal(
            ["Git.Git", "Microsoft.VCRedist.2015+.x64", "tesseract-ocr.tesseract", "Blizzard.BattleNet", "Discord.Discord"],
            found.Select(f => f.Id));
        Assert.Equal("Microsoft Visual C++ v14 Redistributable (x64) - 14.51.36247", found[1].Name);
        Assert.Equal("< 5.5.3", found[2].Version);
        Assert.Equal("5.5.3", found[2].Available);
        Assert.Equal([false, false, false, false, true], found.Select(f => f.ExplicitOnly));
    }

    [Fact]
    public void Progress_drawing_and_a_cut_off_id_are_left_out()
    {
        var output = "   - \r   \\ \r" + """
            Name       Id                Version Available
            -----------------------------------------------
            Long one   Some.Very.Long.I… 1.0     2.0
            Short      Short.App         1.0     2.0
            """;

        Assert.Equal(["Short.App"], Winget.ParseUpgrades(output).Select(f => f.Id));
    }

    [Fact]
    public void A_wide_character_name_keeps_the_columns_in_place()
    {
        // Each of these takes two cells, and winget pads the name to the cells it takes.
        var output = """
            Name     Id       Version Available
            -----------------------------------
            微信     Tencent.WeChat 3.9  4.0
            """.Replace("微信     Tencent.WeChat 3.9  4.0", "微信     Tencent. 3.9     4.0", StringComparison.Ordinal);

        var found = Assert.Single(Winget.ParseUpgrades(output));
        Assert.Equal("微信", found.Name);
        Assert.Equal("Tencent.", found.Id);
        Assert.Equal("4.0", found.Available);
    }

    [Fact]
    public void Nothing_to_update_is_an_empty_list()
        => Assert.Empty(Winget.ParseUpgrades("No installed package found matching input criteria."));

    [Theory]
    [InlineData(0, AppUpdateOutcome.Updated)]
    [InlineData(unchecked((int)0x8A150109), AppUpdateOutcome.UpdatedNeedsRestart)]
    [InlineData(unchecked((int)0x8A15002B), AppUpdateOutcome.Failed)]
    [InlineData(unchecked((int)0x8A150101), AppUpdateOutcome.Failed)]
    public void An_exit_code_says_how_it_went(int exit, AppUpdateOutcome outcome)
        => Assert.Equal(outcome, Winget.Interpret("Git.Git", exit, "").Outcome);

    [Fact]
    public void An_installer_held_up_by_open_programs_names_them_from_its_own_log()
    {
        const string output = "Installer failed with exit code: 1\nInstaller log is available at: C:\\Logs\\Git.Git.log\n";
        const string log = "Defaulting to Cancel for suppressed message box (Retry/Cancel):\n The following process(es) use Git for Windows:\n\n tail.exe (PID 21108)\n cut.exe (PID 22120)\n tail.exe (PID 1684)\n";

        var result = Winget.Interpret("Git.Git", 1, output, path => path == @"C:\Logs\Git.Git.log" ? log : null);

        Assert.Equal("in use:tail.exe, cut.exe", result.Message);
        Assert.Equal(@"C:\Logs\Git.Git.log", result.LogPath);
    }

    [Fact]
    public void Otherwise_the_installers_own_code_is_kept_rather_than_where_its_log_is()
        => Assert.Equal("installer:6", Winget.Interpret("OBS", 6,
            "Installer failed with exit code: 6\nInstaller log is available at: C:\\x.log\n", _ => "nothing useful").Message);

    [Fact]
    public void A_batch_line_reads_back_as_the_result_it_was_written_from()
    {
        var result = new AppUpdateResult("Git.Git", AppUpdateOutcome.Failed, "in use:tail.exe\twith\ttabs", 1, @"C:\x.log");
        var back = WingetBatch.Parse(WingetBatch.Format(result));

        Assert.Equal(result with { Message = "in use:tail.exe with tabs" }, back);
        Assert.True(WingetBatch.IsPackageId("Microsoft.VCRedist.2015+.x64"));
        Assert.False(WingetBatch.IsPackageId("Git.Git & calc"));
    }

    [Fact]
    public void How_an_update_is_asked_for_travels_with_its_id_and_comes_off_cleanly()
    {
        Assert.Equal("Git.Git", Winget.IdOf("window:Git.Git"));
        Assert.Equal("Git.Git", Winget.IdOf("replace:Git.Git"));
        Assert.True(WingetBatch.IsPackageId("replace:DuongDieuPhap.ImageGlass"));
        Assert.False(WingetBatch.IsPackageId("replace:a b"));
        Assert.Equal("technology", Winget.Interpret("x", unchecked((int)0x8A15008E), "").Message);
    }

    [Theory]
    [InlineData(@"C:\Program Files\Nostos\Nostos.exe", @"""C:\Program Files\Nostos\Nostos.exe""")]
    [InlineData(@"C:\Users\Me\AppData\Local\Temp\x.txt", @"C:\Users\Me\AppData\Local\Temp\x.txt")]
    [InlineData(@"C:\with space\", @"""C:\with space\\""")]
    [InlineData("say \"hi\"", @"""say \""hi\""""")]
    public void A_command_line_comes_apart_into_the_arguments_it_was_made_of(string argument, string quoted)
        => Assert.Equal(quoted, DesktopLaunch.CommandLine(argument, [])) ;

    [Fact]
    public void A_search_table_is_read_for_its_names_and_ids()
    {
        const string output = """
            Name             Id                           Version
            --------------------------------------------------------
            ImageGlass       DuongDieuPhap.ImageGlass     10.0.906.0
            ImageGlass (MSI) DuongDieuPhap.ImageGlass.MSI 10.0.6.906
            """;

        Assert.Equal(
            [("ImageGlass", "DuongDieuPhap.ImageGlass"), ("ImageGlass (MSI)", "DuongDieuPhap.ImageGlass.MSI")],
            Winget.ParseTable(output));
        Assert.Empty(Winget.ParseTable("No package found matching input criteria."));
    }

    [Fact]
    public void A_failure_carries_the_last_thing_winget_said()
    {
        var result = Winget.Interpret("Git.Git", 1, "Found Git [Git.Git]\nDownloading https://x\nThe package could not be installed.\n");
        Assert.Equal("The package could not be installed.", result.Message);
    }
}
