using System.Text.RegularExpressions;

namespace Nostos.Core.SystemCheck;

/// <summary>What a "worth a look" item is, which decides what it says and what its button does.</summary>
public enum LookKind
{
    /// <summary>An installer or archive in Downloads for over a month: it has done its job.</summary>
    Installer,

    /// <summary>"setup (1).exe" beside an identical "setup.exe": the browser saved it twice.</summary>
    Duplicate,

    /// <summary>The installer of a program that is installed now.</summary>
    Installed,

    /// <summary>An archive beside the folder it was unpacked into.</summary>
    Unpacked,

    /// <summary>Any large file that has sat in Downloads for months.</summary>
    LargeDownload,

    /// <summary>A game nobody has played in months.</summary>
    Game,

    /// <summary>What a graphics driver's installer unpacked to C:\NVIDIA or C:\AMD and left behind.</summary>
    DriverLeftover,

    /// <summary>The previous Windows, kept after an upgrade.</summary>
    WindowsOld,

    /// <summary>The memory dumps Windows writes on a blue screen.</summary>
    MemoryDump,

    /// <summary>An installed program not opened for months, by Windows' own record of what ran.</summary>
    UnusedProgram,
}

/// <summary>Something large that is probably not needed, with what is known about it.</summary>
/// <param name="Path">The file or folder.</param>
/// <param name="LastUsedUtc">When the file arrived, or the game was last played; null where it does not matter.</param>
/// <param name="Id">The launcher's id for a game ("steam:1172470"), which its uninstall goes through.</param>
/// <param name="About">What the row names besides the item: the original of a copy, the installed program, the unpacked folder.</param>
public sealed record LookCandidate(
    LookKind Kind, string Name, string Path, long Bytes, DateTime? LastUsedUtc, string? Id = null, string? About = null)
{
    /// <summary>
    /// Removed by moving it to the Recycle Bin. Not a driver's leftovers: the installer ran as
    /// administrator, so only an administrator can delete them, which Explorer asks for itself.
    /// </summary>
    public bool GoesToBin => Kind is not (LookKind.Game or LookKind.WindowsOld or LookKind.MemoryDump
        or LookKind.UnusedProgram or LookKind.DriverLeftover);

    /// <summary>
    /// Certain to be unneeded, so "move all" may take it: a copy of another file, an installer
    /// for a program that is installed, an archive already unpacked next to itself. A large
    /// download is only probably unneeded, and is decided one at a time.
    /// </summary>
    public bool IsSure => Kind is LookKind.Duplicate or LookKind.Installed or LookKind.Unpacked;

    /// <summary>Only Windows' own Disk Cleanup may remove it: it needs administrator rights and Windows' own bookkeeping.</summary>
    public bool NeedsWindowsCleanup => Kind is LookKind.WindowsOld or LookKind.MemoryDump;
}

/// <summary>An installed program, with the programs in its folder that Windows could have seen run.</summary>
/// <param name="Id">The Apps page's id for it, so its row can open it there.</param>
public sealed record ProgramUse(string Id, string Name, long Bytes, IReadOnlyList<string> Exes, DateOnly? InstalledOn);

/// <summary>A file at the top of Downloads, as the probe found it.</summary>
/// <param name="AddedUtc">The later of its creation and last change: when it arrived here.</param>
/// <param name="Product">The product name in an installer's version information, when it has one.</param>
public sealed record DownloadFile(string Name, string Path, long Bytes, DateTime AddedUtc, string? Product = null);

/// <summary>
/// The Storage page's list of space that is most likely wasted, so that nobody has to go looking.
///
/// <para>Only what can be said with confidence. A file in Documents may be anything; an
/// installer for a program that is installed has done its job, a second copy of the same
/// download is a second copy, and a game's last play is the launcher's own record. Nothing is
/// removed from here except by a click on that one item: a file or folder goes to the Recycle Bin
/// (and can be put back), a game is uninstalled by its launcher, and what only an administrator
/// may remove is left to Windows' own Disk Cleanup.</para>
/// </summary>
public static partial class WorthALook
{
    public const long Mb = 1024 * 1024;
    public const long Gb = 1024 * Mb;

    public const long InstallerMinBytes = 20 * Mb;
    public static readonly TimeSpan InstallerAge = TimeSpan.FromDays(30);

    public const long CopyMinBytes = 1 * Mb;

    public const long InstalledMinBytes = 5 * Mb;

    /// <summary>A setup downloaded this week may still be about to be run again.</summary>
    public static readonly TimeSpan InstalledAge = TimeSpan.FromDays(3);

    public const long LargeMinBytes = 500 * Mb;
    public static readonly TimeSpan LargeAge = TimeSpan.FromDays(90);

    public const long GameMinBytes = 5 * Gb;
    public static readonly TimeSpan GameAge = TimeSpan.FromDays(90);

    public const long LeftoverMinBytes = 50 * Mb;

    public const int MaxItems = 50;

    public const long UnusedMinBytes = 200 * Mb;
    public static readonly TimeSpan UnusedAge = TimeSpan.FromDays(180);

