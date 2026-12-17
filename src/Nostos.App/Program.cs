using System.Runtime.CompilerServices;
using Avalonia;
using Nostos.App.Startup;
using Nostos.Core;

namespace Nostos.App;

internal static class Program
{
    /// <summary>
    /// True for the one-file, ahead-of-time compiled build. Known when it is compiled, not
    /// guessed from what happens to be beside the executable.
    /// </summary>
#if SINGLE_FILE
    internal const bool IsSingleFileBuild = true;
#else
    internal const bool IsSingleFileBuild = false;
#endif

    [STAThread]
    public static int Main(string[] args)
    {
        // A copy started as administrator to update programs for the window, and nothing else.
        // Before anything else, because it opens no window and touches none of the app's data.
        if (args.Length >= 2 && args[0] == Nostos.Win32.Apps.WingetBatch.Argument)
        {
            Nostos.Win32.Apps.WingetBatch.RunAsync(args[1], args[2..]).GetAwaiter().GetResult();
            return 0;
        }

        // A copy started as administrator to install the background service this file carries
        // (see EmbeddedService). No window, and none of the app's data: it writes one file to
        // Program Files, registers it, starts it and leaves.
        if (args.Length >= 1 && args[0] == EmbeddedService.Argument)
            return EmbeddedService.SetupElevated(args.ElementAtOrDefault(1));

        // A downloaded, verified copy of a newer release, started by the background service to
        // hand over the service it carries. It writes that one file where it is told and leaves.
        if (args.Length >= 1 && args[0] == EmbeddedService.ExtractArgument)
            return EmbeddedService.Extract(args.ElementAtOrDefault(1));

        // Portable mode has to be decided before anything touches AppPaths, which is why it is
        // the first thing that happens. A folder containing "portable.txt" keeps its journal,
        // profiles and logs beside the executable instead of in %ProgramData%, so the whole
        // thing can live on a USB stick and carry its record of changes with it.
        //
        // A one-file build carries the service inside itself and installs like the folder one.
        // It stays portable where it already was: a copy from before it carried the service kept
        // its record of changes in a "data" folder beside itself, and that record is how those
        // changes are undone, so it is not left behind. And a one-file build made without the
        // service has nothing to install.
        var beside = AppContext.BaseDirectory;
        var portable = args.Contains("--portable", StringComparer.OrdinalIgnoreCase)
                       || File.Exists(Path.Combine(beside, "portable.txt"))
                       || (IsSingleFileBuild && (Directory.Exists(Path.Combine(beside, "data")) || !EmbeddedService.IsCarried));

        if (portable)
            AppPaths.UsePortableRoot(Path.Combine(AppContext.BaseDirectory, "data"));

        // Has to happen before any Avalonia code runs, because the first thing Avalonia does is
        // load Skia. In a single-file build the renderer lives inside this executable and needs
        // unpacking; in a folder build this finds the DLLs already there and does nothing.
        NativeAssets.Ensure();

        return Start(args);
    }

    // Kept separate and un-inlined so that no Avalonia type is touched -- and therefore no
    // native library is loaded -- until NativeAssets.Ensure has returned.
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static int Start(string[] args)
        => BuildAvaloniaApp().StartWithClassicDesktopLifetime(args);

    // Referenced by name by the Avalonia XAML previewer tooling.
    public static AppBuilder BuildAvaloniaApp()
        => AppBuilder.Configure<App>()
            // Detected rather than named. Wiring the three backends by hand (UseWin32, UseSkia,
            // UseHarfBuzz) was tried and measured at 2ms faster out of ~195ms, which is noise,
            // and it is a standing invitation to the failure it caused on the first attempt:
            // leaving out text shaping does not degrade, it throws before a window exists.
            .UsePlatformDetect()
            .LogToTrace();
}
