namespace Nostos.Core;

/// <summary>
/// Well-known locations.
///
/// Machine-scoped state lives under %ProgramData% by default so the SYSTEM service and an
/// unelevated UI read the same journal. Portable installs redirect the whole tree next to the
/// executable with <see cref="UsePortableRoot"/>.
/// </summary>
public static class AppPaths
{
    public const string ProductFolder = "Nostos";

    private static string? _root;

    public static string Root => _root ??= DefaultRoot;

    public static string DefaultRoot => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), ProductFolder);

    /// <summary>True when state has been redirected out of %ProgramData%.</summary>
    public static bool IsPortable { get; private set; }

    /// <summary>
    /// Redirects all state into <paramref name="root"/>.
    ///
    /// Must be called before anything reads <see cref="Root"/>, which in practice means the
    /// first lines of startup. A portable copy keeps its journal beside the executable, so
    /// moving the folder to another machine carries the record of what was changed with it.
    /// </summary>
    public static void UsePortableRoot(string root)
    {
        if (_root is not null && !string.Equals(_root, root, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Paths were already resolved; set the portable root earlier.");

        _root = root;
        IsPortable = true;
        EnsureCreated();
    }

    public static string JournalPath => Path.Combine(Root, "journal.jsonl");

    /// <summary>Append-only history of latency measurements. See <c>Benchmark\BenchmarkStore</c>.</summary>
    public static string BenchmarkPath => Path.Combine(Root, "benchmarks.jsonl");

    public static string LogsDirectory => Path.Combine(Root, "logs");

    /// <summary>
    /// What the background watcher has seen. Per user, because the watcher runs as the user and
    /// measures that user's connection: under %LocalAppData%, or beside a portable copy.
    /// </summary>
    public static string WatchLogPath => Path.Combine(IsPortable ? Root : LocalStateRoot, "watch.json");

    /// <summary>
    /// Where the watcher is installed to, from inside the app, when the user asks for it: a
    /// folder beside its log, so the watcher finds the log from where it runs and needs no
    /// settings of its own. Per user, like the log, because it runs as the user.
    /// </summary>
    public static string WatchDirectory => Path.Combine(IsPortable ? Root : LocalStateRoot, "watch");

    /// <summary>What the user chose for the watcher (alerts, fixes), beside its log, where the watcher reads it.</summary>
    public static string WatchSettingsPath => Path.Combine(IsPortable ? Root : LocalStateRoot, Watch.WatchSettings.FileName);

    /// <summary>Drives, batteries and starts of Windows over time, beside the watcher's log: both the app and the watcher add to it.</summary>
    public static string HealthHistoryPath => Path.Combine(IsPortable ? Root : LocalStateRoot, SystemCheck.HealthHistory.FileName);

    public static string ProfilesDirectory => Path.Combine(Root, "profiles");

    /// <summary>The user's preferences for the app itself. See <c>Settings\AppSettings</c>.</summary>
    public static string SettingsPath => Path.Combine(Root, "settings.json");

    /// <summary>
    /// Per-user state that cannot live in <see cref="Root"/>.
    ///
    /// Only one thing needs this: a single-file build unpacks its renderer somewhere it can be
    /// loaded from, and a machine-wide folder that ordinary users can write to is a DLL-planting
    /// invitation. It is named here rather than only inside the unpacker because removing the
    /// app has to know every place the app writes, and a location only one file knows about is
    /// a location the uninstaller will eventually miss.
    /// </summary>
    public static string LocalStateRoot => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), ProductFolder);

    public static void EnsureCreated()
    {
        Directory.CreateDirectory(Root);
        Directory.CreateDirectory(LogsDirectory);
        Directory.CreateDirectory(ProfilesDirectory);
        RemoveLegacyPendingMarker(Root);
    }

    /// <summary>
    /// Deletes the marker left behind by the auto-revert watchdog, which no longer exists.
    ///
    /// A machine that ran an older build still has a "pending.json" in its data folder. Nothing
    /// reads it, but a file with that name sitting next to the journal invites exactly the
    /// wrong conclusion about whether something is still queued to happen, so it goes.
    ///
    /// Takes the root rather than reading <see cref="Root"/> so it can be tested without
    /// pinning the whole process's paths, which <see cref="UsePortableRoot"/> does permanently.
    /// </summary>
    public static void RemoveLegacyPendingMarker(string root)
    {
        try
        {
            File.Delete(Path.Combine(root, "pending.json"));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // Failing to remove a file nothing reads costs nothing. Throwing here would take
            // down startup over it.
        }
    }
}