    /// <summary>
    /// Fewer programs than this in Prefetch means it is switched off or was just cleared, and
    /// a program missing from it says nothing.
    /// </summary>
    public const int MinRuns = 50;

    /// <summary>Programs that run without being opened, or that other programs need: never called unused.</summary>
    private static readonly string[] NeverUnused =
    [
        "runtime", "redistributable", "driver", "sdk", "framework", ".net", "visual c++", "webview", "directx",
        "update", "helper", "service", "nvidia", "amd ", "intel", "realtek", "chipset", "microsoft edge",
        "windows", "nostos", "steam", "epic games launcher", "ea app", "ubisoft connect", "battle.net", "gog galaxy",
        "antivirus", "security", "defender", "vpn", "backup", "onedrive",
    ];

    /// <summary>
    /// The name as Prefetch records it: Windows keeps the first 29 characters of a program's
    /// file name, so "SomeVeryLongLauncherName.exe" is filed under a cut-off name and would
    /// otherwise never match, and a program used every day would be called unused.
    /// </summary>
    public static string PrefetchName(string exe) => exe.Length > 29 ? exe[..29] : exe;

    /// <summary>
    /// Installed programs not opened for <see cref="UnusedAge"/>, by Windows' Prefetch: each
    /// program's executables against the last time Windows saw each run. A program Prefetch has
    /// no record of has not run since at least its oldest record, which is what the row says,
    /// never more. Nothing at all when Prefetch looks switched off.
    /// </summary>
    public static IEnumerable<LookCandidate> Unused(IReadOnlyList<ProgramUse> programs, IReadOnlyList<(string Exe, DateTime LastRunUtc)> runs)
    {
        if (runs.Count < MinRuns)
            yield break;

        var last = new Dictionary<string, DateTime>(StringComparer.OrdinalIgnoreCase);
        foreach (var (exe, at) in runs)
            last[PrefetchName(exe)] = last.TryGetValue(PrefetchName(exe), out var seen) && seen > at ? seen : at;
        var oldest = runs.Min(r => r.LastRunUtc);

        foreach (var p in programs)
        {
            if (p.Exes.Count == 0 || NeverUnused.Any(word => p.Name.Contains(word, StringComparison.OrdinalIgnoreCase)))
                continue;

            var ran = p.Exes.Select(e => last.TryGetValue(PrefetchName(e), out var at) ? at : (DateTime?)null).Max();
            if (ran is { } when)
                yield return new LookCandidate(LookKind.UnusedProgram, p.Name, p.Id, p.Bytes, when, p.Id, "ran");
            else if (p.InstalledOn is not { } installed || installed.ToDateTime(TimeOnly.MinValue, DateTimeKind.Utc) < oldest)
                yield return new LookCandidate(LookKind.UnusedProgram, p.Name, p.Id, p.Bytes, oldest, p.Id, "before");
        }
    }

    /// <summary>
    /// Installers: what people download to install something once. Archives and disk images are
    /// not on the list: one may hold anything, and is only called a leftover once it has been
    /// unpacked, or when it is large and has not been touched for months.
    /// </summary>
    public static readonly string[] InstallerExtensions = [".exe", ".msi", ".msix", ".msixbundle", ".appx", ".appxbundle"];

    private static readonly string[] Archives = [".zip", ".7z", ".rar", ".tar", ".gz"];

    public static bool IsInstaller(string fileName)
        => InstallerExtensions.Contains(System.IO.Path.GetExtension(fileName), StringComparer.OrdinalIgnoreCase);

    /// <summary>The items worth showing, largest first.</summary>
    public static IReadOnlyList<LookCandidate> Pick(IEnumerable<LookCandidate> candidates, DateTime nowUtc)
        => [.. candidates
            .Where(c => c.Kind switch
            {
                LookKind.Installer => IsInstaller(c.Name) && c.Bytes >= InstallerMinBytes && Older(c, nowUtc, InstallerAge),
                LookKind.Duplicate or LookKind.Unpacked => c.Bytes >= CopyMinBytes,
                LookKind.Installed => c.Bytes >= InstalledMinBytes && Older(c, nowUtc, InstalledAge),
                LookKind.LargeDownload => c.Bytes >= LargeMinBytes && Older(c, nowUtc, LargeAge),
                LookKind.Game => c.Bytes >= GameMinBytes && Older(c, nowUtc, GameAge),
                LookKind.DriverLeftover or LookKind.WindowsOld or LookKind.MemoryDump => c.Bytes >= LeftoverMinBytes,
                LookKind.UnusedProgram => c.Bytes >= UnusedMinBytes && Older(c, nowUtc, UnusedAge),
                _ => false,
            })
            .GroupBy(c => c.Path, StringComparer.OrdinalIgnoreCase)
            .Select(g => g.First())
            .OrderByDescending(c => c.Bytes)
            .Take(MaxItems)];

    private static bool Older(LookCandidate c, DateTime nowUtc, TimeSpan age) => c.LastUsedUtc is { } at && nowUtc - at >= age;

    // ------------------------------------------------------------------ Downloads

