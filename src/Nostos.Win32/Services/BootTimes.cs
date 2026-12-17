using System.Diagnostics;
using System.Globalization;
using System.Security.Principal;
using System.Xml.Linq;
using Microsoft.Win32;

namespace Nostos.Win32.Services;

/// <summary>How Windows came up.</summary>
public enum BootKind
{
    /// <summary>A real start: everything loaded from scratch.</summary>
    Full,

    /// <summary>Fast Startup: the kernel was resumed from a hibernation file, so drivers did not start fresh.</summary>
    FastStartup,

    /// <summary>Resumed from hibernation: the session itself was put back.</summary>
    Resume,
}

/// <summary>One start of Windows.</summary>
/// <param name="WindowsStartUtc">When the kernel started, as Windows recorded it.</param>
/// <param name="SignInUtc">When this account signed in afterwards, or null when it has not (or the log has rolled over).</param>
public sealed record BootRecord(DateTime WindowsStartUtc, DateTime? SignInUtc, BootKind Kind)
{
    /// <summary>From Windows starting to this account signing in, including any time the sign-in screen waited.</summary>
    public TimeSpan? ToSignIn => SignInUtc - WindowsStartUtc;
}

/// <summary>The recent starts of Windows, newest first, and how long the firmware took for the last one.</summary>
public sealed record BootTimeline(IReadOnlyList<BootRecord> Boots, double? FirmwareSeconds)
{
    public BootRecord? Last => Boots.Count > 0 ? Boots[0] : null;
}

/// <summary>
/// How long Windows takes to start, from the records Windows itself keeps and any account can read.
///
/// <para>The System event log says when the kernel started (Kernel-General 12, whose StartTime is
/// the kernel's own clock rather than when the log got round to writing it), how it started
/// (Kernel-Boot 27: a full start, Fast Startup or a resume) and when each account signed in
/// (Winlogon 7001). The firmware's own time before Windows is in the registry, where Task
/// Manager reads its "Last BIOS time".</para>
///
/// <para>Windows also keeps a more detailed boot log (Diagnostics-Performance), but only
/// administrators may read it and recent builds often leave it empty, so a page built on it would
/// be blank for most people most of the time. These records are always there.</para>
///
/// <para>The time to sign-in includes however long the sign-in screen waited for its PIN. That
/// is said where it is shown rather than guessed away.</para>
/// </summary>
public static class BootTimes
{
    private const string Query =
        "*[System[(Provider[@Name='Microsoft-Windows-Kernel-General'] and EventID=12)"
        + " or (Provider[@Name='Microsoft-Windows-Kernel-Boot'] and EventID=27)"
        + " or (Provider[@Name='Microsoft-Windows-Winlogon'] and EventID=7001)]]";

    /// <summary>Reads the last <paramref name="count"/> starts. Never throws; an unreadable log is an empty timeline.</summary>
    public static BootTimeline Read(int count = 10)
    {
        string? sid;
        try
        {
            sid = WindowsIdentity.GetCurrent().User?.Value;
        }
        catch (System.Security.SecurityException)
        {
            sid = null;
        }

        return Parse(QueryLog(count * 6), sid, FirmwareSeconds(), count);
    }

    /// <summary>The firmware's time before Windows on the last start, in seconds. Null when Windows has none.</summary>
    public static double? FirmwareSeconds()
    {
        try
        {
            using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Session Manager\Power");
            return key?.GetValue("FwPOSTTime") is int ms && ms > 0 ? ms / 1000.0 : null;
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException or IOException)
        {
            return null;
        }
    }

