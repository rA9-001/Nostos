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

        if (!File.Exists(Path.Combine(install, "Nostos.exe")))
            return Refuse($"this service is not running from a Nostos installation ({install})");

        using var client = new UpdateClient();
        var status = await client.CheckAsync(ct).ConfigureAwait(false);

        if (status.Problem is { } problem)
            return Refuse($"could not check for updates: {problem}");

        if (ReleaseVersion.RefusalFor(current, status.Latest, request.Version) is { } refusal)
            return Refuse(refusal);

        var latest = status.Latest!;

        var folder = PrepareFolder();
        var installer = new UpdateInstaller(log);
        var (archive, refused) = await installer
            .DownloadVerifiedAsync(client, latest, UpdateSource.FolderAsset(latest.Version), folder, null, ct)
            .ConfigureAwait(false);

        if (archive is null)
            return Refuse(refused!);

        var staged = Path.Combine(folder, "staged");
        try
        {
            UpdateInstaller.Extract(archive, staged);
            File.Delete(archive);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
        {
            return Refuse($"could not unpack the update: {e.Message}");
        }

        var helper = Path.Combine(staged, "Nostos.Service.exe");
        if (!File.Exists(helper) || !File.Exists(Path.Combine(staged, "Nostos.exe")))
            return Refuse("the release archive does not contain a Nostos installation");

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
