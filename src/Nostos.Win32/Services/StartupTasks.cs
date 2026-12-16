using System.Diagnostics;
using System.Text.RegularExpressions;
using System.Xml.Linq;

namespace Nostos.Win32.Services;

/// <summary>
/// Scheduled tasks that start programs when Windows starts or someone signs in.
///
/// <para>Plenty of software starts itself this way rather than through a Run key: updaters,
/// overlays, vendor tools that want administrator rights without a prompt. Task Manager's Startup
/// tab does not show them, so they are the part of a slow start people cannot find.</para>
///
/// <para>Read with <c>schtasks /query /xml</c>, whose output is the tasks' own XML and so the same
/// in every language. Microsoft's tasks (everything under <c>\Microsoft\</c>) are Windows itself
/// and are left out, as are tasks without a sign-in or start-up trigger and tasks that run no
/// program. Switching uses the task's own Enabled setting, exactly what Task Scheduler's
/// "Disable" does; the task is never deleted.</para>
///
/// <para>Without administrator rights Windows only lists the tasks this account may read, so the
/// list can be shorter there; the service sees all of them.</para>
/// </summary>
public static partial class StartupTasks
{
    public static IReadOnlyList<StartupItem> List()
    {
        var output = Run(["/query", "/xml"], out _);
        return output is null ? [] : Parse(output);
    }

    /// <summary>The startup tasks in a <c>schtasks /query /xml</c> dump.</summary>
    public static IReadOnlyList<StartupItem> Parse(string dump)
    {
        var items = new List<StartupItem>();
        var parts = TaskComment().Split(dump);

        // Split keeps the captured task paths: text, path, xml, path, xml, ...
        for (var i = 1; i + 1 < parts.Length; i += 2)
        {
            var path = parts[i].Trim();
            if (path.StartsWith(@"\Microsoft\", StringComparison.OrdinalIgnoreCase))
                continue;

            XElement task;
            try
            {
                var xml = parts[i + 1];
                var at = xml.IndexOf("<Task", StringComparison.Ordinal);
                if (at < 0)
                    continue;
                var end = xml.LastIndexOf("</Task>", StringComparison.Ordinal);
                task = XElement.Parse(end > at ? xml[at..(end + 7)] : xml[at..]);
            }
            catch (System.Xml.XmlException)
            {
                continue;
            }

            var triggers = Child(task, "Triggers")?.Elements().ToList() ?? [];
            bool Active(XElement t) => !string.Equals(Child(t, "Enabled")?.Value, "false", StringComparison.OrdinalIgnoreCase);
            var atSignIn = triggers.Any(t => t.Name.LocalName == "LogonTrigger" && Active(t));
            var atStart = triggers.Any(t => t.Name.LocalName == "BootTrigger" && Active(t));
            if (!atSignIn && !atStart)
                continue;

            var exec = Child(task, "Actions")?.Elements().FirstOrDefault(a => a.Name.LocalName == "Exec");
            var command = Child(exec, "Command")?.Value.Trim();
            if (string.IsNullOrEmpty(command))
                continue;

            var arguments = Child(exec, "Arguments")?.Value.Trim();
            var enabled = !string.Equals(Child(Child(task, "Settings"), "Enabled")?.Value, "false", StringComparison.OrdinalIgnoreCase);
            var name = path[(path.LastIndexOf('\\') + 1)..];
            var program = command.Trim('"');

            items.Add(new StartupItem(
                Id: "task:" + path,
                Name: name.Length > 0 ? name : path,
                Source: atSignIn ? StartupSource.TaskAtSignIn : StartupSource.TaskAtStart,
                Command: string.IsNullOrEmpty(arguments) ? command : $"{command} {arguments}",
                ExecutablePath: StartupItems.ResolveExecutable(program.Contains(' ') ? $"\"{program}\"" : program),
                IsEnabled: enabled,
                Location: StartupItems.LocationOf(atSignIn ? StartupSource.TaskAtSignIn : StartupSource.TaskAtStart)));
        }

        return items;
    }

    /// <summary>Enables or disables the task, through Task Scheduler. Needs the rights the task's owner set.</summary>
    public static void SetEnabled(StartupItem item, bool enabled)
    {
        var path = item.Id["task:".Length..];
        if (Run(["/change", "/tn", path, enabled ? "/enable" : "/disable"], out var error) is null)
        {
            throw error.Contains("denied", StringComparison.OrdinalIgnoreCase) || error.Contains("verweigert", StringComparison.OrdinalIgnoreCase)
                ? new UnauthorizedAccessException("Task Scheduler refused: this task needs administrator rights to change")
                : new InvalidOperationException(string.IsNullOrWhiteSpace(error) ? "Task Scheduler refused the change" : error.Trim());
        }
    }

    private static string? Run(IEnumerable<string> arguments, out string error)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "schtasks.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        foreach (var argument in arguments)
            start.ArgumentList.Add(argument);

        try
        {
            using var process = Process.Start(start) ?? throw new InvalidOperationException("schtasks did not start");
            var errors = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit(15_000);
            error = errors.Result;
            return process.ExitCode == 0 ? output : null;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            error = e.Message;
            return null;
        }
    }

    private static XElement? Child(XElement? parent, string name)
        => parent?.Elements().FirstOrDefault(e => e.Name.LocalName == name);

    [GeneratedRegex(@"<!--\s*(\\[^>]*?)\s*-->")]
    private static partial Regex TaskComment();
}