    /// <summary>
    /// What each file at the top of Downloads is, most certain first: a second copy, an installer
    /// of something installed, an archive already unpacked, an old installer, a large old file.
    /// Each file gets one kind at most; <see cref="Pick"/> then applies the sizes and ages.
    /// </summary>
    /// <param name="folders">The names of the folders beside the files, for archives already unpacked.</param>
    /// <param name="installed">The names of the installed programs, as the Apps page lists them.</param>
    public static IEnumerable<LookCandidate> FromDownloads(
        IReadOnlyList<DownloadFile> files, IEnumerable<string> folders, IEnumerable<string> installed)
    {
        var byName = files.ToDictionary(f => f.Name, StringComparer.OrdinalIgnoreCase);
        var folderNames = folders.ToHashSet(StringComparer.OrdinalIgnoreCase);
        var programs = installed.Select(Squash).Where(n => n.Length >= 3).Distinct().ToList();

        foreach (var f in files)
        {
            var extension = System.IO.Path.GetExtension(f.Name);
            var stem = System.IO.Path.GetFileNameWithoutExtension(f.Name);

            if (OriginalOf(f.Name) is { } original && byName.TryGetValue(original, out var first) && first.Bytes == f.Bytes)
                yield return Candidate(LookKind.Duplicate, f, first.Name);
            else if (IsInstaller(f.Name) && InstalledProgram(f, programs, installed) is { } program)
                yield return Candidate(LookKind.Installed, f, program);
            else if (Archives.Contains(extension, StringComparer.OrdinalIgnoreCase) && folderNames.Contains(stem))
                yield return Candidate(LookKind.Unpacked, f, stem);
            else if (IsInstaller(f.Name))
                yield return Candidate(LookKind.Installer, f, null);
            else
                yield return Candidate(LookKind.LargeDownload, f, null);
        }
    }

    private static LookCandidate Candidate(LookKind kind, DownloadFile f, string? about)
        => new(kind, f.Name, f.Path, f.Bytes, f.AddedUtc, About: about);

    /// <summary>"setup.exe" for "setup (1).exe" or "setup (12).exe"; null for a name that is not a numbered copy.</summary>
    public static string? OriginalOf(string fileName)
    {
        var match = CopyPattern().Match(fileName);
        return match.Success ? match.Groups["stem"].Value + match.Groups["ext"].Value : null;
    }

    [GeneratedRegex(@"^(?<stem>.+?) \(\d{1,3}\)(?<ext>\.[^.\\/]+)?$")]
    private static partial Regex CopyPattern();

    /// <summary>
    /// Words that name no program in particular, so a file name starting with one says nothing:
    /// "Setup.exe", "Microsoft...", "win64-...".
    /// </summary>
    private static readonly HashSet<string> Generic = new(StringComparer.Ordinal)
    {
        "setup", "install", "installer", "update", "updater", "client", "windows", "win", "win32", "win64", "x64", "x86",
        "microsoft", "google", "download", "file", "app", "application", "driver", "drivers", "the", "new",
    };

    /// <summary>
    /// The installed program this installer installs, by the product name in its version
    /// information when it has one, otherwise by the first word of its file name. Null when
    /// neither names an installed program.
    /// </summary>
    public static string? InstalledProgram(DownloadFile file, IReadOnlyList<string> squashedPrograms, IEnumerable<string> programs)
    {
        var keys = new List<string>();
        if (file.Product is { } product && Squash(StripGeneric(product)) is { Length: >= 4 } p)
            keys.Add(p);
        if (FirstWord(file.Name) is { } word)
            keys.Add(word);

        foreach (var key in keys)
        {
            var index = squashedPrograms.ToList().FindIndex(name => name.Contains(key, StringComparison.Ordinal)
                                                                    || (name.Length >= 6 && key.Contains(name, StringComparison.Ordinal)));
            if (index >= 0)
                return programs.FirstOrDefault(n => Squash(n) == squashedPrograms[index]) ?? squashedPrograms[index];
        }

        return null;
    }

    /// <summary>"lazarus" from "lazarus-2.2.2-fpc-3.2.2-win64.exe"; null when the first word is short or says nothing.</summary>
    private static string? FirstWord(string fileName)
    {
        var stem = System.IO.Path.GetFileNameWithoutExtension(fileName);
        var word = WordPattern().Match(stem).Value.ToLowerInvariant();
        return word.Length >= 4 && !Generic.Contains(word) ? word : null;
    }

    [GeneratedRegex(@"^[A-Za-z][A-Za-z0-9]*")]
    private static partial Regex WordPattern();

    private static string StripGeneric(string product)
        => string.Join(' ', product.Split(' ', StringSplitOptions.RemoveEmptyEntries)
            .Where(w => !Generic.Contains(w.ToLowerInvariant())));

    /// <summary>Lower case, letters and digits only: "Visual Studio Code" and "visualstudiocode" are the same name.</summary>
    public static string Squash(string text)
        => new([.. text.ToLowerInvariant().Where(char.IsLetterOrDigit)]);
}
