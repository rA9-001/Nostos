using System.Text;
using Nostos.Win32.Services;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// The newer parts of the startup list and the boot timeline: scheduled tasks, services, shortcut
/// targets and Windows' boot records. All read from text or bytes here, so nothing is switched and
/// the answers do not depend on the machine running the tests.
/// </summary>
public sealed class StartupSourcesTests
{
    // ------------------------------------------------------------ scheduled tasks

    private static string Task(string path, string triggers, string command, bool? enabled = null, string? arguments = null) => $"""
        <!-- {path} -->
        <?xml version="1.0" encoding="UTF-16"?>
        <Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
          <Triggers>{triggers}</Triggers>
          <Settings>{(enabled is { } e ? $"<Enabled>{(e ? "true" : "false")}</Enabled>" : "")}</Settings>
          <Actions Context="Author"><Exec><Command>{command}</Command>{(arguments is null ? "" : $"<Arguments>{arguments}</Arguments>")}</Exec></Actions>
        </Task>

        """;

    [Fact]
    public void Tasks_that_start_at_sign_in_or_with_windows_are_listed_and_windows_own_are_not()
    {
        var dump = "<Tasks>\n"
            + Task(@"\RTSS", "<LogonTrigger><Enabled>true</Enabled></LogonTrigger>", @"C:\Program Files (x86)\RivaTuner Statistics Server\RTSS.exe")
            + Task(@"\Vendor\Updater", "<BootTrigger />", "\"C:\\Vendor\\up.exe\"", enabled: false, arguments: "/silent")
            + Task(@"\Microsoft\Windows\Something", "<LogonTrigger />", @"C:\Windows\x.exe")
            + Task(@"\Nightly", "<CalendarTrigger />", @"C:\Tools\nightly.exe")
            + Task(@"\SwitchedOffTrigger", "<LogonTrigger><Enabled>false</Enabled></LogonTrigger>", @"C:\Tools\x.exe")
            + "</Tasks>";

        var tasks = StartupTasks.Parse(dump);

        Assert.Equal(["task:\\RTSS", "task:\\Vendor\\Updater"], tasks.Select(t => t.Id));

        var rtss = tasks[0];
        Assert.Equal("RTSS", rtss.Name);
        Assert.Equal(StartupSource.TaskAtSignIn, rtss.Source);
        Assert.True(rtss.IsEnabled);
        Assert.True(rtss.IsMachineWide);
        Assert.Equal(@"C:\Program Files (x86)\RivaTuner Statistics Server\RTSS.exe", rtss.ExecutablePath);

        var updater = tasks[1];
        Assert.Equal(StartupSource.TaskAtStart, updater.Source);
        Assert.False(updater.IsEnabled);
        Assert.Equal(@"C:\Vendor\up.exe", updater.ExecutablePath);
        Assert.Equal("\"C:\\Vendor\\up.exe\" /silent", updater.Command);
    }

    [Fact]
    public void A_dump_that_is_not_xml_gives_no_tasks_rather_than_an_error()
        => Assert.Empty(StartupTasks.Parse("ERROR: Access is denied."));

    // ------------------------------------------------------------ services

    [Theory]
    [InlineData("brave", 0x10, 2, false, 0, "\"C:\\Program Files (x86)\\BraveSoftware\\Update\\BraveUpdate.exe\" /svc", true)]
    [InlineData("brave", 0x10, 3, true, 0, "\"C:\\Program Files (x86)\\BraveSoftware\\Update\\BraveUpdate.exe\" /svc", true)]   // set to manual by Nostos
    [InlineData("other", 0x10, 3, false, 0, @"C:\Program Files\Other\svc.exe", false)]                                         // manual all along
    [InlineData("Audiosrv", 0x20, 2, false, 0, @"%SystemRoot%\System32\svchost.exe -k LocalServiceNetworkRestricted", false)]  // Windows
    [InlineData("WinDefend", 0x10, 2, false, 0, "\"C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18\\MsMpEng.exe\"", false)]
    [InlineData("Nostos", 0x10, 2, false, 0, @"C:\Program Files\Nostos\Nostos.Service.exe run", false)]
    [InlineData("anti", 0x10, 2, false, 1, @"C:\Program Files\Anti\svc.exe", false)]                                           // protected
    [InlineData("driver", 0x01, 2, false, 0, @"C:\Program Files\Thing\drv.sys", false)]                                        // a driver
    public void Only_other_softwares_own_services_are_offered(string name, int type, int start, bool marked, int launchProtected, string image, bool offered)
        => Assert.Equal(offered, StartupServices.IsOffered(name, type, start, marked, launchProtected, image));

    // ------------------------------------------------------------ shortcuts

