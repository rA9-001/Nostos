using System.Text.RegularExpressions;
using Nostos.App.ViewModels;
using Nostos.Win32.Cleanup;

namespace Nostos.App.Tests;

/// <summary>
/// A window with nothing going on does nothing.
///
/// It did not, and nothing on screen said so: a ring hidden by making it transparent, loading
/// rings that went on turning on pages that had finished loading, a status dot that never stopped
/// breathing. Each redrew the window 144 times a second. No behaviour was wrong, so no other test
/// could have failed, which is why the rules are written down here.
/// </summary>
public sealed partial class DrawingCostTests
{
    private static IEnumerable<(string Name, string Text)> Markup()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Nostos.slnx")))
            directory = directory.Parent;

        var app = Path.Combine(directory!.FullName, "src", "Nostos.App");
        return new[] { "Views", "Styles" }
            .SelectMany(folder => Directory.EnumerateFiles(Path.Combine(app, folder), "*.axaml"))
            .Select(path => (Path.GetFileName(path), Comments().Replace(File.ReadAllText(path), "")));
    }

    [Fact]
    public void The_only_endless_animation_is_the_busy_ring_while_it_can_be_seen()
    {
        var endless = Markup()
            .SelectMany(file => Styles().Matches(file.Text).Select(m => m.Value))
            .Where(style => style.Contains("INFINITE", StringComparison.OrdinalIgnoreCase))
            .ToList();

        Assert.Contains("views|BusyRing:spinning", Assert.Single(endless), StringComparison.Ordinal);
    }

    [Fact]
    public void A_sweeping_bar_is_always_tied_to_the_work_it_stands_for()
        => Assert.All(Markup(), file =>
            Assert.DoesNotContain("IsIndeterminate=\"True\"", file.Text, StringComparison.OrdinalIgnoreCase));

    [Fact]
    public void A_busy_ring_is_collapsed_rather_than_made_transparent()
        => Assert.All(
            Markup().SelectMany(file => Rings().Matches(file.Text).Select(m => m.Value)),
            ring => Assert.DoesNotContain("Opacity", ring, StringComparison.Ordinal));

    /// <summary>A scan of a full Temp folder takes a while, and opening the tab again used to start another on top.</summary>
    [Fact]
    public async Task Asking_for_a_cleanup_scan_twice_runs_one()
    {
        var backend = new SlowScan();
        var window = new MainWindowViewModel(backend);
        await window.InitialiseAsync();

        var first = window.RequestCleanupAsync();
        var second = window.RequestCleanupAsync();
        backend.Finish.SetResult();
        await Task.WhenAll(first, second);

        Assert.Equal(1, backend.Scans);
        Assert.False(window.IsScanningCleanup);
    }

    private sealed class SlowScan : FakeBackend
    {
        public TaskCompletionSource Finish { get; } = new();
        public int Scans { get; private set; }

        public override async Task<IReadOnlyList<CleanupFinding>> ScanCleanupAsync(CancellationToken ct = default)
        {
            Scans++;
            await Finish.Task;
            return [];
        }
    }

    [GeneratedRegex("<!--.*?-->", RegexOptions.Singleline)]
    private static partial Regex Comments();

    [GeneratedRegex("<Style Selector=.*?</Style>", RegexOptions.Singleline)]
    private static partial Regex Styles();

    [GeneratedRegex("<views:BusyRing[^>]*>")]
    private static partial Regex Rings();
}
