using System.Diagnostics;
using System.Security;
using System.Text.Json;
using Nostos.Core;

namespace Nostos.Win32.Services;

/// <summary>
/// "Start later": a program from this account's Run key starts a minute after sign-in instead
/// of with it, so the PC is ready sooner and the program still opens by itself.
///
/// <para>Done the way Windows does delayed starts: a scheduled task in <c>\Nostos\Start later\</c>
/// with a sign-in trigger and a delay, running as this account with its normal rights, and the
/// original entry switched off the usual way (its StartupApproved byte, as Task Manager does).
/// Both are this account's own, so no administrator prompt. The task keeps working if Nostos is
/// removed; undoing it deletes the task and switches the entry back on.</para>
/// </summary>
public static class DelayedStart
{
    public const string Folder = @"\Nostos\Start later\";

    public static readonly TimeSpan Delay = TimeSpan.FromMinutes(1);

    // Per account: the tasks are, and another account must not see or undo this one's.
    private static string RecordPath => Path.Combine(AppPaths.IsPortable ? AppPaths.Root : AppPaths.LocalStateRoot, "start-later.json");

    /// <summary>Only this account's own Run entries: their task needs no administrator, and their switch neither.</summary>
    public static bool CanDelay(StartupItem item) => item.Source == StartupSource.UserRun;

    /// <summary>The ids of the entries started later, as recorded when they were set.</summary>
    public static IReadOnlySet<string> Delayed()
    {
        try
        {
            return File.Exists(RecordPath)
                ? JsonSerializer.Deserialize(File.ReadAllText(RecordPath), DelayedJsonContext.Default.ListString)?.ToHashSet() ?? []
                : [];
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException)
        {
            return new HashSet<string>();
        }
    }

    /// <summary>Creates the task, then switches the entry off. Nothing is switched off when the task could not be made.</summary>
    public static bool Start(StartupItem item)
    {
        if (!CanDelay(item) || Split(item.Command) is not { } command)
            return false;

        var xml = Path.Combine(Path.GetTempPath(), $"nostos-later-{Guid.NewGuid():N}.xml");
        try
        {
            File.WriteAllText(xml, TaskXml(command.Exe, command.Arguments, item.Name), System.Text.Encoding.Unicode);
            if (!Schtasks("/Create", "/TN", TaskName(item), "/XML", xml, "/F"))
                return false;
        }
        finally
        {
            try { File.Delete(xml); } catch (IOException) { }
        }

        // The task exists now. If the entry cannot be switched off, the program would start
        // twice at every sign-in, so the task goes again and nothing has changed.
        try
        {
            StartupItems.SetEnabled(item, false);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException or InvalidOperationException)
        {
            Schtasks("/Delete", "/TN", TaskName(item), "/F");
            return false;
        }

        Record(item.Id, add: true);
        return true;
    }

    /// <summary>
    /// Deletes the task and switches the entry back on. When the task cannot be deleted the
    /// entry stays off, for the same reason: a program started twice is worse than one started
    /// a minute late.
    /// </summary>
    public static bool Undo(StartupItem item)
    {
        if (!Schtasks("/Delete", "/TN", TaskName(item), "/F") && Schtasks("/Query", "/TN", TaskName(item)))
            return false;

        StartupItems.SetEnabled(item, true);
        Record(item.Id, add: false);
        return true;
    }

    /// <summary>
    /// Puts every entry this account started later back the way it was, for removing Nostos:
    /// the tasks would otherwise outlive it with nothing left that knows they are there.
    /// Returns how many were put back.
    /// </summary>
    public static int UndoAll()
    {
        var ids = Delayed();
        if (ids.Count == 0)
            return 0;

        var undone = 0;
        foreach (var item in StartupItems.List(tasksAndServices: false).Where(i => ids.Contains(i.Id)))
        {
            try
            {
                if (Undo(item))
                    undone++;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException or InvalidOperationException)
            {
                // Left as it is; the entry still starts, a minute late.
            }
        }

        // The folder the tasks lived in, once it is empty. Fails harmlessly when it is not.
        Schtasks("/Delete", "/TN", Folder.TrimEnd('\\'), "/F");
        return undone;
    }

    public static string TaskName(StartupItem item)
        => Folder + string.Concat(item.Name.Select(c => Path.GetInvalidFileNameChars().Contains(c) || c is '\\' or '/' ? '_' : c)).Trim();

    /// <summary>The program and its arguments from a Run value: quoted or not, with or without arguments.</summary>
    public static (string Exe, string Arguments)? Split(string command)
    {
        var text = Environment.ExpandEnvironmentVariables(command.Trim());
        if (text.Length == 0)
            return null;
        if (text[0] == '"')
        {
            var close = text.IndexOf('"', 1);
            return close > 1 ? (text[1..close], text[(close + 1)..].Trim()) : null;
        }

        var exe = text.IndexOf(".exe", StringComparison.OrdinalIgnoreCase);
        return exe > 0 ? (text[..(exe + 4)], text[(exe + 4)..].Trim()) : (text, "");
    }

    /// <summary>A sign-in trigger for this account with the delay, its normal rights, no time limit, and on battery too.</summary>
    public static string TaskXml(string exe, string arguments, string name)
    {
        var user = SecurityElement.Escape($"{Environment.UserDomainName}\\{Environment.UserName}");
        return $"""
            <?xml version="1.0" encoding="UTF-16"?>
            <Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
              <RegistrationInfo>
                <Author>Nostos</Author>
                <Description>{SecurityElement.Escape($"Starts {name} a minute after sign-in, instead of with it. Set by Nostos: switch it back on the Startup page.")}</Description>
              </RegistrationInfo>
              <Triggers>
                <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT{(int)Delay.TotalSeconds}S</Delay></LogonTrigger>
              </Triggers>
              <Principals>
                <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal>
              </Principals>
              <Settings>
                <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
                <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
                <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
                <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
                <Priority>7</Priority>
              </Settings>
              <Actions Context="Author">
                <Exec><Command>{SecurityElement.Escape(exe)}</Command><Arguments>{SecurityElement.Escape(arguments)}</Arguments></Exec>
              </Actions>
            </Task>
            """;
    }

    private static bool Schtasks(params string[] arguments)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "schtasks.exe"))
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
        };
        foreach (var a in arguments)
            start.ArgumentList.Add(a);
        try
        {
            using var process = Process.Start(start);
            if (process is null)
                return false;
            _ = process.StandardOutput.ReadToEndAsync();
            _ = process.StandardError.ReadToEndAsync();
            return process.WaitForExit(15_000) && process.ExitCode == 0;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return false;
        }
    }

    private static void Record(string id, bool add)
    {
        var ids = Delayed().ToHashSet();
        if (add ? !ids.Add(id) : !ids.Remove(id))
            return;
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(RecordPath)!);
            File.WriteAllText(RecordPath, JsonSerializer.Serialize(ids.Order().ToList(), DelayedJsonContext.Default.ListString));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // The task is there either way; the row just will not say "later".
        }
    }
}

[System.Text.Json.Serialization.JsonSerializable(typeof(List<string>))]
internal sealed partial class DelayedJsonContext : System.Text.Json.Serialization.JsonSerializerContext;
