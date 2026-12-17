using System.Diagnostics;
using System.IO.Enumeration;
using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.Win32;
using Nostos.Win32.SystemCheck;

namespace Nostos.Win32.Games;

/// <summary>One game, as the launcher that installed it describes it.</summary>
/// <param name="Id">"steam:1172470", "epic:Fortnite", "gog:1207658924", "ubisoft:4", "custom:C:\...\game.exe".</param>
/// <param name="Launcher">"Steam", "Epic", "GOG", "Ubisoft", or "Added" for one picked by hand.</param>
/// <param name="Executable">
/// The program the launcher says it starts, when it says. Steam never does, and Epic and GOG
/// often name a launcher rather than the game; see <see cref="InstalledGames.Candidates"/>.
/// </param>
/// <param name="SizeBytes">From the launcher's own record; 0 when it does not keep one.</param>
/// <param name="LastPlayedUtc">When it was last played, for launchers that record it (Steam); null otherwise or never.</param>
public sealed record InstalledGame(
    string Id,
    string Name,
    string Launcher,
    string Folder,
    string? Executable,
    long SizeBytes,
    DateTime? LastPlayedUtc = null);

/// <summary>A program in a game's folder that might be the game, and how likely.</summary>
public sealed record ExecutableCandidate(string Path, long SizeBytes, int Score);

/// <summary>
/// The games on this machine, read from the launchers' own records.
///
/// <para>What it reads: Steam's library list and its <c>appmanifest_*.acf</c> files, Epic's
/// <c>.item</c> manifests, GOG Galaxy's and Ubisoft Connect's registry keys. What it cannot see:
/// launchers that keep no readable record -- Battle.net, the EA app, Riot -- and games copied in
/// by hand. Those are added by picking their program, and remembered.</para>
///
/// <para>Nothing here is written, and nothing needs privilege.</para>
/// </summary>
public static partial class InstalledGames
{
    public static IReadOnlyList<InstalledGame> List(IEnumerable<string>? added = null)
    {
        var games = new List<InstalledGame>();
        games.AddRange(Safe(Steam));
        games.AddRange(Safe(Epic));
        games.AddRange(Safe(Gog));
        games.AddRange(Safe(Ubisoft));
        games.AddRange(Safe(FromInstalledPrograms));

        foreach (var exe in added ?? [])
        {
            if (Added(exe) is { } game)
                games.Add(game);
        }

        // One row per folder: a game bought twice, or added by hand after a launcher already
        // listed it, is still one game. The launcher's record wins over a hand-added one.
        // Paths are put in the case they have on disk: Steam records its own in lower case, and
        // Windows keys the per-program settings by the path as written.
        return games
            .Select(g => g with { Folder = TrueCase(g.Folder), Executable = g.Executable is { } e ? TrueCase(e) : null })
            .GroupBy(g => g.Folder.TrimEnd('\\'), StringComparer.OrdinalIgnoreCase)
            .Select(g => g.OrderBy(x => x.Launcher == "Added" ? 1 : 0).First())
            .OrderBy(g => g.Name, StringComparer.CurrentCultureIgnoreCase)
            .ToList();
    }

    private static IEnumerable<InstalledGame> Safe(Func<IEnumerable<InstalledGame>> read)
    {
        try
        {
            return read().ToList();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return [];
        }
    }

    // ------------------------------------------------------------------ Steam

    /// <summary>Steam's tools that install like games and are not: runtimes, Proton, redistributables.</summary>
    private static readonly string[] SteamTools =
    [
        "Steamworks Common Redistributables", "Steam Linux Runtime", "Proton", "SteamVR", "Steam Audio",
        "Steam Controller Configs", "Spacewar", "Lossless Scaling",
    ];

    /// <summary>The <c>steamapps</c> folder of every Steam library that has one.</summary>
    private static IEnumerable<string> SteamApps()
    {
        if (Storage.SteamFolder() is not { } steam)
            return [];

        var folders = new List<string> { steam };
        var list = Path.Combine(steam, "steamapps", "libraryfolders.vdf");
        if (File.Exists(list))
            folders.AddRange(Storage.ParseLibraryFolders(File.ReadAllText(list)));

        return folders
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Select(library => Path.Combine(library, "steamapps"))
            .Where(Directory.Exists);
    }

