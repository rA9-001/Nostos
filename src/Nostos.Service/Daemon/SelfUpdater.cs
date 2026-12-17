using System.Diagnostics;
using System.Security.AccessControl;
using System.Security.Principal;
using Nostos.Core.Abstractions;
using Nostos.Core.Updates;
using Nostos.Ipc;
using Nostos.Win32.Updates;

namespace Nostos.Service.Daemon;

/// <summary>
/// Installs the latest Nostos release over this installation, app and service, without asking
/// anybody for administrator rights: the service already has them.
///
/// <para><b>What the caller decides, and what it does not.</b> The caller names a version and
/// nothing else. The service asks GitHub for the latest release itself, and goes ahead only when
/// that release is the version named, is newer than this service, and carries a checksum file
/// signed by the release key compiled into this build, with the folder archive matching it. So
/// the most anybody able to reach the pipe can do is install the newest genuine release a little
/// sooner than they would have; no path, address or file from the caller is ever used.</para>
///
/// <para><b>Where it unpacks.</b> Into a fresh folder under LocalSystem's own profile, which only
/// SYSTEM and administrators can write, and created with exactly that access. The verified
/// files cannot be swapped between the check and the copy by anybody who could not already
/// replace the service outright.</para>
///
/// <para><b>Two kinds of installation.</b> A folder install -- app and service side by side,
/// from the old zip -- is replaced whole from the release's folder archive, when it still has one.
/// The one-file download installs only the service, alone in <c>Program Files\Nostos</c>, and
/// the window updates itself. That service downloads the release's <c>Nostos.exe</c>, verified
/// the same way, and starts it with <c>--extract-service</c> to take out the service it carries:
/// a release it has just verified, run from a folder nobody else can write, so nothing is trusted
/// that the signature does not cover.</para>
///
/// <para><b>Replacing itself.</b> A service cannot overwrite the executable it is running, so the
/// last step is handed to the new build's own <c>Nostos.Service.exe apply-update</c>, started
/// from the verified folder: it stops this service, copies the new files over the installation,
/// and starts the service again. That process inherits this one's token, which is why nothing
/// asks. The answer to the caller goes out before the service stops.</para>
/// </summary>
public sealed class SelfUpdater(ILogSink log)
{
    /// <summary>LocalSystem's own local application data, which ordinary users cannot write.</summary>
    public static string StagingRoot => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Nostos", "self-update");

    public async Task<SelfUpdateResult> RunAsync(SelfUpdateRequest request, CancellationToken ct)
    {
        var current = UpdateClient.CurrentVersion();
        var install = Path.GetDirectoryName(Environment.ProcessPath!)!;
        var folderInstall = File.Exists(Path.Combine(install, "Nostos.exe"));

        if (!folderInstall && !SamePath(install, OneFileInstallDirectory))
            return Refuse($"this service is not running from a Nostos installation ({install})");

        using var client = new UpdateClient();
        var status = await client.CheckAsync(ct).ConfigureAwait(false);

        if (status.Problem is { } problem)
            return Refuse($"could not check for updates: {problem}");

        if (ReleaseVersion.RefusalFor(current, status.Latest, request.Version) is { } refusal)
            return Refuse(refusal);

        var latest = status.Latest!;

        var folder = PrepareFolder();
        var staged = Path.Combine(folder, "staged");
        var staging = folderInstall
            ? await StageFolderAsync(client, latest, folder, staged, ct).ConfigureAwait(false)
            : await StageServiceAsync(client, latest, folder, staged, ct).ConfigureAwait(false);

        if (staging is not null)
            return Refuse(staging);

        var helper = Path.Combine(staged, "Nostos.Service.exe");

        var start = new ProcessStartInfo(helper)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = staged,
        };
        start.ArgumentList.Add("apply-update");
        start.ArgumentList.Add(staged);
        start.ArgumentList.Add(install);

        try
        {
            Process.Start(start)?.Dispose();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return Refuse($"could not start the update: {e.Message}");
        }

