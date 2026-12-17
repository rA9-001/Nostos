namespace Nostos.Core.SystemCheck;

/// <summary>How one page judged this PC: what to fix, and what is worth a look.</summary>
/// <param name="Cap">The most this page can take off the score, so one page cannot sink it alone.</param>
public sealed record HealthPage(int Problems, int Considers, int Cap = HealthScore.PageCap);

/// <summary>
/// One number for how this PC is doing, from 0 to 100, for the welcome page.
///
/// It is the sum of what the System check, Security and the Watcher already found: each thing to
/// fix takes off more than each thing worth a look, and no single page takes off more than its
/// cap. So the number moves only when something on those pages changes, and fixing what they
/// list is the way to raise it.
/// </summary>
public static class HealthScore
{
    public const int ProblemWeight = 12;
    public const int ConsiderWeight = 4;
    public const int PageCap = 45;

    /// <summary>What happened lately counts for less than what is wrong now: it cannot be undone, only watched.</summary>
    public const int WatcherCap = 25;

    /// <summary>
    /// Rows that do not count. Hardware a program cannot change (one memory stick,
    /// how much there is, the slot a graphics card sits in, a game library on a hard disk), and
    /// preferences that are fine either way (Game Mode, background recording, GPU scheduling,
    /// the power plan on battery). They stay on their pages; a score that drops for them only
    /// says "buy a new PC" or "agree with us".
    /// </summary>
    public static readonly IReadOnlySet<string> NotScored = new HashSet<string>(StringComparer.Ordinal)
    {
        "memory.channels", "memory.amount", "gpu.link", "storage.games",
        "windows.gamemode", "windows.recording", "windows.hags", "power.plan",
    };

    /// <summary>
    /// Watcher rows the System check already scores: low space is its storage row, a drive
    /// getting worse its wear row, and space found weekly is a suggestion, not a fault.
    /// </summary>
    public static readonly IReadOnlySet<string> ScoredElsewhere = new HashSet<string>(StringComparer.Ordinal)
    {
        "problem.disk.low", "problem.drive.worse", "problem.space.found",
    };

    /// <summary>Whether a row of a page counts towards the score.</summary>
    public static bool Counts(string id) => !NotScored.Contains(id) && !ScoredElsewhere.Contains(id);

    public static int From(IEnumerable<HealthPage> pages)
    {
        var lost = pages.Sum(p => Math.Min(p.Cap, p.Problems * ProblemWeight + p.Considers * ConsiderWeight));
        return Math.Clamp(100 - lost, 0, 100);
    }

    /// <summary>"good", "fair" or "poor": the word beside the number.</summary>
    public static string Grade(int score) => score switch
    {
        >= 85 => "good",
        >= 60 => "fair",
        _ => "poor",
    };
}
