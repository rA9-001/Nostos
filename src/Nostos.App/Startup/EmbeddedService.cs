using System.Diagnostics;
using Nostos.Win32.ServiceControl;

namespace Nostos.App.Startup;

/// <summary>
/// The background service, for the one-file download, which carries it inside itself.
///
/// <para><b>Where it goes.</b> Into <c>C:\Program Files\Nostos</c>, which only administrators can
/// write. A service runs as LocalSystem, so whoever can replace its file can run anything as
/// LocalSystem; the download folder the app itself was started from is writable by the user and
/// by anything the user runs, and is not a place for it.</para>
///
/// <para><b>How.</b> The app starts a second copy of itself, elevated, with
/// <see cref="Argument"/>. That copy opens no window: it writes the carried service out, registers
/// it, starts it and exits. One administrator prompt, on first launch, and again only when an
/// update brings a different service.</para>
/// </summary>
internal static class EmbeddedService
{
    /// <summary>What the elevated copy of the app is started with.</summary>
    public const string Argument = "--setup-service";

    public const string ExeName = "Nostos.Service.exe";

    public static string InstallDirectory => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Nostos");

    public static string InstallPath => Path.Combine(InstallDirectory, ExeName);

    /// <summary>Whether this build carries the service. The one-file download does.</summary>
    public static bool IsCarried => CarriedFiles.Has(CarriedFiles.Service);

    /// <summary>Whether the installed copy is the one this build carries.</summary>
    public static bool IsCurrent() => CarriedFiles.IsCurrent(CarriedFiles.Service, InstallPath);

    /// <summary>
    /// The elevated half: writes the service out, registers it, starts it. Returns the exit code.
    /// Takes nothing from the caller but the account to admit on the control pipe; the paths are
    /// its own.
    /// </summary>
    public static int SetupElevated(string? allowedSid)
    {
        try
        {
            using var carried = CarriedFiles.Open(CarriedFiles.Service);
            if (carried is null)
                return 2;

            var target = InstallPath;
            var registered = ServiceInstaller.QueryBinaryPath();

            // The service holds its file open while it runs, and a service registered from some
            // other folder goes on running that build until it is stopped.
            var runningOurs = registered is not null && SamePath(registered, target);
            if (ServiceInstaller.QueryState() == ServiceState.Running
                && (!runningOurs || !CarriedFiles.SameAs(carried, target)))
            {
                ServiceInstaller.Stop();
                WaitWhile(() => ServiceInstaller.QueryState() is ServiceState.Running or ServiceState.Stopping);
            }

            if (!CarriedFiles.SameAs(carried, target))
                CarriedFiles.WriteTo(carried, target);

            ServiceInstaller.Install(target, allowedSid);
            ServiceInstaller.Start();
            return 0;
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Trace.WriteLine($"service setup failed: {e}");
            return 1;
        }
    }

    private static void WaitWhile(Func<bool> condition)
    {
        for (var i = 0; i < 40 && condition(); i++)
            Thread.Sleep(250);
    }

    private static bool SamePath(string left, string right)
    {
        try
        {
            return string.Equals(Path.GetFullPath(left), Path.GetFullPath(right), StringComparison.OrdinalIgnoreCase);
        }
        catch (ArgumentException)
        {
            return false;
        }
    }
}