    private static IEnumerable<InstalledGame> Steam()
    {
        foreach (var apps in SteamApps())
        {
            foreach (var manifest in Directory.EnumerateFiles(apps, "appmanifest_*.acf"))
            {
                string text;
                try
                {
                    text = File.ReadAllText(manifest);
                }
                catch (IOException)
                {
                    continue;
                }

                if (SteamGame(ParseAcf(text), apps) is { } game)
                    yield return game;
            }
        }
    }

    /// <summary>A game from one appmanifest's top-level fields, or null for a tool or a missing folder.</summary>
    public static InstalledGame? SteamGame(IReadOnlyDictionary<string, string> fields, string steamapps)
    {
        if (!fields.TryGetValue("appid", out var id) || !fields.TryGetValue("name", out var name)
            || !fields.TryGetValue("installdir", out var dir) || id is "228980"
            || SteamTools.Any(t => name.StartsWith(t, StringComparison.OrdinalIgnoreCase)))
        {
            return null;
        }

        var folder = Path.Combine(steamapps, "common", dir);
        if (!Directory.Exists(folder))
            return null;

        fields.TryGetValue("SizeOnDisk", out var size);
        DateTime? played = fields.TryGetValue("LastPlayed", out var last) && long.TryParse(last, out var seconds) && seconds > 0
            ? DateTimeOffset.FromUnixTimeSeconds(seconds).UtcDateTime
            : null;
        return new InstalledGame($"steam:{id}", name, "Steam", folder, null, long.TryParse(size, out var bytes) ? bytes : 0, played);
    }

