using System.Diagnostics;
using System.Globalization;
using System.Text;
using Microsoft.Win32;
using Nostos.Win32.Services;

namespace Nostos.Win32.Apps;

/// <summary>A program winget can update, as <c>winget upgrade</c> lists it.</summary>
/// <param name="Id">winget's package id, which is what an update is asked for by.</param>
/// <param name="ExplicitOnly">
/// Listed by winget apart, as needing to be named to be updated: mostly programs that update
/// themselves, where winget's update can get in the way of their own.
/// </param>
/// <param name="ForEveryone">
/// Installed for every user, so updating it needs administrator rights; otherwise installed for
/// one account, which winget will not update from a program running as administrator.
/// </param>
public sealed record AppUpdate(
    string Name, string Id, string Version, string Available, bool ExplicitOnly = false, bool ForEveryone = false);

/// <summary>How one update went.</summary>
public enum AppUpdateOutcome
{
    Updated,
    UpdatedNeedsRestart,

    Failed,
}

/// <param name="Message">
/// What went wrong: <c>in use:</c> and the programs holding it, <c>installer:</c> and the
/// installer's own code, <c>busy</c>, or what winget last said.
/// </param>
/// <param name="LogPath">The installer's log, where winget kept one.</param>
public sealed record AppUpdateResult(
    string Id, AppUpdateOutcome Outcome, string? Message = null, int ExitCode = 0, string? LogPath = null)
{
    public bool Succeeded => Outcome is not AppUpdateOutcome.Failed;
}

/// <summary>
/// Windows' own package manager, run as a program.
///
/// Its command line rather than its COM interface: the interface needs WinRT projections this
/// ahead-of-time compiled program does not carry, and the command line is what winget documents
/// and keeps stable. The output is asked for in English, so the table can be read whatever language
/// Windows speaks.
/// </summary>
public static partial class Winget
{
    private const string Package = "Microsoft.DesktopAppInstaller_";
    private const string Publisher = "_8wekyb3d8bbwe";

    /// <summary>
    /// winget.exe inside its own package, where only an administrator can write.
    ///
    /// Not the winget on the PATH, which is a link in a folder the user owns. Started from a
    /// program running as administrator, that would run whatever the user's account had put there
    /// with the administrator's rights. The link is used only by a program that has none to lend.
    /// </summary>
    public static string? FindExecutable()
    {
        using (var root = Registry.CurrentUser.OpenSubKey(
            @"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages"))
        {
            var packaged = root?.GetSubKeyNames()
                .Where(n => n.StartsWith(Package, StringComparison.OrdinalIgnoreCase)
                            && n.EndsWith(Publisher, StringComparison.OrdinalIgnoreCase)
                            && n.Contains("_x64_", StringComparison.OrdinalIgnoreCase))
                .Select(n =>
                {
                    using var key = root.OpenSubKey(n);
                    return key?.GetValue("PackageRootFolder") as string;
                })
                .Where(folder => folder is not null && folder.StartsWith(
                    Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), StringComparison.OrdinalIgnoreCase))
                .Select(folder => Path.Combine(folder!, "winget.exe"))
                .Where(File.Exists)
                .OrderByDescending(p => p, StringComparer.OrdinalIgnoreCase)
                .FirstOrDefault();

            if (packaged is not null)
                return packaged;
        }

        if (WindowsPrivilegeCheck.Instance.IsElevated)
            return null;

