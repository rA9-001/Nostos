using Nostos.Core.Abstractions;

namespace Nostos.Tweaks;

/// <summary>
/// A tweak taken out of the catalog, kept so a PC that still has it applied can undo it.
///
/// It reads and reverts exactly as it always did, from the same definition, so its undo is the
/// one that was promised when it was applied. It cannot be applied: the engine refuses, and this
/// refuses again in case anything calls it directly.
/// </summary>
public sealed class RetiredTweak(ITweak inner) : ITweak
{
    public TweakMetadata Metadata { get; } = inner.Metadata with { Retired = true, ReappliesOnDrift = false };

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
        => inner.ReadAsync(context, ct);

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
        => inner.CaptureAsync(context, ct);

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
        => throw new InvalidOperationException($"{Metadata.Id} is no longer offered; it can only be undone.");

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
        => inner.RevertAsync(snapshot, context, ct);

    public Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => inner.VerifyAsync(context, ct);

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
        => inner.CheckApplicabilityAsync(context, ct);
}
