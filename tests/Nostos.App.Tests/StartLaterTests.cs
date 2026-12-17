using System.Xml.Linq;
using Nostos.Win32.Services;

namespace Nostos.App.Tests;

/// <summary>"Start later": the command a Run entry holds, taken apart, and the task that starts it a minute after sign-in.</summary>
public sealed class StartLaterTests
{
    [Theory]
    [InlineData("\"C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe\" --processStart Discord.exe", @"C:\Users\me\AppData\Local\Discord\Update.exe", "--processStart Discord.exe")]
    [InlineData("C:\\Program Files\\Tool\\tool.exe /background", @"C:\Program Files\Tool\tool.exe", "/background")]
    [InlineData("\"C:\\a b\\c.exe\"", @"C:\a b\c.exe", "")]
    public void A_run_command_is_split_into_program_and_arguments(string command, string exe, string arguments)
        => Assert.Equal((exe, arguments), DelayedStart.Split(command));

    [Fact]
    public void The_task_starts_it_a_minute_after_this_accounts_sign_in_with_normal_rights()
    {
        var xml = XDocument.Parse(DelayedStart.TaskXml(@"C:\a & b\app.exe", "--min <x>", "App & Co"));
        XNamespace t = "http://schemas.microsoft.com/windows/2004/02/mit/task";
        var trigger = xml.Descendants(t + "LogonTrigger").Single();
        Assert.Equal("PT60S", trigger.Element(t + "Delay")!.Value);
        Assert.EndsWith(Environment.UserName, trigger.Element(t + "UserId")!.Value);
        Assert.Equal("LeastPrivilege", xml.Descendants(t + "RunLevel").Single().Value);
        Assert.Equal(@"C:\a & b\app.exe", xml.Descendants(t + "Command").Single().Value);
        Assert.Equal("--min <x>", xml.Descendants(t + "Arguments").Single().Value);
        Assert.Equal("false", xml.Descendants(t + "DisallowStartIfOnBatteries").Single().Value);
    }
}