    /// <summary>A minimal shortcut: header, no ID list, and a LinkInfo carrying a local path.</summary>
    private static byte[] Shortcut(string target, bool unicode)
    {
        var body = new List<byte>();
        var header = new byte[0x4C];
        BitConverter.GetBytes(0x4C).CopyTo(header, 0);
        BitConverter.GetBytes(0x02u).CopyTo(header, 0x14);   // HasLinkInfo
        body.AddRange(header);

        var headerSize = unicode ? 0x24 : 0x1C;
        var ansi = Encoding.Latin1.GetBytes(target + "\0");
        var wide = Encoding.Unicode.GetBytes(target + "\0");
        var info = new byte[headerSize];
        var ansiAt = headerSize;
        var wideAt = ansiAt + ansi.Length;
        var size = wideAt + (unicode ? wide.Length : 0);
        BitConverter.GetBytes(size).CopyTo(info, 0);
        BitConverter.GetBytes(headerSize).CopyTo(info, 4);
        BitConverter.GetBytes(1u).CopyTo(info, 8);            // VolumeIDAndLocalBasePath
        BitConverter.GetBytes(ansiAt).CopyTo(info, 16);
        if (unicode)
            BitConverter.GetBytes(wideAt).CopyTo(info, 0x1C);
        body.AddRange(info);
        body.AddRange(ansi);
        if (unicode)
            body.AddRange(wide);
        return [.. body];
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_shortcut_gives_the_program_it_starts(bool unicode)
        => Assert.Equal(@"C:\Users\Me\AppData\Local\Programs\Ollama\ollama app.exe",
            ShortcutTarget.Parse(Shortcut(@"C:\Users\Me\AppData\Local\Programs\Ollama\ollama app.exe", unicode)));

    [Fact]
    public void Something_that_is_not_a_shortcut_gives_nothing()
        => Assert.Null(ShortcutTarget.Parse(Encoding.ASCII.GetBytes("not a shortcut at all, just text")));

    // ------------------------------------------------------------ boot records

    private const string Me = "S-1-5-21-1-2-3-1001";

    private static string Event(string provider, int id, string time, params (string Name, string Value)[] data) => $"""
        <Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}'/><EventID>{id}</EventID><TimeCreated SystemTime='{time}'/></System><EventData>{string.Concat(data.Select(d => $"<Data Name='{d.Name}'>{d.Value}</Data>"))}</EventData></Event>
        """;

    [Fact]
    public void Each_start_gets_its_kind_and_this_accounts_first_sign_in()
    {
        // Newest first, the way wevtutil gives them.
        var xml = string.Concat(
            Event("Microsoft-Windows-Winlogon", 7001, "2026-12-16T11:01:49.0Z", ("TSId", "1"), ("UserSid", Me)),
            Event("Microsoft-Windows-Winlogon", 7001, "2026-12-16T11:01:45.0Z", ("TSId", "2"), ("UserSid", "S-1-5-21-someone-else")),
            Event("Microsoft-Windows-Kernel-Boot", 27, "2026-12-16T11:01:32.9Z", ("BootType", "1")),
            Event("Microsoft-Windows-Kernel-General", 12, "2026-12-16T11:01:32.9Z", ("StartTime", "2026-12-16T11:01:32.5Z")),
            Event("Microsoft-Windows-Kernel-Boot", 27, "2026-12-15T11:54:49.9Z", ("BootType", "0")),
            Event("Microsoft-Windows-Kernel-General", 12, "2026-12-15T11:54:49.9Z", ("StartTime", "2026-12-15T11:54:49.5Z")));

        var timeline = BootTimes.Parse(xml, Me, 9.079);

        Assert.Equal(2, timeline.Boots.Count);
        var last = timeline.Last!;
        Assert.Equal(new DateTime(2026, 12, 16, 11, 1, 32, 500, DateTimeKind.Utc), last.WindowsStartUtc);
        Assert.Equal(BootKind.FastStartup, last.Kind);
        Assert.Equal(16.5, last.ToSignIn!.Value.TotalSeconds, 1);
        Assert.Equal(BootKind.Full, timeline.Boots[1].Kind);
        Assert.Null(timeline.Boots[1].SignInUtc);
        Assert.Equal(9.079, timeline.FirmwareSeconds);
    }

    [Fact]
    public void No_records_is_an_empty_timeline_not_an_error()
    {
        Assert.Empty(BootTimes.Parse("", Me, null).Boots);
        Assert.Empty(BootTimes.Parse("<not xml", Me, null).Boots);
    }

    [Fact]
    public void The_real_records_read_without_throwing()
    {
        var timeline = BootTimes.Read();
        Assert.All(timeline.Boots, b => Assert.True(b.SignInUtc is null || b.SignInUtc >= b.WindowsStartUtc));
    }
}
