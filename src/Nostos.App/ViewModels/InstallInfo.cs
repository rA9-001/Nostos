using System.Diagnostics;
using Nostos.Core;
using Nostos.Core.Updates;
using Nostos.Win32.ServiceControl;
using Nostos.Win32.Updates;

namespace Nostos.App.ViewModels;

/// <summary>
/// A version as a build stamps it: the number, and the commit it was built from when known.
/// </summary>
/// <param name="Commit">The first seven characters of the commit, or null.</param>
public sealed record BuildVersion(Version Number, string? Commit)
{
    /// <summary>True for a local build, which is stamped 0.0.0 so it is never taken for a release.</summary>
    public bool IsDevelopment => Number == new Version(0, 0, 0, 0);

    public string NumberText => Number.ToString(3);

    /// <summary>
    /// Reads "0.4.0+454abefa7e00…" -- what .NET writes as a file's product version -- or a
    /// bare "0.4.0". Null when it is neither.
    /// </summary>
    public static BuildVersion? Parse(string? productVersion)
    {
        if (string.IsNullOrWhiteSpace(productVersion))
            return null;

        var text = productVersion.Trim();
        var plus = text.IndexOf('+');
        var number = plus >= 0 ? text[..plus] : text;
        var commit = plus >= 0 ? text[(plus + 1)..] : null;

        // A pre-release suffix such as "-beta" is not something releases carry, but it should
        // not make the whole version unreadable either.
        var dash = number.IndexOf('-');
        if (dash >= 0)
            number = number[..dash];

        if (!Version.TryParse(number, out var parsed))
            return null;

        return new BuildVersion(
            new Version(parsed.Major, parsed.Minor, Math.Max(parsed.Build, 0), 0),
            commit is { Length: >= 7 } ? commit[..7] : commit is { Length: > 0 } ? commit : null);
    }

    /// <summary>"0.4.0 (454abef)", or "0.4.0" without a commit.</summary>
    public override string ToString() => Commit is null ? NumberText : $"{NumberText} ({Commit})";
}

/// <summary>What the background service is, as far as this machine can say without asking it.</summary>
/// <param name="ExecutablePath">Where Windows will start it from. Null when it is not installed.</param>
/// <param name="Version">Read from that file. Null when it is missing or unreadable.</param>
/// <param name="FileExists">
/// Whether that file was there when this was read. Part of the snapshot rather than checked on
/// demand, so everything on the page describes the same moment.
/// </param>
public sealed record ServiceFacts(ServiceState State, string? ExecutablePath, BuildVersion? Version, bool FileExists = true)
{
    public bool IsInstalled => State != ServiceState.NotInstalled;

    /// <summary>Registered, but the file it points at is gone: it will fail at the next start.</summary>
    public bool IsOrphaned => IsInstalled && ExecutablePath is not null && !FileExists;
}

/// <summary>Everything worth knowing about the copy that is running, in one read.</summary>
/// <param name="ExecutablePath">This program's own file.</param>
/// <param name="Kind">The single-file build, or a folder build.</param>
/// <param name="ServiceBeside">
/// Whether the service executable sits beside this one. True for the folder download; false for
/// the single file, and for a development build's output folder.
/// </param>
/// <param name="IsPortable">True when its data lives beside it rather than in %ProgramData%.</param>
/// <param name="DataDirectory">Where its journal, settings and logs are.</param>
public sealed record InstallFacts(
    BuildVersion Version,
    string ExecutablePath,
    InstallKind Kind,
    bool ServiceBeside,
    bool IsPortable,
    string DataDirectory,
    ServiceFacts Service)
{
    public string InstallDirectory => Path.GetDirectoryName(ExecutablePath) ?? ExecutablePath;
}

/// <summary>Reads <see cref="InstallFacts"/>. An interface so the settings panel can be tested without a real install.</summary>
public interface IInstallInfo
{
    InstallFacts Read();
}

/// <summary>The real machine.</summary>
public sealed class LocalInstallInfo : IInstallInfo
{
    public static LocalInstallInfo Instance { get; } = new();

    public InstallFacts Read()
    {
        var executable = Environment.ProcessPath ?? Path.Combine(AppContext.BaseDirectory, "Nostos.exe");

        // The file's own version resource rather than the assembly's: it is the same number,
        // it carries the commit, and it is read the same way for the service's file below, so
        // the two can be compared like for like.
        var version = VersionOf(executable)
                      ?? new BuildVersion(UpdateClient.CurrentVersion(), null);

        return new InstallFacts(
            version,
            executable,
            Program.IsSingleFileBuild ? InstallKind.SingleFile : InstallKind.Folder,

            // What the updater goes by: whether there is a service here to stop and replace.
            UpdateInstaller.Kind == InstallKind.Folder,
            AppPaths.IsPortable,
            AppPaths.Root,
            ReadService());
    }

    private static ServiceFacts ReadService()
    {
        try
        {
            var state = ServiceInstaller.QueryState();
            if (state == ServiceState.NotInstalled)
                return new ServiceFacts(state, null, null);

            var path = ServiceInstaller.QueryBinaryPath();
            var exists = path is not null && File.Exists(path);
            return new ServiceFacts(state, path, exists ? VersionOf(path!) : null, exists);
        }
        catch
        {
            // Asking the service manager is a courtesy here. A machine that refuses it still
            // gets the rest of the page.
            return new ServiceFacts(ServiceState.Unknown, null, null);
        }
    }

    private static BuildVersion? VersionOf(string path)
    {
        try
        {
            return BuildVersion.Parse(FileVersionInfo.GetVersionInfo(path).ProductVersion);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }
}
