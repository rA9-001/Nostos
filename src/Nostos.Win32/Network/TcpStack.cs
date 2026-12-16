using System.Diagnostics;
using Microsoft.Win32;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.Network;

/// <summary>
/// Windows' global TCP settings, read and set the way Windows' own tool does it: netsh.
///
/// These live in the network store as binary blobs, not as registry values a program could read
/// back, and the PowerShell route (Get-NetTCPSetting) costs two seconds of start-up a read. netsh
/// answers in a tenth of that. Its labels are translated on a non-English Windows, its values
/// are not -- they are the same keywords "set" takes -- so a line is found by its English label
/// and, failing that, by its place in the list, which has not moved since Windows 8.
/// </summary>
public static class TcpStack
{
    /// <summary>
    /// Values under Tcpip\Parameters that tuning tools wrote for Windows XP. Windows ignores most
    /// of them now; the rest pin a window size or packet lifetime that Windows would otherwise
    /// choose better. None exists on a clean install.
    /// </summary>
    public static readonly string[] LegacyValueNames =
    [
        "TcpWindowSize",
        "GlobalMaxTcpWindowSize",
        "DefaultTTL",
        "SackOpts",
        "TcpMaxDupAcks",
        "EnablePMTUDiscovery",
    ];

    public const string ParametersKey = @"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters";

    private static readonly Lock Gate = new();
    private static (DateTime At, TcpStackFacts Facts)? _cached;

    /// <summary>A read is reused for a few seconds: the Tweaks tab asks once per tweak.</summary>
    public static TcpStackFacts Read()
    {
        lock (Gate)
        {
            if (_cached is { } c && DateTime.UtcNow - c.At < TimeSpan.FromSeconds(5))
                return c.Facts;
        }

        var global = Lines(Netsh("int", "tcp", "show", "global"));
        var supplemental = Lines(Netsh("int", "tcp", "show", "supplemental", "template=internet"));

        var facts = new TcpStackFacts(
            AutoTuning: Find(global, "Receive Window Auto-Tuning Level", 1),
            CongestionProvider: Find(supplemental, "Congestion Control Provider", 2),
            Rss: Find(global, "Receive-Side Scaling State", 0) switch
            {
                "enabled" => true,
                "disabled" => false,
                _ => null,
            },
            LegacyValues: LegacyPresent());

        lock (Gate)
            _cached = (DateTime.UtcNow, facts);

        return facts;
    }

    /// <summary>Forget the last read, after a change.</summary>
    public static void Invalidate()
    {
        lock (Gate)
            _cached = null;
    }

    /// <summary>The legacy values present now. EnablePMTUDiscovery only counts when it turns discovery off.</summary>
    public static IReadOnlyList<string> LegacyPresent()
    {
        using var key = Registry.LocalMachine.OpenSubKey(ParametersKey, writable: false);
        if (key is null)
            return [];

        var present = new List<string>();
        foreach (var name in LegacyValueNames)
        {
            var value = key.GetValue(name);
            if (value is null)
                continue;
            if (name == "EnablePMTUDiscovery" && value is int on && on != 0)
                continue;
            present.Add(name);
        }

        return present;
    }

    /// <summary>"name : value" pairs, in order, from netsh's table. Lines without a colon are headings.</summary>
    public static IReadOnlyList<(string Label, string Value)> Lines(string? output)
    {
        if (output is null)
            return [];

        var lines = new List<(string, string)>();
        foreach (var raw in output.Split('\n'))
        {
            var colon = raw.LastIndexOf(':');
            if (colon <= 0)
                continue;

            var label = raw[..colon].Trim();
            var value = raw[(colon + 1)..].Trim();
            if (label.Length == 0 || value.Length == 0 || value.Contains(' '))
                continue;
            lines.Add((label, value.ToLowerInvariant()));
        }

        return lines;
    }

    /// <summary>The value for an English label, or the one at that place when the labels are translated.</summary>
    public static string? Find(IReadOnlyList<(string Label, string Value)> lines, string englishLabel, int position)
    {
        foreach (var (label, value) in lines)
        {
            if (label.Equals(englishLabel, StringComparison.OrdinalIgnoreCase))
                return value;
        }

        // English output that lacks the label means this Windows lacks the setting; only translated
        // output falls back to the place in the list.
        var english = lines.Any(l => l.Label.Contains("State", StringComparison.Ordinal)
                                     || l.Label.Contains("Provider", StringComparison.Ordinal)
                                     || l.Label.Contains("Window", StringComparison.Ordinal));
        return !english && position < lines.Count ? lines[position].Value : null;
    }

    public static void SetAutoTuning(string level) => Set(["int", "tcp", "set", "global", $"autotuninglevel={level}"]);

    public static void SetRss(bool on) => Set(["int", "tcp", "set", "global", $"rss={(on ? "enabled" : "disabled")}"]);

    public static void SetCongestion(string provider)
        => Set(["int", "tcp", "set", "supplemental", "template=internet", $"congestionprovider={provider}"]);

    private static void Set(string[] arguments)
    {
        var output = Netsh(arguments, out var exit);
        Invalidate();
        if (exit != 0)
            throw new InvalidOperationException($"netsh {string.Join(' ', arguments)} failed: {output?.Trim()}");
    }

    private static string? Netsh(params string[] arguments) => Netsh(arguments, out _);

    private static string? Netsh(string[] arguments, out int exit)
    {
        exit = -1;
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "netsh.exe"))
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
            using var process = Process.Start(start);
            if (process is null)
                return null;
            var errors = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit(10_000);
            exit = process.ExitCode;
            return output + errors.Result;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return null;
        }
    }
}
