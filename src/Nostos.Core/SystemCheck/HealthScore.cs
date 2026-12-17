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
