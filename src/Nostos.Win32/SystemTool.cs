using System.Diagnostics;
using System.Text;

namespace Nostos.Win32;

/// <summary>What a Windows tool printed, and how it ended. ExitCode is -1 when it did not finish in time.</summary>
public sealed record ToolResult(int ExitCode, string Output, string Error)
{
    public bool Ok => ExitCode == 0;
}

/// <summary>
/// Runs one of Windows' own command-line tools from System32 (wevtutil, schtasks, netsh, sc),
/// hidden, and reads what it printed. One place for the twenty lines every caller used to repeat:
/// both streams read so neither can fill up and stall the tool, a time limit, and never a throw
/// for a tool that is missing or will not start.
/// </summary>
public static class SystemTool
{
    /// <summary>Null when the tool could not be started at all.</summary>
    public static ToolResult? Run(string tool, IEnumerable<string> arguments, int timeoutMs = 15_000, Encoding? encoding = null)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, tool))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        if (encoding is not null)
            start.StandardOutputEncoding = encoding;
        foreach (var argument in arguments)
            start.ArgumentList.Add(argument);

        try
        {
            using var process = Process.Start(start);
            if (process is null)
                return null;

            var error = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            if (!process.WaitForExit(timeoutMs))
                return new ToolResult(-1, output, "");

            return new ToolResult(process.ExitCode, output, error.Result);
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return null;
        }
    }
}
