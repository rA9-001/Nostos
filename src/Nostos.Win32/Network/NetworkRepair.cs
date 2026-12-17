using System.Diagnostics;

namespace Nostos.Win32.Network;

/// <summary>The repairs, mildest first. Each one is what a technician would try at that point.</summary>
public enum RepairStep
{
    /// <summary>Forget every remembered DNS answer. Needs no rights.</summary>
    FlushDns,

    /// <summary>Ask the router for an address again (ipconfig /renew).</summary>
    RenewAddress,

    /// <summary>Switch the network card off and on, as unplugging the cable would.</summary>
    RestartAdapter,

    /// <summary>Reset Windows' network socket catalog (netsh winsock reset). Needs a restart.</summary>
    ResetWinsock,
}

/// <summary>
/// Carries out one repair step. Which step to take, and whether it worked, is decided by the
/// caller, which measures before and after.
///
/// Only Windows' own tools are used, with fixed arguments: ipconfig and netsh. The adapter is
/// named by Windows' own name for it, checked against the adapters that exist, never passed
/// through unchecked.
/// </summary>
public static class NetworkRepair
{
    /// <summary>Whether a step needs administrator rights, and so the service.</summary>
    public static bool NeedsElevation(RepairStep step) => step != RepairStep.FlushDns;

    public static (bool Ok, string Message) Run(RepairStep step, string? adapter)
    {
        switch (step)
        {
            case RepairStep.FlushDns:
                DnsServers.FlushCache();
                return (true, "DNS cache cleared");

            case RepairStep.RenewAddress:
                if (Known(adapter) is not { } renew)
                    return (false, "no such network adapter");
                return Tool("ipconfig.exe", ["/renew", renew], TimeSpan.FromSeconds(60));

            case RepairStep.RestartAdapter:
                if (Known(adapter) is not { } name)
                    return (false, "no such network adapter");

                var off = Tool("netsh.exe", ["interface", "set", "interface", $"name={name}", "admin=disabled"], TimeSpan.FromSeconds(20));
                if (!off.Ok)
                    return off;

                Thread.Sleep(3000);

                // Switching it back on is tried until it works: an adapter left off is the one
                // outcome worse than the problem this was meant to fix.
                (bool Ok, string Message) on = (false, "");
                for (var attempt = 0; attempt < 3 && !on.Ok; attempt++)
                {
                    on = Tool("netsh.exe", ["interface", "set", "interface", $"name={name}", "admin=enabled"], TimeSpan.FromSeconds(20));
                    if (!on.Ok)
                        Thread.Sleep(2000);
                }

                return on.Ok ? (true, $"{name} restarted") : (false, $"{name} was switched off and could not be switched on again: {on.Message}");

            case RepairStep.ResetWinsock:
                var reset = Tool("netsh.exe", ["winsock", "reset"], TimeSpan.FromSeconds(30));
                return reset.Ok ? (true, "network sockets reset; takes effect after a restart") : reset;

            default:
                return (false, "unknown repair");
        }
    }

    /// <summary>The adapter's name if Windows has an adapter by that name; null otherwise.</summary>
    private static string? Known(string? adapter)
    {
        if (string.IsNullOrWhiteSpace(adapter))
            return null;

        try
        {
            return System.Net.NetworkInformation.NetworkInterface.GetAllNetworkInterfaces()
                .Select(n => n.Name)
                .FirstOrDefault(n => string.Equals(n, adapter, StringComparison.OrdinalIgnoreCase));
        }
        catch (System.Net.NetworkInformation.NetworkInformationException)
        {
            return null;
        }
    }

    private static (bool Ok, string Message) Tool(string exe, string[] arguments, TimeSpan timeout)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, exe))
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
                return (false, $"{exe} did not start");
            var errors = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEnd();
            if (!process.WaitForExit(timeout))
            {
                try { process.Kill(); } catch (InvalidOperationException) { }
                return (false, $"{exe} did not finish");
            }

            var text = (output + errors.Result).Trim();
            return process.ExitCode == 0 ? (true, text) : (false, text.Length > 0 ? text : $"{exe} failed ({process.ExitCode})");
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return (false, e.Message);
        }
    }
}