        var link = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Microsoft", "WindowsApps", "winget.exe");
        return File.Exists(link) ? link : null;
    }

    public static bool IsAvailable => FindExecutable() is not null;

    /// <summary>What winget can update. Asks winget's own source only, which is the one it checks the files of.</summary>
    public static async Task<IReadOnlyList<AppUpdate>> ListAsync(CancellationToken ct = default)
    {
        var (exit, output) = await RunAsync(
            ["upgrade", "--source", "winget", "--accept-source-agreements", "--disable-interactivity", "--output-locale", "en-US"],
            ct).ConfigureAwait(false);

        var found = ParseUpgrades(output);

        // Asked again for the ones installed for every user: winget says the scope only when
        // asked for it, and which ones need administrator rights decides how each is updated.
        var (_, machine) = await RunAsync(
            ["upgrade", "--source", "winget", "--scope", "machine", "--accept-source-agreements",
                "--disable-interactivity", "--output-locale", "en-US"],
            ct).ConfigureAwait(false);
        var everyone = ParseUpgrades(machine).Select(u => u.Id).ToHashSet(StringComparer.OrdinalIgnoreCase);
        found = [.. found.Select(u => u with { ForEveryone = everyone.Contains(u.Id) })];

        if (found.Count == 0 && exit != 0 && !output.Contains("No installed package", StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException(LastLine(output) ?? $"winget stopped with code 0x{exit:X8}");

        return found;
    }

    /// <summary>How a program is updated.</summary>
    public const string WindowPrefix = "window:";

    /// <summary>Removed and installed again, for an installed edition winget cannot update in place.</summary>
    public const string ReplacePrefix = "replace:";

    /// <summary>Installed new, in the scope this process's rights say: see <see cref="InstallAsync"/>.</summary>
    public const string InstallPrefix = "install:";

    /// <summary>Installed from the Microsoft Store, by its Store id: Windows' own apps come back this way.</summary>
    public const string StorePrefix = "store:";

    /// <summary>The package id in a request, without how it is to be done.</summary>
    public static string IdOf(string request)
        => request.StartsWith(WindowPrefix, StringComparison.Ordinal) ? request[WindowPrefix.Length..]
            : request.StartsWith(ReplacePrefix, StringComparison.Ordinal) ? request[ReplacePrefix.Length..]
            : request.StartsWith(InstallPrefix, StringComparison.Ordinal) ? request[InstallPrefix.Length..]
            : request.StartsWith(StorePrefix, StringComparison.Ordinal) ? request[StorePrefix.Length..]
            : request;

    private static readonly string[] Agreements =
        ["--accept-source-agreements", "--disable-interactivity", "--output-locale", "en-US"];

    /// <summary>
    /// Updates one program: silently, or with <see cref="WindowPrefix"/> showing its installer's own
    /// window, or with <see cref="ReplacePrefix"/> removing it and installing the new version.
    /// </summary>
    public static async Task<AppUpdateResult> UpdateAsync(string request, CancellationToken ct = default)
    {
        var id = IdOf(request);

        if (request.StartsWith(ReplacePrefix, StringComparison.Ordinal))
            return await ReplaceAsync(id, ct).ConfigureAwait(false);

        if (request.StartsWith(InstallPrefix, StringComparison.Ordinal))
            return await InstallAsync(id, ct).ConfigureAwait(false);

        if (request.StartsWith(StorePrefix, StringComparison.Ordinal))
        {
            var (code, text) = await RunAsync(
                ["install", "--id", id, "--exact", "--source", "msstore", "--silent", "--accept-package-agreements", .. Agreements],
                ct).ConfigureAwait(false);
            return Interpret(id, code, text, ReadLog);
        }

        var quiet = request.StartsWith(WindowPrefix, StringComparison.Ordinal) ? "--interactive" : "--silent";
        var (exit, output) = await RunAsync(
            ["upgrade", "--id", id, "--exact", "--source", "winget", quiet, "--accept-package-agreements", .. Agreements],
            ct).ConfigureAwait(false);

        var result = Interpret(id, exit, output, ReadLog);
        if (result.Message != "technology" || await MsiEditionAsync(id, ct).ConfigureAwait(false) is not { } msi)
            return result;

        // The installed copy is the MSI edition, and winget matched it to the other one. Its MSI
        // edition is a separate package that winget does not link to the installed copy, but
        // installing it over the older MSI is Windows Installer's own in-place upgrade: the old
        // version is replaced, nothing is removed first, and settings stay where they are.
        //
        // In the scope the installed copy has, or the upgrade would be a second copy beside it.
        // Programs installed for every user are only ever updated from a process with
        // administrator rights here, and the others only from one without, so the rights this
        // process has say which.
        var scope = WindowsPrivilegeCheck.Instance.IsElevated ? "machine" : "user";
        var (upgraded, upgradeOutput) = await RunAsync(
            ["install", "--id", msi, "--exact", "--source", "winget", "--scope", scope, quiet,
                "--accept-package-agreements", .. Agreements],
            ct).ConfigureAwait(false);

        var through = Interpret(id, upgraded, upgradeOutput, ReadLog);
        return through.Succeeded ? through : result;
    }

    /// <summary>
    /// Installs a program the way it can be looked after: from winget's own source, by exact id,
    /// so winget recognises it again for every update, and for every user from a process with
    /// administrator rights or for this account from one without. The window sends a program here
    /// with the rights its scope needs, so the rights decide the scope, as they do for updates.
    /// </summary>
    private static async Task<AppUpdateResult> InstallAsync(string id, CancellationToken ct)
    {
        var scope = WindowsPrivilegeCheck.Instance.IsElevated ? "machine" : "user";
        var (exit, output) = await RunAsync(
            ["install", "--id", id, "--exact", "--source", "winget", "--scope", scope, "--silent",
                "--accept-package-agreements", .. Agreements],
            ct).ConfigureAwait(false);

        return Interpret(id, exit, output, ReadLog);
    }

    /// <summary>The winget ids of everything installed that winget knows, whichever way it got there.</summary>
    public static async Task<IReadOnlySet<string>> InstalledIdsAsync(CancellationToken ct = default)
    {
        var (_, output) = await RunAsync(["list", "--source", "winget", .. Agreements], ct).ConfigureAwait(false);
        return ParseTable(output).Select(r => r.Id).ToHashSet(StringComparer.OrdinalIgnoreCase);
    }

    /// <summary>What winget's own source has for a few words.</summary>
    public static async Task<IReadOnlyList<(string Name, string Id)>> SearchAsync(string query, CancellationToken ct = default)
    {
        var (_, output) = await RunAsync(["search", "--query", query, "--source", "winget", .. Agreements], ct).ConfigureAwait(false);
        return ParseTable(output);
    }

    /// <summary>Whether the program has an installer for every user. winget says plainly when it does not.</summary>
    public static async Task<bool> ForEveryoneAsync(string id, CancellationToken ct = default)
    {
        var (_, output) = await RunAsync(
            ["show", "--id", id, "--exact", "--source", "winget", "--scope", "machine", .. Agreements], ct).ConfigureAwait(false);
        return !output.Contains("No applicable installer", StringComparison.OrdinalIgnoreCase)
               && output.Contains("Installer", StringComparison.Ordinal);
    }

    /// <summary>
    /// The MSI edition some publishers put beside the ordinary one, under the same id with ".MSI"
    /// after it (ImageGlass, for one). Null when there is none.
    /// </summary>
    private static async Task<string?> MsiEditionAsync(string id, CancellationToken ct)
    {
        var candidate = id + ".MSI";
        var (_, output) = await RunAsync(
            ["search", "--id", candidate, "--exact", "--source", "winget", .. Agreements], ct).ConfigureAwait(false);

        return ParseTable(output).Any(row => string.Equals(row.Id, candidate, StringComparison.OrdinalIgnoreCase))
            ? candidate
            : null;
    }

    /// <summary>
    /// Removes the installed edition and installs the new one. Only ever asked for by name on a
    /// program winget refused to update in place, and the install is not tried if the removal
    /// failed, so a program is never left gone because the first half went wrong.
    /// </summary>
    private static async Task<AppUpdateResult> ReplaceAsync(string id, CancellationToken ct)
    {
        var (removed, removeOutput) = await RunAsync(
            ["uninstall", "--id", id, "--exact", "--silent", .. Agreements], ct).ConfigureAwait(false);
        if (removed != 0)
            return Interpret(id, removed, removeOutput, ReadLog);

        var (exit, output) = await RunAsync(
            ["install", "--id", id, "--exact", "--source", "winget", "--silent", "--accept-package-agreements", .. Agreements],
            ct).ConfigureAwait(false);

        var result = Interpret(id, exit, output, ReadLog);
        return result.Succeeded ? result : result with { Message = "removed:" + result.Message };
    }

    private static string? ReadLog(string path)
    {
        try
        {
            return File.Exists(path) ? File.ReadAllText(path) : null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    /// <summary>winget's exit code, and the last thing it said, as an outcome.</summary>
    /// <param name="readLog">
    /// Reads the installer's own log. The useful reason is often only there: an installer that
    /// stops because the program is open says which processes, and winget only says it failed.
    /// </param>
    public static AppUpdateResult Interpret(string id, int exit, string output, Func<string, string?>? readLog = null)
    {
        var logPath = LogPath().Match(output) is { Success: true } found ? found.Groups[1].Value.Trim() : null;

        switch (unchecked((uint)exit))
        {
            case 0:
                return new AppUpdateResult(id, AppUpdateOutcome.Updated, null, exit);
            case 0x8A150109 or 0x8A15010A:
                return new AppUpdateResult(id, AppUpdateOutcome.UpdatedNeedsRestart, null, exit);
            case 0x8A15002B:
                // "No applicable upgrade": winget lists a newer version, but none of its
                // installers fits this copy, most often because the newer one only installs for
                // every user and this copy is installed for one account. Not a success: nothing
                // was installed.
                return new AppUpdateResult(id, AppUpdateOutcome.Failed, "notapplicable", exit);
            case 0x8A150101:
                return new AppUpdateResult(id, AppUpdateOutcome.Failed, "in use:", exit, logPath);
            case 0x8A150102:
                return new AppUpdateResult(id, AppUpdateOutcome.Failed, "busy", exit, logPath);
            case 0x8A15008E:
                return new AppUpdateResult(id, AppUpdateOutcome.Failed, "technology", exit, logPath);
        }

        if (logPath is not null && readLog?.Invoke(logPath) is { } log && InUse(log) is { Count: > 0 } holders)
            return new AppUpdateResult(id, AppUpdateOutcome.Failed, "in use:" + string.Join(", ", holders), exit, logPath);

        if (InstallerCode().Match(output) is { Success: true } code)
            return new AppUpdateResult(id, AppUpdateOutcome.Failed, "installer:" + code.Groups[1].Value, exit, logPath);

        return new AppUpdateResult(id, AppUpdateOutcome.Failed, LastLine(output) ?? $"0x{exit:X8}", exit, logPath);
    }

    /// <summary>
    /// The programs an installer says are holding its files. Inno Setup lists them under "The
    /// following process(es) use", one "name.exe (PID n)" a line.
    /// </summary>
    public static IReadOnlyList<string> InUse(string log)
    {
        var at = log.LastIndexOf("process(es) use", StringComparison.OrdinalIgnoreCase);
        return at < 0
            ? []
            : [.. ProcessName().Matches(log[at..Math.Min(log.Length, at + 4000)])
                .Select(m => m.Groups[1].Value)
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .Take(6)];
    }

    [System.Text.RegularExpressions.GeneratedRegex(@"Installer log is available at:\s*(.+?\.log)", System.Text.RegularExpressions.RegexOptions.IgnoreCase)]
    private static partial System.Text.RegularExpressions.Regex LogPath();

    [System.Text.RegularExpressions.GeneratedRegex(@"Installer failed with exit code:\s*(-?\d+)", System.Text.RegularExpressions.RegexOptions.IgnoreCase)]
    private static partial System.Text.RegularExpressions.Regex InstallerCode();

    [System.Text.RegularExpressions.GeneratedRegex(@"([\w.\-]+\.exe) \(PID \d+\)", System.Text.RegularExpressions.RegexOptions.IgnoreCase)]
    private static partial System.Text.RegularExpressions.Regex ProcessName();

    /// <summary>
    /// The tables in <c>winget upgrade</c>'s output.
    ///
    /// Read by column position, the way winget lays them out: a name can hold spaces, and so can a
    /// version ("&lt; 5.5.3"). Positions count screen cells rather than characters, because a
    /// name in Chinese or Japanese takes two cells a character and pads the rest to match.
    /// </summary>
    public static IReadOnlyList<AppUpdate> ParseUpgrades(string output)
    {
        var lines = Lines(output);
        var found = new List<AppUpdate>();
        var explicitOnly = false;

        for (var i = 0; i < lines.Count - 1; i++)
        {
            if (lines[i].Contains("explicit targeting", StringComparison.OrdinalIgnoreCase))
                explicitOnly = true;

            if (!IsRule(lines[i + 1]) || Columns(lines[i]) is not { } columns)
                continue;

            for (i += 2; i < lines.Count; i++)
            {
                var line = lines[i];
                if (Cells(line) <= columns.Available)
                    break;

                var id = Slice(line, columns.Id, columns.Version);
                if (id.Length == 0 || id.EndsWith('…') || id.Contains(' ', StringComparison.Ordinal))
                    continue;

                found.Add(new AppUpdate(
                    Slice(line, 0, columns.Id),
                    id,
                    Slice(line, columns.Version, columns.Available),
                    Slice(line, columns.Available, columns.Source ?? int.MaxValue),
                    explicitOnly));
            }

            i--;
        }

        return found;
    }

    private sealed record ColumnStarts(int Id, int Version, int Available, int? Source);

    /// <summary>The Name and Id columns of any winget table, <c>search</c>'s included, which has no Available column.</summary>
    public static IReadOnlyList<(string Name, string Id)> ParseTable(string output)
    {
        var lines = Lines(output);
        for (var i = 0; i < lines.Count - 1; i++)
        {
            var header = lines[i];
            var at = header.IndexOf(" Id", StringComparison.Ordinal);
            if (!header.StartsWith("Name", StringComparison.Ordinal) || at < 0 || !IsRule(lines[i + 1]))
                continue;

            var idStart = Cells(header[..(at + 1)]);
            var next = header.IndexOf(' ', at + 3) is var gap and >= 0 ? header.Length - header[gap..].TrimStart().Length : -1;
            var idEnd = next > 0 ? Cells(header[..next]) : int.MaxValue;

            return [.. lines.Skip(i + 2)
                .TakeWhile(l => Cells(l) > idStart)
                .Select(l => (Slice(l, 0, idStart), Slice(l, idStart, idEnd)))];
        }

        return [];
    }

    private static ColumnStarts? Columns(string header)
    {
        int? Start(string word)
        {
            var at = header.IndexOf(" " + word, StringComparison.Ordinal);
            return at < 0 ? null : Cells(header[..(at + 1)]);
        }

        if (!header.StartsWith("Name", StringComparison.Ordinal)
            || Start("Id") is not { } id || Start("Version") is not { } version || Start("Available") is not { } available)
        {
            return null;
        }

        return new ColumnStarts(id, version, available, Start("Source"));
    }

    private static bool IsRule(string line) => line.Length > 10 && line.Trim().All(c => c == '-');

    /// <summary>The text between two cell positions, trimmed.</summary>
    private static string Slice(string line, int from, int to)
    {
        var text = new StringBuilder();
        var cell = 0;
        foreach (var rune in line.EnumerateRunes())
        {
            if (cell >= from && cell < to)
                text.Append(rune.ToString());
            cell += Width(rune);
        }

        return text.ToString().Trim();
    }

    private static int Cells(string text) => text.EnumerateRunes().Sum(Width);

    /// <summary>Two cells for the wide characters of East Asian scripts, one for everything else.</summary>
    private static int Width(Rune rune) => rune.Value switch
    {
        >= 0x1100 and <= 0x115F or >= 0x2E80 and <= 0xA4CF or >= 0xAC00 and <= 0xD7A3 or >= 0xF900 and <= 0xFAFF
            or >= 0xFE30 and <= 0xFE4F or >= 0xFF00 and <= 0xFF60 or >= 0xFFE0 and <= 0xFFE6 or >= 0x1F300 and <= 0x1FAFF
            or >= 0x20000 and <= 0x3FFFD => 2,
        _ => 1,
    };

    /// <summary>
    /// The output as lines, with winget's progress drawing taken out: it redraws a spinner and a
    /// bar in place with carriage returns and backspaces, and only the last state of a line counts.
    /// </summary>
    private static List<string> Lines(string output) =>
    [
        .. output.Replace("\r\n", "\n", StringComparison.Ordinal)
            .Split('\n')
            .Select(line => line.Split('\r')[^1])
            .Select(line => line.Contains('\b', StringComparison.Ordinal) ? "" : line.TrimEnd())
            .Where(line => !line.All(c => c is '-' or '\\' or '|' or '/' or ' ') || IsRule(line)),
    ];

    private static readonly string[] Noise = ["Installer log is available", "Found ", "This application is licensed", "Microsoft is not responsible", "Downloading ", "Successfully verified", "Starting package", "█", "▒"];

    /// <summary>The last thing winget said that is not progress, for a failure's reason.</summary>
    private static string? LastLine(string output) => Lines(output)
        .Select(l => l.Trim())
        .LastOrDefault(l => l.Length > 3 && !Noise.Any(n => l.Contains(n, StringComparison.Ordinal)));

    private static async Task<(int Exit, string Output)> RunAsync(IReadOnlyList<string> arguments, CancellationToken ct)
    {
        var executable = FindExecutable()
            ?? throw new InvalidOperationException("winget is not installed");

        var start = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        foreach (var argument in arguments)
            start.ArgumentList.Add(argument);

        using var process = Process.Start(start) ?? throw new InvalidOperationException("winget did not start");
        var output = process.StandardOutput.ReadToEndAsync(CancellationToken.None);
        var errors = process.StandardError.ReadToEndAsync(CancellationToken.None);

        try
        {
            await process.WaitForExitAsync(ct).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            try
            {
                process.Kill(entireProcessTree: true);
            }
            catch (InvalidOperationException)
            {
                // Finished in the meantime.
            }

            throw;
        }

        return (process.ExitCode, (await output.ConfigureAwait(false)) + "\n" + (await errors.ConfigureAwait(false)));
    }

    /// <summary>For a version written the way winget writes them, so the table can show it as such.</summary>
    public static string Version(string text) => text.Equals("Unknown", StringComparison.OrdinalIgnoreCase)
        ? "?"
        : text.ToString(CultureInfo.InvariantCulture);
}
