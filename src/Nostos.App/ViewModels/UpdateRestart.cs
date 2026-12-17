using System.Diagnostics;
using Nostos.App.Startup;
using Nostos.Win32.ServiceControl;
using Nostos.Win32.Updates;

namespace Nostos.App.ViewModels;

/// <summary>
/// The last two steps of an update, behind an interface so a test can see them happen without a
/// service being replaced or a process being started.
/// </summary>
public interface IUpdateRestart
{
    /// <summary>One file or a folder with the service: which decides who does the swap.</summary>
    InstallKind Kind { get; }

    /// <summary>
    /// True for the one-file build whose background service is installed apart from it, in
    /// Program Files. That service is asked to update itself before the window swaps itself, so
    /// the window that starts next finds it already matching and has nothing to ask.
    /// </summary>
    bool UpdatesServiceFirst => false;

    /// <summary>
    /// Waits until the background service is running again as <paramref name="version"/>: the
    /// swap is done and the new files are in place. False when it has not happened in time.
    /// </summary>
    Task<bool> WaitForServiceAsync(Version version, CancellationToken ct);

    /// <summary>Starts the newly installed window. The caller then closes this one.</summary>
    bool Relaunch();
}

public sealed class LiveUpdateRestart : IUpdateRestart
{
    public static readonly LiveUpdateRestart Instance = new();

    /// <summary>A download is done before this starts; what is left is a stop, a copy and a start.</summary>
    private static readonly TimeSpan Patience = TimeSpan.FromMinutes(3);

    public InstallKind Kind => UpdateInstaller.Kind;

    public bool UpdatesServiceFirst
        => Kind == InstallKind.SingleFile && EmbeddedService.IsCarried && EmbeddedService.IsRegisteredHere();

    public async Task<bool> WaitForServiceAsync(Version version, CancellationToken ct)
    {
        var service = Bootstrapper.ServiceExecutable()
                      ?? Path.Combine(UpdateInstaller.InstallDirectory, "Nostos.Service.exe");
        var deadline = DateTime.UtcNow + Patience;

        while (DateTime.UtcNow < deadline)
        {
            await Task.Delay(TimeSpan.FromSeconds(1), ct).ConfigureAwait(false);

            if (ServiceInstaller.QueryState() == ServiceState.Running && InstalledVersion(service) is { } installed
                && installed >= version)
            {
                return true;
            }
        }

        return false;
    }

    private static Version? InstalledVersion(string path)
    {
        try
        {
            var info = FileVersionInfo.GetVersionInfo(path);
            return new Version(info.FileMajorPart, info.FileMinorPart, info.FileBuildPart, 0);
        }
        catch (FileNotFoundException)
        {
            // Between the old file going and the new one arriving.
            return null;
        }
    }

    public bool Relaunch()
    {
        var path = Environment.ProcessPath;
        if (path is null || !File.Exists(path))
            return false;

        try
        {
            Process.Start(new ProcessStartInfo(path) { UseShellExecute = false })?.Dispose();
            return true;
        }
        catch (System.ComponentModel.Win32Exception)
        {
            return false;
        }
    }
}
