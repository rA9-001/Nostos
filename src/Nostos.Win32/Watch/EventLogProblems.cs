using System.Diagnostics;
using System.Globalization;
using System.Xml.Linq;
using Nostos.Core.Watch;

namespace Nostos.Win32.Watch;

/// <summary>
/// Problems Windows records itself, read from its event log when the app opens: no watcher is
/// needed for these, because the record is there whether or not anything was running.
///
/// All of it is readable by an ordinary account: the Application and System logs, nothing from
/// the Security log. Each kind is a handful of well-known event ids:
/// <list type="bullet">
/// <item>Application Error 1000: a program crashed. Grouped per program per day, with the file it
/// crashed in most often that day and its exception code, which is what explains it.</item>
/// <item>WER-SystemErrorReporting 1001: Windows stopped with a blue screen, with its stop code.</item>
/// <item>Kernel-Power 41 / EventLog 6008: Windows did not shut down cleanly (power cut, power
/// button held, a freeze). One per incident, and none when a blue screen explains it.</item>
/// <item>Display 4101: the graphics driver stopped responding and was restarted.</item>
/// <item>disk 7, 51, 153 and Ntfs 55: a drive could not read or write. Grouped per day.</item>
/// <item>WindowsUpdateClient 20: an update failed to install.</item>
/// </list>
/// </summary>
public static class EventLogProblems
{
    public static readonly TimeSpan Window = TimeSpan.FromDays(14);

    private static string Since => $"TimeCreated[timediff(@SystemTime) <= {(long)Window.TotalMilliseconds}]";

    private static string ApplicationQuery => $"*[System[(Provider[@Name='Application Error'] and EventID=1000) and {Since}]]";

    private static string SystemQuery =>
        "*[System[("
        + "(Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001)"
        + " or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41)"
        + " or (Provider[@Name='EventLog'] and EventID=6008)"
        + " or (Provider[@Name='Display'] and EventID=4101)"
        + " or (Provider[@Name='disk'] and (EventID=7 or EventID=51 or EventID=153))"
        + " or (Provider[@Name='Ntfs'] and EventID=55)"
        + " or (Provider[@Name='Microsoft-Windows-WindowsUpdateClient'] and EventID=20)"
        + $") and {Since}]]";

    /// <summary>Never throws: a log that cannot be read is no problems found.</summary>
    public static IReadOnlyList<Problem> Read()
        => Parse(Query("Application", ApplicationQuery) + Query("System", SystemQuery));

