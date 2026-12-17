using Nostos.Core.Watch;
using Nostos.Win32.Watch;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>Windows' event log turned into problems, from records shaped like the real ones.</summary>
public sealed class EventLogProblemsTests
{
    private static string Event(string provider, int id, string time, string data)
        => $"<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}'/>"
           + $"<EventID>{id}</EventID><TimeCreated SystemTime='{time}'/></System><EventData>{data}</EventData></Event>";

    private static string Crash(string app, string time)
        => Event("Application Error", 1000, time, $"<Data Name='AppName'>{app}</Data><Data Name='AppVersion'>1.0</Data>");

    private static string PowerLoss(string time, string button = "0", string bugcheck = "0")
        => Event("Microsoft-Windows-Kernel-Power", 41, time,
            $"<Data Name='BugcheckCode'>{bugcheck}</Data><Data Name='PowerButtonTimestamp'>{button}</Data>");

    [Fact]
    public void Crashes_are_grouped_per_program_per_day()
    {
        var problems = EventLogProblems.Parse(
            Crash("game.exe", "2026-12-10T20:00:00Z") + Crash("game.exe", "2026-12-10T21:30:00Z") + Crash("other.exe", "2026-12-10T21:00:00Z")
            + Crash("game.exe", "2026-12-12T09:00:00Z"));

        var game = problems.Where(p => p.Arg(0) == "game.exe").OrderBy(p => p.StartUtc).ToList();
        Assert.Equal([2, 1], game.Select(p => p.Count));
        Assert.Single(problems, p => p.Arg(0) == "other.exe");
    }

    [Fact]
    public void One_unexpected_shutdown_is_one_problem_however_many_records_say_so()
    {
        var problems = EventLogProblems.Parse(
            PowerLoss("2026-12-14T01:19:53Z", button: "134416847671991124")
            + Event("EventLog", 6008, "2026-12-14T01:19:58Z", "<Data>01:10</Data>"));

        var shutdown = Assert.Single(problems);
        Assert.Equal((ProblemKinds.Shutdown, "button"), (shutdown.Kind, shutdown.Arg(0)));
    }

    [Fact]
    public void A_blue_screen_explains_its_own_shutdown_and_carries_its_stop_code()
    {
        var problems = EventLogProblems.Parse(
            Event("Microsoft-Windows-WER-SystemErrorReporting", 1001, "2026-12-11T10:02:00Z",
                "<Data Name='param1'>0x0000009f (0x0000000000000003, 0xffff)</Data>")
            + PowerLoss("2026-12-11T10:01:30Z", bugcheck: "159"));

        var blue = Assert.Single(problems);
        Assert.Equal((ProblemKinds.BlueScreen, "0x0000009f"), (blue.Kind, blue.Arg(0)));
    }

    [Fact]
    public void Driver_resets_disk_errors_and_failed_updates_are_each_found()
    {
        var problems = EventLogProblems.Parse(
            Event("Display", 4101, "2026-12-09T18:00:00Z", "<Data>nvlddmkm</Data><Data></Data>")
            + Event("disk", 7, "2026-12-09T18:05:00Z", "<Data>\\Device\\Harddisk1\\DR1</Data>")
            + Event("disk", 153, "2026-12-09T18:06:00Z", "<Data>\\Device\\Harddisk1\\DR1</Data>")
            + Event("Microsoft-Windows-WindowsUpdateClient", 20, "2026-12-08T03:00:00Z",
                "<Data Name='errorCode'>0x80070005</Data><Data Name='updateTitle'>Cumulative Update KB5050000</Data>"));

        Assert.Equal("nvlddmkm", Assert.Single(problems, p => p.Kind == ProblemKinds.GpuReset).Arg(0));
        Assert.Equal(2, Assert.Single(problems, p => p.Kind == ProblemKinds.DiskErrors).Count);
        var update = Assert.Single(problems, p => p.Kind == ProblemKinds.UpdateFailed);
        Assert.Equal(["Cumulative Update KB5050000", "0x80070005"], update.Args);
    }

    [Theory]
    [InlineData("")]
    [InlineData("not xml <")]
    public void Nothing_readable_is_no_problems(string xml) => Assert.Empty(EventLogProblems.Parse(xml));
}
