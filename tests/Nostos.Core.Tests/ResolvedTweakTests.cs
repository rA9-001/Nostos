using Nostos.Core.Abstractions;
using Nostos.Core.Engine;
using Nostos.Core.Journal;

namespace Nostos.Core.Tests;

/// <summary>
/// Tweaks the registry builds on demand from an id, which is how NVIDIA driver settings get the
/// engine's journal and revert without being listed in the catalog.
/// </summary>
public sealed class ResolvedTweakTests : IDisposable
{
    private readonly string _journalPath = Path.Combine(
        Path.GetTempPath(), "nostos-tests", Guid.NewGuid().ToString("n"), "journal.jsonl");

    public void Dispose()
    {
        var directory = Path.GetDirectoryName(_journalPath);
        if (directory is not null && Directory.Exists(directory))
            Directory.Delete(directory, recursive: true);
    }

    [Fact]
    public void A_resolved_tweak_can_be_found_but_is_not_part_of_the_catalog()
    {
        var listed = new FakeTweak("listed");
        var dynamic = new FakeTweak("dyn:one");
        var registry = new TweakRegistry([listed], id => id == "dyn:one" ? dynamic : null);

        Assert.Same(dynamic, registry.Find("dyn:one"));
        Assert.Null(registry.Find("dyn:two"));

        // The catalog is what the Tweaks tab lists and what CI checks for a docs page. Thousands
        // of driver settings must never turn up in either.
        Assert.Equal([listed], registry.All);
    }

    [Fact]
    public void A_listed_tweak_wins_over_the_resolver()
    {
        var listed = new FakeTweak("same");
        var registry = new TweakRegistry([listed], _ => new FakeTweak("same"));

        Assert.Same(listed, registry.Find("same"));
    }

    [Fact]
    public async Task Revert_all_reaches_a_resolved_tweak()
    {
        // The promise is that revert --all undoes everything. A tweak the catalog does not list
        // is still something this program changed.
        var tweak = new FakeTweak("dyn:setting");
        var engine = new TweakEngine(
            new TweakRegistry([], id => id == tweak.Metadata.Id ? tweak : null),
            new JsonlJournal(_journalPath));

        await engine.ApplyAsync(tweak.Metadata.Id);
        Assert.Equal("tweaked", tweak.MachineValue);

        var results = await engine.RevertAllAsync();

        Assert.Equal(Outcome.Reverted, Assert.Single(results).Outcome);
        Assert.Equal("original", tweak.MachineValue);
    }

    [Fact]
    public async Task Revert_all_can_leave_some_changes_to_another_process()
    {
        // The service reverts everything except NVIDIA driver changes, which the app makes and
        // reverts itself. Left alone means still outstanding, not quietly forgotten.
        var mine = new FakeTweak("catalog.tweak");
        var theirs = new FakeTweak("dyn:setting");
        var engine = new TweakEngine(new TweakRegistry([mine, theirs]), new JsonlJournal(_journalPath));
        await engine.ApplyAsync(mine.Metadata.Id);
        await engine.ApplyAsync(theirs.Metadata.Id);

        var results = await engine.RevertAllAsync(include: id => !id.StartsWith("dyn:", StringComparison.Ordinal));

        Assert.Equal("catalog.tweak", Assert.Single(results).TweakId);
        Assert.Equal("original", mine.MachineValue);
        Assert.Equal("tweaked", theirs.MachineValue);
        Assert.True((await new JsonlJournal(_journalPath).GetOutstandingAsync()).ContainsKey("dyn:setting"));
    }

    [Fact]
    public async Task Reconcile_leaves_alone_a_tweak_that_opts_out_of_drift_repair()
    {
        // A driver setting that changed was most likely changed in the NVIDIA Control Panel, by
        // the person who owns the machine. Putting it back every half hour would overrule them.
        var plain = new FakeTweak("dyn:setting");
        var tweak = new FakeTweak("dyn:setting") { Metadata = plain.Metadata with { ReappliesOnDrift = false } };
        var engine = new TweakEngine(new TweakRegistry([tweak]), new JsonlJournal(_journalPath));

        await engine.ApplyAsync(tweak.Metadata.Id);
        tweak.MachineValue = "changed in the control panel";

        Assert.Empty(await engine.ReconcileAsync());
        Assert.Equal("changed in the control panel", tweak.MachineValue);
    }
}