    private static string QueryLog(int events)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "wevtutil.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = System.Text.Encoding.UTF8,
        };
        foreach (var argument in new[] { "qe", "System", "/q:" + Query, $"/c:{events}", "/rd:true", "/f:xml" })
            start.ArgumentList.Add(argument);

        try
        {
            using var process = Process.Start(start);
            if (process is null)
                return "";
            _ = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit(10_000);
            return output;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return "";
        }
    }

    /// <summary>
    /// Turns wevtutil's events into starts. The events come as a run of <c>&lt;Event&gt;</c>
    /// elements with no root, in any order; each kernel start opens a boot, and the boot type and
    /// first sign-in of <paramref name="userSid"/> before the next start belong to it.
    /// </summary>
    public static BootTimeline Parse(string xml, string? userSid, double? firmwareSeconds, int count = 10)
    {
        var starts = new List<DateTime>();
        var kinds = new List<(DateTime At, BootKind Kind)>();
        var signIns = new List<DateTime>();

        XElement root;
        try
        {
            root = XElement.Parse("<Events>" + xml + "</Events>");
        }
        catch (System.Xml.XmlException)
        {
            return new BootTimeline([], firmwareSeconds);
        }

        foreach (var e in root.Elements().Where(e => e.Name.LocalName == "Event"))
        {
            var system = e.Elements().FirstOrDefault(x => x.Name.LocalName == "System");
            var provider = system?.Elements().FirstOrDefault(x => x.Name.LocalName == "Provider")?.Attribute("Name")?.Value;
            var id = system?.Elements().FirstOrDefault(x => x.Name.LocalName == "EventID")?.Value;
            var created = Time(system?.Elements().FirstOrDefault(x => x.Name.LocalName == "TimeCreated")?.Attribute("SystemTime")?.Value);
            var data = e.Descendants().Where(x => x.Name.LocalName == "Data")
                .GroupBy(x => x.Attribute("Name")?.Value ?? "")
                .ToDictionary(g => g.Key, g => g.First().Value);

            if (created is null)
                continue;

            switch (provider, id)
            {
                case ("Microsoft-Windows-Kernel-General", "12"):
                    starts.Add(Time(data.GetValueOrDefault("StartTime")) ?? created.Value);
                    break;
                case ("Microsoft-Windows-Kernel-Boot", "27"):
                    kinds.Add((created.Value, data.GetValueOrDefault("BootType") switch
                    {
                        "1" or "0x1" => BootKind.FastStartup,
                        "2" or "0x2" => BootKind.Resume,
                        _ => BootKind.Full,
                    }));
                    break;
                case ("Microsoft-Windows-Winlogon", "7001"):
                    if (userSid is null || string.Equals(data.GetValueOrDefault("UserSid"), userSid, StringComparison.OrdinalIgnoreCase))
                        signIns.Add(created.Value);
                    break;
            }
        }

        var ordered = starts.Distinct().OrderBy(s => s).ToList();
        var boots = new List<BootRecord>();
        for (var i = 0; i < ordered.Count; i++)
        {
            var from = ordered[i];
            var until = i + 1 < ordered.Count ? ordered[i + 1] : DateTime.MaxValue;

            // The boot type is written a moment after the kernel's start time, never before it.
            var kind = kinds.Where(k => k.At >= from.AddSeconds(-5) && k.At < until)
                .Select(k => (BootKind?)k.Kind).FirstOrDefault() ?? BootKind.Full;
            var signIn = signIns.Where(s => s >= from && s < until).Select(s => (DateTime?)s).Min();
            boots.Add(new BootRecord(from, signIn, kind));
        }

        boots.Reverse();
        return new BootTimeline([.. boots.Take(count)], firmwareSeconds);
    }

    /// <summary>
    /// The starts as the history keeps them. The firmware's time is known for the last start
    /// only, and <paramref name="programs"/> (what starts with Windows now) is given to it alone.
    /// </summary>
    public static IEnumerable<Nostos.Core.SystemCheck.BootSample> Samples(BootTimeline timeline, IReadOnlyList<string>? programs = null)
        => timeline.Boots.Select((b, i) => new Nostos.Core.SystemCheck.BootSample(
            b.WindowsStartUtc,
            b.Kind switch { BootKind.FastStartup => "fast", BootKind.Resume => "resume", _ => "full" },
            i == 0 ? timeline.FirmwareSeconds : null,
            b.ToSignIn is { } t && t > TimeSpan.Zero ? t.TotalSeconds : null,
            Programs: i == 0 ? programs : null));

    /// <summary>The programs set to start with Windows from the registry and the Startup folders, by name: what the history compares.</summary>
    public static IReadOnlyList<string> StartupPrograms()
    {
        try
        {
            return [.. StartupItems.List(tasksAndServices: false).Where(i => i.IsEnabled).Select(i => i.Name).Distinct().Order()];
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return [];
        }
    }

    private static DateTime? Time(string? text)
        => DateTime.TryParse(text, CultureInfo.InvariantCulture,
            DateTimeStyles.AdjustToUniversal | DateTimeStyles.AssumeUniversal, out var t)
            ? DateTime.SpecifyKind(t, DateTimeKind.Utc)
            : null;
}
