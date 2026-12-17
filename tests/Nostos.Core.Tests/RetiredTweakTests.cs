using Nostos.Core.Abstractions;
using Nostos.Core.Engine;
using Nostos.Core.Journal;

namespace Nostos.Core.Tests;

/// <summary>
/// A tweak taken out of the catalog after somebody applied it: the next build must still be
/// able to undo it, and must never offer it or put it back.
/// </summary>
public sealed class RetiredTweakTests : IDisposable
{
    private readonly string _journalPath = Path.Combine(
        Path.GetTempPath(), "nostos-tests", Guid.NewGuid().ToString("n"), "journal.jsonl");

    public void Dispose()
    {
        var directory = Path.GetDirectoryName(_journalPath);
        if (directory is not null && Directory.Exists(directory))
            Directory.Delete(directory, recursive: true);
    }

    private static FakeTweak Retire(FakeTweak tweak)
    {
        tweak.Metadata = tweak.Metadata with { Retired = true };
        return tweak;
    }

    /// <summary>Applied while offered, then the same machine opened by a build that retired it.</summary>
    private async Task<(FakeTweak Tweak, TweakEngine Engine)> AppliedThenRetiredAsync()
    {
        var tweak = new FakeTweak("old.tweak");
        await new TweakEngine(new TweakRegistry([tweak]), new JsonlJournal(_journalPath)).ApplyAsync(tweak.Metadata.Id);

        var engine = new TweakEngine(
            new TweakRegistry([new FakeTweak("kept.tweak")], retired: [Retire(tweak)]),
            new JsonlJournal(_journalPath));
        return (tweak, engine);
    }

    [Fact]
    public async Task It_is_listed_only_while_applied_and_says_it_is_retired()
    {
        var (tweak, engine) = await AppliedThenRetiredAsync();

        var listed = await engine.GetStatusAsync();
        var status = Assert.Single(listed, s => s.Metadata.Id == tweak.Metadata.Id);
        Assert.True(status.Metadata.Retired);
        Assert.True(status.IsManagedByUs);

        await engine.RevertAsync(tweak.Metadata.Id);

        Assert.DoesNotContain(await engine.GetStatusAsync(), s => s.Metadata.Id == tweak.Metadata.Id);
        Assert.DoesNotContain(engine.Registry.All, t => t.Metadata.Id == tweak.Metadata.Id);
    }

    [Fact]
    public async Task It_undoes_to_exactly_what_was_there_before()
    {
        var (tweak, engine) = await AppliedThenRetiredAsync();

        var result = await engine.RevertAsync(tweak.Metadata.Id);

        Assert.Equal(Outcome.Reverted, result.Outcome);
        Assert.Equal("original", tweak.MachineValue);
    }

    [Fact]
    public async Task It_cannot_be_applied_and_is_never_put_back_after_drift()
    {
        var (tweak, engine) = await AppliedThenRetiredAsync();

        tweak.MachineValue = "original";
        Assert.Empty(await engine.ReconcileAsync());
        Assert.Equal("original", tweak.MachineValue);

        var applied = await engine.ApplyAsync(tweak.Metadata.Id);
        Assert.Equal(Outcome.Skipped, applied.Outcome);
        Assert.Equal("original", tweak.MachineValue);
    }

    [Fact]
    public void A_retired_list_must_be_marked_retired()
        => Assert.Throws<InvalidOperationException>(() => new TweakRegistry([], retired: [new FakeTweak("not.marked")]));
}