    /// <summary>
    /// The fields of a Steam .acf file. The first occurrence of each key wins, which is the
    /// top-level one: the nested blocks below it reuse names such as "size".
    /// </summary>
    public static IReadOnlyDictionary<string, string> ParseAcf(string text)
    {
        var fields = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (Match match in AcfField().Matches(text))
            fields.TryAdd(match.Groups[1].Value, match.Groups[2].Value.Replace(@"\\", @"\", StringComparison.Ordinal));

        return fields;
    }

    [GeneratedRegex("\"([^\"]+)\"[ \\t]+\"([^\"]*)\"")]
    private static partial Regex AcfField();

    // ------------------------------------------------------------------ Epic

    private static IEnumerable<InstalledGame> Epic()
    {
        var manifests = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "Epic", "EpicGamesLauncher", "Data", "Manifests");
        if (!Directory.Exists(manifests))
            yield break;

        foreach (var file in Directory.EnumerateFiles(manifests, "*.item"))
        {
            if (EpicGame(File.ReadAllText(file)) is { } game)
                yield return game;
        }
    }

    /// <summary>A game from one Epic manifest, or null for an engine, a plugin or an unfinished install.</summary>
    public static InstalledGame? EpicGame(string json)
    {
        try
        {
            using var document = JsonDocument.Parse(json);
            var root = document.RootElement;

            string? Text(string name) => root.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

            if (root.TryGetProperty("bIsIncompleteInstall", out var incomplete) && incomplete.ValueKind == JsonValueKind.True)
                return null;

            if (root.TryGetProperty("AppCategories", out var categories) && categories.ValueKind == JsonValueKind.Array
                && !categories.EnumerateArray().Any(c => c.GetString() is "games"))
            {
                return null;
            }

            var folder = Text("InstallLocation");
            var name = Text("DisplayName");
            if (folder is null || name is null || !Directory.Exists(folder))
                return null;

            var launch = Text("LaunchExecutable") is { Length: > 0 } relative ? Path.Combine(folder, relative) : null;
            var size = root.TryGetProperty("InstallSize", out var s) && s.TryGetInt64(out var bytes) ? bytes : 0;

            return new InstalledGame($"epic:{Text("AppName") ?? name}", name, "Epic", folder, launch, size);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    // ------------------------------------------------------------------ GOG, Ubisoft

    private static IEnumerable<InstalledGame> Gog()
    {
        using var games = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\WOW6432Node\GOG.com\Games");
        if (games is null)
            yield break;

        foreach (var id in games.GetSubKeyNames())
        {
            using var key = games.OpenSubKey(id);

            // DLC is registered too, pointing at its game's folder.
            if (key?.GetValue("dependsOn") is string { Length: > 0 })
                continue;

            if (key?.GetValue("gameName") is string name && key.GetValue("path") is string folder && Directory.Exists(folder))
                yield return new InstalledGame($"gog:{id}", name, "GOG", folder, key.GetValue("exe") as string, 0);
        }
    }

    private static IEnumerable<InstalledGame> Ubisoft()
    {
        using var installs = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs");
        if (installs is null)
            yield break;

        foreach (var id in installs.GetSubKeyNames())
        {
            using var key = installs.OpenSubKey(id);
            if (key?.GetValue("InstallDir") is not string dir)
                continue;

            var folder = Path.GetFullPath(dir.Replace('/', '\\')).TrimEnd('\\');
            if (Directory.Exists(folder))
                yield return new InstalledGame($"ubisoft:{id}", Path.GetFileName(folder), "Ubisoft", folder, null, 0);
        }
    }

    /// <summary>Publishers whose games register with Windows but keep no list a program can read.</summary>
    private static readonly (string Publisher, string Launcher)[] Publishers =
    [
        ("Blizzard", "Battle.net"),
        ("Riot Games", "Riot"),
        ("Rockstar Games", "Rockstar"),
        ("Electronic Arts", "EA"),
        ("Activision", "Battle.net"),
    ];

    /// <summary>The launchers themselves, which share a publisher with their games.</summary>
    private static readonly string[] LauncherNames =
    [
        "Battle.net", "Riot Client", "Rockstar Games Launcher", "Rockstar Games Social Club", "Rockstar Games SDK", "Social Club",
        "EA app", "Origin", "EA Desktop",
    ];

    /// <summary>
    /// Games from Battle.net, Riot, Rockstar and the EA app, found through Windows' own list of
    /// installed programs: their launchers keep no readable library, but each game registers an
    /// uninstaller with its publisher and folder.
    /// </summary>
    private static IEnumerable<InstalledGame> FromInstalledPrograms()
    {
        foreach (var app in Apps.InstalledApps.List())
        {
            var publisher = app.Publisher ?? "";
            var match = Publishers.FirstOrDefault(p => publisher.Contains(p.Publisher, StringComparison.OrdinalIgnoreCase));
            if (match.Launcher is null
                || LauncherNames.Any(l => app.Name.StartsWith(l, StringComparison.OrdinalIgnoreCase)))
            {
                continue;
            }

            if (Apps.AppFolder.Locate(app) is { } location)
                yield return new InstalledGame($"program:{app.Id}", app.Name, match.Launcher, location.Path, null, app.SizeBytes);
        }
    }

    /// <summary>
    /// The path with each part in the case it has on disk, or the path unchanged when some part
    /// of it cannot be read.
    /// </summary>
    public static string TrueCase(string path)
    {
        try
        {
            var full = Path.GetFullPath(path);
            var root = Path.GetPathRoot(full);
            if (root is null || !Path.Exists(full))
                return full;

            var result = root.ToUpperInvariant();
            foreach (var part in full[root.Length..].Split('\\', StringSplitOptions.RemoveEmptyEntries))
            {
                var match = Directory.EnumerateFileSystemEntries(result, part).FirstOrDefault();
                result = match ?? Path.Combine(result, part);
            }

            return result;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return path;
        }
    }

    /// <summary>A game added by picking its program. Named from the program's own version information.</summary>
    public static InstalledGame? Added(string exe)
    {
        if (!File.Exists(exe))
            return null;

        string? name = null;
        try
        {
            var info = FileVersionInfo.GetVersionInfo(exe);
            name = new[] { info.ProductName, info.FileDescription }.FirstOrDefault(n => !string.IsNullOrWhiteSpace(n))?.Trim();
        }
        catch (FileNotFoundException)
        {
        }

        return new InstalledGame($"custom:{exe}", name ?? Path.GetFileNameWithoutExtension(exe), "Added",
            Path.GetDirectoryName(exe)!, exe, 0);
    }

    // ------------------------------------------------------------------ which program is the game

    /// <summary>Programs that ship beside a game and are never the game.</summary>
    private static readonly string[] NeverTheGame =
    [
        "unins", "setup", "install", "redist", "vcredist", "dxsetup", "dotnet", "crash", "report",
        "easyanticheat", "battleye", "beservice", "anticheat", "eac_", "webhelper", "cefprocess",
        "qtwebengine", "ffmpeg", "7z", "python", "update", "patcher", "dedicated", "server", "uploader",
        "touchup", "cleanup", "prereq", "directx", "physx", "overlay", "bugsplat", "sentry",
    ];

    /// <summary>
    /// Every program in a game's folder that might be the game, best first.
    ///
    /// The game is usually the largest program in its folder and named after it. The exception
    /// that matters is Unreal Engine: the program at the top of the folder is a small bootstrap,
    /// and the one that draws the frames is <c>Binaries\Win64\Name-Win64-Shipping.exe</c>. A GPU
    /// preference or a compatibility flag on the bootstrap does nothing, so a Shipping build
    /// wins over everything. Installers, crash reporters, anti-cheat and the rest are pushed to
    /// the bottom rather than dropped, so the person can still pick one if the guess is wrong.
    /// </summary>
    public static IReadOnlyList<ExecutableCandidate> Candidates(string folder, string gameName, int limit = 400)
    {
        if (!Directory.Exists(folder))
            return [];

        var options = new EnumerationOptions
        {
            RecurseSubdirectories = true,
            MaxRecursionDepth = 4,
            IgnoreInaccessible = true,
            AttributesToSkip = FileAttributes.ReparsePoint,
        };

        var found = new List<(string Path, long Size)>();
        var walk = new FileSystemEnumerable<(string, long)>(folder,
            (ref FileSystemEntry entry) => (entry.ToFullPath(), entry.Length), options)
        {
            ShouldIncludePredicate = (ref FileSystemEntry entry)
                => !entry.IsDirectory && entry.FileName.EndsWith(".exe", StringComparison.OrdinalIgnoreCase),
        };

        foreach (var file in walk)
        {
            found.Add(file);
            if (found.Count >= limit)
                break;
        }

        var root = folder.TrimEnd('\\');
        return found
            .Select(f => new ExecutableCandidate(f.Path, f.Size, Score(f.Path, f.Size, root, gameName)))
            .OrderByDescending(c => c.Score)
            // Two programs scoring the same are usually one game in two variants --
            // tlou-ii.exe and tlou-ii-l.exe -- and the plain name is the usual one.
            .ThenBy(c => Path.GetFileName(c.Path).Length)
            .ThenByDescending(c => c.SizeBytes)
            .ToList();
    }

    /// <summary>
    /// The program to apply settings to: a Shipping build when there is one, then the program
    /// the launcher names, then the best guess.
    /// </summary>
    public static string? BestExecutable(InstalledGame game, IReadOnlyList<ExecutableCandidate> candidates)
    {
        if (candidates.FirstOrDefault(c => IsShipping(c.Path)) is { } shipping)
            return shipping.Path;

        if (game.Executable is { } named && File.Exists(named))
            return Path.GetFullPath(named);

        return candidates.FirstOrDefault()?.Path;
    }

    public static int Score(string path, long size, string root, string gameName)
    {
        var file = Path.GetFileNameWithoutExtension(path).ToLowerInvariant();
        var relative = path.Length > root.Length ? path[(root.Length + 1)..].ToLowerInvariant() : file;
        var depth = relative.Count(c => c == '\\');

        var score = (int)Math.Round(Math.Log2(size / (1024.0 * 1024) + 1) * 2);

        if (IsShipping(path))
            score += 30;
        if (relative.Contains(@"binaries\win64\", StringComparison.Ordinal))
            score += 4;

        var compactName = Compact(gameName);
        var compactFile = Compact(file);
        if (compactName.Length >= 3 && compactFile.Length >= 3
            && (compactFile.Contains(compactName, StringComparison.Ordinal) || compactName.Contains(compactFile, StringComparison.Ordinal)))
        {
            score += 10;
        }
        else
        {
            score += Math.Min(8, Words(gameName).Count(w => compactFile.Contains(w, StringComparison.Ordinal)) * 4);
        }

        if (NeverTheGame.Any(word => file.Contains(word, StringComparison.Ordinal)))
            score -= 40;
        if (file.Contains("launcher", StringComparison.Ordinal))
            score -= 12;
        if (file.Contains("editor", StringComparison.Ordinal) || file.Contains("benchmark", StringComparison.Ordinal))
            score -= 6;

        return score - depth;
    }

    private static bool IsShipping(string path)
        => Path.GetFileNameWithoutExtension(path).EndsWith("-Shipping", StringComparison.OrdinalIgnoreCase);

    private static string Compact(string text) => new(text.ToLowerInvariant().Where(char.IsLetterOrDigit).ToArray());

    private static IEnumerable<string> Words(string text)
        => text.ToLowerInvariant()
            .Split([' ', ':', '-', '_', '.', '\'', '’', '™', '®'], StringSplitOptions.RemoveEmptyEntries)
            .Select(w => new string(w.Where(char.IsLetterOrDigit).ToArray()))
            .Where(w => w.Length >= 3 && w is not ("the" or "and" or "edition" or "remastered" or "definitive"));
}