    private static string Query(string log, string query)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "wevtutil.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = System.Text.Encoding.UTF8,
        };
        foreach (var argument in new[] { "qe", log, "/q:" + query, "/c:500", "/rd:true", "/f:xml" })
            start.ArgumentList.Add(argument);

        try
        {
            using var process = Process.Start(start);
            if (process is null)
                return "";
            _ = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit(15_000);
            return output;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return "";
        }
    }

    private sealed record LogEvent(string Provider, string Id, DateTime Utc, Dictionary<string, string> Data, IReadOnlyList<string> Unnamed);

    /// <summary>Turns wevtutil's events, in any order and with no root element, into problems.</summary>
    public static IReadOnlyList<Problem> Parse(string xml)
    {
        XElement root;
        try
        {
            root = XElement.Parse("<Events>" + xml + "</Events>");
        }
        catch (System.Xml.XmlException)
        {
            return [];
        }

        var events = new List<LogEvent>();
        foreach (var e in root.Elements().Where(e => e.Name.LocalName == "Event"))
        {
            var system = e.Elements().FirstOrDefault(x => x.Name.LocalName == "System");
            var provider = system?.Elements().FirstOrDefault(x => x.Name.LocalName == "Provider")?.Attribute("Name")?.Value;
            var id = system?.Elements().FirstOrDefault(x => x.Name.LocalName == "EventID")?.Value;
            var created = system?.Elements().FirstOrDefault(x => x.Name.LocalName == "TimeCreated")?.Attribute("SystemTime")?.Value;
            if (provider is null || id is null
                || !DateTime.TryParse(created, CultureInfo.InvariantCulture, DateTimeStyles.AdjustToUniversal | DateTimeStyles.AssumeUniversal, out var utc))
                continue;

            var data = e.Descendants().Where(x => x.Name.LocalName == "Data").ToList();
            events.Add(new LogEvent(
                provider, id, DateTime.SpecifyKind(utc, DateTimeKind.Utc),
                data.Where(d => d.Attribute("Name") is not null)
                    .GroupBy(d => d.Attribute("Name")!.Value)
                    .ToDictionary(g => g.Key, g => g.First().Value, StringComparer.OrdinalIgnoreCase),
                [.. data.Where(d => d.Attribute("Name") is null).Select(d => d.Value)]));
        }

        var problems = new List<Problem>();

        // Crashes: per program per day, so a program that crashed twenty times is one line.
        foreach (var group in events
                     .Where(e => e.Provider == "Application Error")
                     .GroupBy(e => (App: AppName(e), Day: e.Utc.ToLocalTime().Date)))
        {
            if (group.Key.App.Length == 0)
                continue;
            var (module, code) = group
                .Select(e => (Module: (e.Data.GetValueOrDefault("ModuleName") ?? (e.Unnamed.Count > 3 ? e.Unnamed[3] : "")).Trim(),
                              Code: (e.Data.GetValueOrDefault("ExceptionCode") ?? (e.Unnamed.Count > 6 ? e.Unnamed[6] : "")).Trim()))
                .GroupBy(x => x.Module, StringComparer.OrdinalIgnoreCase)
                .OrderByDescending(g => g.Count())
                .Select(g => g.First())
                .FirstOrDefault();
            problems.Add(new Problem(ProblemKinds.AppCrash, group.Min(e => e.Utc), group.Max(e => e.Utc),
                [group.Key.App, module ?? "", code ?? ""], group.Count()));
        }

        // Blue screens, with the stop code Windows reports.
        var blueScreens = events.Where(e => e.Provider == "Microsoft-Windows-WER-SystemErrorReporting").ToList();
        foreach (var e in blueScreens)
            problems.Add(new Problem(ProblemKinds.BlueScreen, e.Utc, e.Utc, [StopCode(e)]));

        // Unexpected shutdowns. Kernel-Power 41 is written on the next start; 6008 says the same
        // thing in other words, and a blue screen explains both, so each incident counts once.
        var shutdowns = events
            .Where(e => e.Provider is "Microsoft-Windows-Kernel-Power" or "EventLog")
            .OrderBy(e => e.Utc)
            .ToList();
        DateTime? last = null;
        foreach (var e in shutdowns)
        {
            if (last is { } previous && (e.Utc - previous).Duration() < TimeSpan.FromMinutes(10))
                continue;
            last = e.Utc;

            if (blueScreens.Any(b => (b.Utc - e.Utc).Duration() < TimeSpan.FromMinutes(15)))
                continue;
            if (e.Data.GetValueOrDefault("BugcheckCode") is { } code && code != "0")
                continue;

            var forced = e.Data.GetValueOrDefault("PowerButtonTimestamp") is { } pressed && pressed != "0";
            problems.Add(new Problem(ProblemKinds.Shutdown, e.Utc, e.Utc, [forced ? "button" : ""]));
        }

        // The graphics driver reset: the screen went black for a moment, or a game crashed with it.
        foreach (var e in events.Where(e => e.Provider == "Display"))
            problems.Add(new Problem(ProblemKinds.GpuReset, e.Utc, e.Utc, [e.Unnamed.FirstOrDefault() ?? e.Data.Values.FirstOrDefault() ?? ""]));

        // Drive errors: per day, since one bad sector can write hundreds of these.
        foreach (var group in events.Where(e => e.Provider is "disk" or "Ntfs").GroupBy(e => e.Utc.ToLocalTime().Date))
            problems.Add(new Problem(ProblemKinds.DiskErrors, group.Min(e => e.Utc), group.Max(e => e.Utc), [], group.Count()));

        // Failed updates, by title.
        foreach (var e in events.Where(e => e.Provider == "Microsoft-Windows-WindowsUpdateClient"))
            problems.Add(new Problem(ProblemKinds.UpdateFailed, e.Utc, e.Utc, [e.Data.GetValueOrDefault("updateTitle") ?? "", e.Data.GetValueOrDefault("errorCode") ?? ""]));

        return [.. problems.OrderByDescending(p => p.StartUtc)];
    }

    /// <summary>The crashed program's file name: named data on current Windows, the first value on older builds.</summary>
    private static string AppName(LogEvent e)
        => (e.Data.GetValueOrDefault("AppName") ?? e.Unnamed.FirstOrDefault() ?? "").Trim();

    /// <summary>"0x0000009f" from the report's first parameter, which reads "0x0000009f (0x...)".</summary>
    private static string StopCode(LogEvent e)
    {
        var text = e.Data.GetValueOrDefault("param1") ?? e.Unnamed.FirstOrDefault() ?? "";
        var space = text.IndexOf(' ', StringComparison.Ordinal);
        return (space > 0 ? text[..space] : text).Trim();
    }
}
