using System.ComponentModel;
using System.Diagnostics;
using System.Text.RegularExpressions;

namespace Nostos.Win32.Apps;

/// <summary>
/// Updates several programs in a copy of Nostos started as administrator, so that Windows asks once
/// for all of them rather than once for each.
///
/// A program installed for every user needs administrator rights to update, and a program
/// installed for one account must not be updated with them: winget refuses that outright. So the
/// window, which runs without them, updates the second kind itself and hands the first kind here.
/// The copy started for this does nothing else: it updates the programs it was given, writes a line
/// per program to a file the window reads, and exits.
/// </summary>
public static partial class WingetBatch
{
    /// <summary>What Nostos.exe is started with to run as this, rather than as a window.</summary>
    public const string Argument = "--winget-batch";

    /// <summary>Runs the batch, in the copy started as administrator.</summary>
    public static async Task RunAsync(string resultsFile, IReadOnlyList<string> ids)
    {
        var stopFile = resultsFile + ".stop";

        foreach (var id in ids.Where(IsPackageId))
        {
            if (File.Exists(stopFile))
                break;

            await File.AppendAllTextAsync(resultsFile, $"start\t{Winget.IdOf(id)}\n").ConfigureAwait(false);
            var result = await Winget.UpdateAsync(id).ConfigureAwait(false);
            await File.AppendAllTextAsync(resultsFile, Format(result) + "\n").ConfigureAwait(false);
        }

        await File.AppendAllTextAsync(resultsFile, "end\n").ConfigureAwait(false);
    }

    /// <summary>
    /// Starts the batch in a copy with the other kind of rights from this one, and follows it:
    /// as administrator from a program running without, which costs one prompt, and with the
    /// desktop's ordinary rights from a program running as administrator, which costs none.
    /// Returns false when Windows was not given permission, in which case nothing was updated.
    /// </summary>
    public static async Task<bool> RunApartAsync(
        IReadOnlyList<string> ids, Action<string> started, Action<AppUpdateResult> finished, Func<bool> stop)
    {
        var elevated = Services.WindowsPrivilegeCheck.Instance.IsElevated;
        var executable = Environment.ProcessPath ?? throw new InvalidOperationException("no executable to start");
        var resultsFile = Path.Combine(Path.GetTempPath(), $"nostos-updates-{Guid.NewGuid():n}.txt");
        File.WriteAllText(resultsFile, "");

        List<string> arguments = [Argument, resultsFile, .. ids.Where(IsPackageId)];

        Process? process;
        try
        {
            if (elevated)
            {
                process = Process.GetProcessById(DesktopLaunch.Start(executable, arguments));
            }
            else
            {
                var start = new ProcessStartInfo(executable)
                {
                    UseShellExecute = true,
                    Verb = "runas",
                    WindowStyle = ProcessWindowStyle.Hidden,
                };
                foreach (var argument in arguments)
                    start.ArgumentList.Add(argument);
                process = Process.Start(start);
            }
        }
        catch (Exception e) when (e is Win32Exception or ArgumentException)
        {
            // Declined at the prompt, or no desktop to borrow from: nothing ran either way.
            File.Delete(resultsFile);
            return false;
        }

        using (process)
        {
            var read = 0;
            var stopping = false;
            while (true)
            {
                var lines = File.ReadAllLines(resultsFile);
                for (; read < lines.Length; read++)
                {
                    var line = lines[read];
                    if (line == "end")
                        return Finish(resultsFile);

                    if (line.StartsWith("start\t", StringComparison.Ordinal))
                        started(line[6..]);
                    else if (Parse(line) is { } result)
                        finished(result);
                }

                if (!stopping && stop())
                {
                    stopping = true;
                    File.WriteAllText(resultsFile + ".stop", "");
                }

                if (process is { HasExited: true })
                    return Finish(resultsFile);

                await Task.Delay(400).ConfigureAwait(true);
            }
        }
    }

    private static bool Finish(string resultsFile)
    {
        foreach (var file in new[] { resultsFile, resultsFile + ".stop" })
        {
            try
            {
                File.Delete(file);
            }
            catch (IOException)
            {
                // Left in Temp, which is what Temp is for.
            }
        }

        return true;
    }

    /// <summary>winget's ids are letters, digits and a few separators. Anything else is not passed on.</summary>
    public static bool IsPackageId(string id) => PackageId().IsMatch(Winget.IdOf(id));

    public static string Format(AppUpdateResult result)
        => string.Join('\t', "done", result.Id, result.Outcome, result.ExitCode, Clean(result.Message), Clean(result.LogPath));

    public static AppUpdateResult? Parse(string line)
    {
        var parts = line.Split('\t');
        if (parts.Length < 6 || parts[0] != "done" || !Enum.TryParse<AppUpdateOutcome>(parts[2], out var outcome))
            return null;

        return new AppUpdateResult(
            parts[1], outcome, Empty(parts[4]), int.TryParse(parts[3], out var exit) ? exit : 0, Empty(parts[5]));
    }

    private static string Clean(string? text) => (text ?? "").Replace('\t', ' ').Replace('\n', ' ').Replace('\r', ' ');

    private static string? Empty(string text) => text.Length == 0 ? null : text;

    [GeneratedRegex(@"^[A-Za-z0-9][A-Za-z0-9.+_\-]{0,127}$")]
    private static partial Regex PackageId();
}
