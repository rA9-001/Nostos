using System.Diagnostics;
using System.Globalization;
using System.Text;

namespace Nostos.Win32.Apps;

/// <summary>A data folder moved out of the way, and where it belongs.</summary>
public sealed record SetAside(string Original, string Saved);

/// <summary>
/// Keeps a program's data through removing and installing it again.
///
/// An uninstaller deletes what it considers its own, and some consider a great deal their own:
/// Docker Desktop's takes the disk image that holds every container and image. So before a
/// reinstall the program is closed and its data folders are moved aside, next to where they
/// were, under a name no uninstaller knows. After the install they are moved back.
///
/// Moved, not copied: on the same drive a move is a rename, instant and needing no free space,
/// and the data is never in two places to get out of step.
/// </summary>
public static class ReinstallGuard
{
    public const string SavedMark = ".nostos-saved-";
    private const string FreshMark = ".nostos-fresh-";

    private static string Profile => Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

    private static string[] Parents =>
    [
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "..", "LocalLow"),
    ];

    /// <summary>
    /// Folders named after a publisher rather than a program. "Microsoft Visual Studio Code"
    /// starts with "Microsoft", and %APPDATA%\Microsoft holds the state of Windows itself;
    /// moving it aside for a reinstall would break every other program that keeps data there.
    /// </summary>
    private static readonly HashSet<string> Publishers = new(StringComparer.OrdinalIgnoreCase)
    {
        "Microsoft", "Google", "Mozilla", "Adobe", "Apple", "Intel", "NVIDIA", "AMD", "Realtek",
        "Logitech", "Razer", "Corsair", "Steam", "Valve", "Epic", "Oracle", "Sun", "Packages",
        "Programs", "Temp", "Windows", "JetBrains", "Electronic", "Ubisoft", "Riot", "Blizzard",
        "Autodesk", "Dell", "Lenovo", "HP", "ASUS", "Acer", "Samsung", "Sony", "Canon", "Brother",
        "Mullvad", "Proton",
    };

    /// <summary>
    /// The folders in this account's profile that hold the program's data. Wider than the
    /// uninstaller's search on purpose: "Docker Desktop" keeps its data under "Docker" and
    /// ".docker". That is safe here and only here, because nothing found is deleted, only moved
    /// and put back -- and only for a first word that is not a publisher's name.
    /// </summary>
    public static IReadOnlyList<string> DataFolders(InstalledApp app)
    {
        var names = Leftovers.NameVariants(app.Name).Where(n => !Publishers.Contains(n)).ToList();
        if (FirstWord(app) is { } first)
            names.Add(first);

        var install = app.InstallLocation is { Length: > 0 } location ? Full(location) : null;
        var found = new List<string>();

        foreach (var name in names.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            foreach (var parent in Parents.Where(p => p.Length > 0))
                found.Add(Path.Combine(parent, name));

            found.Add(Path.Combine(Profile, "." + name.ToLowerInvariant().Replace(" ", "", StringComparison.Ordinal)));
        }

        return [.. found
            .Select(Full)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Where(Directory.Exists)
            // Never the program itself, and never a folder it is installed inside.
            .Where(f => install is null || !(Inside(f, install) || Inside(install, f)))];
    }

    /// <summary>
    /// Closes the program: its windows first, then whatever is left of it, and a WSL engine named
    /// after it (Docker Desktop's "docker-desktop"), which otherwise holds its disk image open.
    /// Returns what was closed, for the reader.
    /// </summary>
    public static async Task<IReadOnlyList<string>> CloseAsync(InstalledApp app)
    {
        var closed = new List<string>();
        var install = app.InstallLocation is { Length: > 0 } location ? Full(location) : null;

        if (install is not null)
        {
            var running = Process.GetProcesses().Where(p => PathOf(p) is { } path && Inside(path, install)).ToList();
            foreach (var process in running)
                process.CloseMainWindow();

            await Task.Delay(running.Count > 0 ? 3000 : 0).ConfigureAwait(false);

            foreach (var process in running)
            {
                try
                {
                    if (!process.HasExited)
                        process.Kill(entireProcessTree: true);
                    closed.Add(process.ProcessName);
                }
                catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception)
                {
                    // Gone already, or not ours to stop. A folder it holds will say so when moved.
                }
                finally
                {
                    process.Dispose();
                }
            }
        }

        if (FirstWord(app) is { } first)
        {
            foreach (var distro in await WslDistrosAsync().ConfigureAwait(false))
            {
                if (distro.Contains(first, StringComparison.OrdinalIgnoreCase))
                {
                    await RunAsync("wsl.exe", ["--terminate", distro]).ConfigureAwait(false);
                    closed.Add("WSL " + distro);
                }
            }
        }

        return [.. closed.Distinct(StringComparer.OrdinalIgnoreCase)];
    }

    /// <summary>
    /// Moves each folder aside, next to where it was. If one cannot be moved, everything already
    /// moved goes back and the exception says which, so nothing is left half done.
    /// </summary>
    public static IReadOnlyList<SetAside> SetAsideAll(IReadOnlyList<string> folders)
    {
        var stamp = DateTime.Now.ToString("yyyyMMdd-HHmmss", CultureInfo.InvariantCulture);
        var moved = new List<SetAside>();

        foreach (var folder in folders)
        {
            var saved = folder + SavedMark + stamp;
            try
            {
                Directory.Move(folder, saved);
                moved.Add(new SetAside(folder, saved));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                PutBackAll(moved);
                throw new IOException(folder, e);
            }
        }

        return moved;
    }

    /// <summary>
    /// Moves each folder back. One the installer has created meanwhile is moved aside and sent to
    /// the Recycle Bin, so the data that was there before wins and nothing is deleted for good.
    /// Returns the ones that could not be put back, which stay where they were saved.
    /// </summary>
    public static IReadOnlyList<SetAside> PutBackAll(IReadOnlyList<SetAside> moved)
    {
        var failed = new List<SetAside>();

        foreach (var item in moved)
        {
            try
            {
                if (Directory.Exists(item.Original))
                {
                    var fresh = item.Original + FreshMark + DateTime.Now.ToString("HHmmss", CultureInfo.InvariantCulture);
                    Directory.Move(item.Original, fresh);
                    RecycleBin.Send(fresh);
                }

                Directory.Move(item.Saved, item.Original);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                failed.Add(item);
            }
        }

        return failed;
    }

    /// <summary>
    /// Data set aside by a reinstall that never finished, a crash or a power cut in the middle,
    /// put back wherever its place is still free. Called before a check, so it heals itself.
    /// </summary>
    public static IReadOnlyList<string> Recover()
    {
        var recovered = new List<string>();
        foreach (var parent in Parents.Append(Profile).Where(Directory.Exists))
        {
            IEnumerable<string> saved;
            try
            {
                saved = Directory.EnumerateDirectories(parent, "*" + SavedMark + "*").ToList();
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                continue;
            }

            foreach (var folder in saved)
            {
                var original = folder[..folder.LastIndexOf(SavedMark, StringComparison.Ordinal)];
                if (Directory.Exists(original))
                    continue;

                try
                {
                    Directory.Move(folder, original);
                    recovered.Add(original);
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                {
                    // Left where it is; the next check tries again.
                }
            }
        }

        return recovered;
    }

    /// <summary>The program's first word when it names the program, not its publisher.</summary>
    private static string? FirstWord(InstalledApp app)
        => Leftovers.Clean(app.Name).Split(' ', StringSplitOptions.RemoveEmptyEntries) is [var first, _, ..]
           && first.Length >= 4 && !Publishers.Contains(first)
            ? first
            : null;

    private static string Full(string path) => Path.GetFullPath(path).TrimEnd('\\');

    private static bool Inside(string path, string folder)
    {
        var full = Full(path);
        return full.Equals(folder, StringComparison.OrdinalIgnoreCase)
               || full.StartsWith(folder + "\\", StringComparison.OrdinalIgnoreCase);
    }

    private static string? PathOf(Process process)
    {
        try
        {
            return process.MainModule?.FileName;
        }
        catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception or NotSupportedException)
        {
            return null;
        }
    }

    private static async Task<IReadOnlyList<string>> WslDistrosAsync()
    {
        var output = await RunAsync("wsl.exe", ["--list", "--quiet"], Encoding.Unicode).ConfigureAwait(false);
        return [.. output.Split('\n').Select(l => l.Trim('\r', '\0', ' ')).Where(l => l.Length > 0)];
    }

    private static async Task<string> RunAsync(string program, IReadOnlyList<string> arguments, Encoding? encoding = null)
    {
        var path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), program);
        if (!File.Exists(path))
            return "";

        var start = new ProcessStartInfo(path)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            StandardOutputEncoding = encoding ?? Encoding.UTF8,
        };
        foreach (var argument in arguments)
            start.ArgumentList.Add(argument);

        try
        {
            using var process = Process.Start(start);
            if (process is null)
                return "";
            var output = await process.StandardOutput.ReadToEndAsync().ConfigureAwait(false);
            await process.WaitForExitAsync().ConfigureAwait(false);
            return output;
        }
        catch (System.ComponentModel.Win32Exception)
        {
            return "";
        }
    }
}