        log.Info($"self-update: {latest.Version.ToString(3)} verified and unpacked; handing over to {helper}");
        return new SelfUpdateResult(true, $"installing {latest.Version.ToString(3)}; the service restarts in a moment");
    }

    /// <summary>Program Files\Nostos, where the one-file download installs the service.</summary>
    private static string OneFileInstallDirectory => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Nostos");

    /// <summary>The whole folder, from the release's archive. Null when it is staged.</summary>
    private async Task<string?> StageFolderAsync(
        UpdateClient client, ReleaseInfo latest, string folder, string staged, CancellationToken ct)
    {
        var name = UpdateSource.FolderAsset(latest.Version);
        if (latest.Asset(name) is null)
        {
            return $"release {latest.Tag} comes as one file only; download Nostos.exe from "
                   + UpdateSource.ReleasesPage + " once, and it keeps itself up to date from then on";
        }

        var (archive, refused) = await new UpdateInstaller(log)
            .DownloadVerifiedAsync(client, latest, name, folder, null, ct)
            .ConfigureAwait(false);

        if (archive is null)
            return refused;

        try
        {
            UpdateInstaller.Extract(archive, staged);
            File.Delete(archive);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
        {
            return $"could not unpack the update: {e.Message}";
        }

        return File.Exists(Path.Combine(staged, "Nostos.Service.exe")) && File.Exists(Path.Combine(staged, "Nostos.exe"))
            ? null
            : "the release archive does not contain a Nostos installation";
    }

    /// <summary>
    /// The service alone, taken out of the release's verified <c>Nostos.exe</c>. Null when it is
    /// staged.
    /// </summary>
    private async Task<string?> StageServiceAsync(
        UpdateClient client, ReleaseInfo latest, string folder, string staged, CancellationToken ct)
    {
        var (app, refused) = await new UpdateInstaller(log)
            .DownloadVerifiedAsync(client, latest, UpdateSource.PortableAsset, folder, null, ct)
            .ConfigureAwait(false);

        if (app is null)
            return refused;

        Directory.CreateDirectory(staged);
        var start = new ProcessStartInfo(app)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = folder,
        };
        start.ArgumentList.Add("--extract-service");
        start.ArgumentList.Add(staged);

        try
        {
            using var process = Process.Start(start);
            if (process is null)
                return "could not start the downloaded release";

            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(TimeSpan.FromMinutes(1));
            try
            {
                await process.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested)
            {
                try { process.Kill(); } catch (InvalidOperationException) { }
                return "the downloaded release did not hand over its service in time";
            }

            if (process.ExitCode != 0)
                return $"the downloaded release could not hand over its service (exit code {process.ExitCode})";
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return $"could not start the downloaded release: {e.Message}";
        }
        finally
        {
            try { File.Delete(app); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }

        return File.Exists(Path.Combine(staged, "Nostos.Service.exe"))
            ? null
            : "the downloaded release does not carry the background service";
    }

    private static bool SamePath(string left, string right)
        => string.Equals(
            Path.TrimEndingDirectorySeparator(Path.GetFullPath(left)),
            Path.TrimEndingDirectorySeparator(Path.GetFullPath(right)),
            StringComparison.OrdinalIgnoreCase);

    private SelfUpdateResult Refuse(string reason)
    {
        log.Warn($"self-update refused: {reason}");
        return new SelfUpdateResult(false, reason);
    }

    /// <summary>
    /// A new, empty folder that only SYSTEM and administrators can touch. Earlier updates'
    /// folders are removed first; one still in use by a finishing helper is left for next time.
    /// </summary>
    private static string PrepareFolder()
    {
        Directory.CreateDirectory(StagingRoot);
        foreach (var old in Directory.EnumerateDirectories(StagingRoot))
        {
            try
            {
                Directory.Delete(old, recursive: true);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
            }
        }

        var security = new DirectorySecurity();
        security.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
        foreach (var sid in new[] { WellKnownSidType.LocalSystemSid, WellKnownSidType.BuiltinAdministratorsSid })
        {
            security.AddAccessRule(new FileSystemAccessRule(
                new SecurityIdentifier(sid, null),
                FileSystemRights.FullControl,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit,
                PropagationFlags.None,
                AccessControlType.Allow));
        }

        var folder = new DirectoryInfo(Path.Combine(StagingRoot, Guid.NewGuid().ToString("n")));
        folder.Create(security);
        return folder.FullName;
    }
}
