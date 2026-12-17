using Nostos.Core.Abstractions;

namespace Nostos.Core.Engine;

/// <summary>The catalog. Built once at startup from code-defined and declarative tweaks.</summary>
public sealed class TweakRegistry
{
    private readonly Dictionary<string, ITweak> _byId;
    private readonly Dictionary<string, ITweak> _retired;
    private readonly Func<string, ITweak?>? _resolve;

    /// <param name="resolve">
    /// Builds a tweak for an id that is not in the catalog, or returns null. This is how NVIDIA
    /// driver settings get the same journal, rollback and revert as everything else: there are
    /// thousands of profiles and over a hundred settings, so they cannot be listed up front, but
    /// an id such as <c>nvidia:Base Profile:1057EB71</c> names exactly one of them. Resolved
    /// tweaks are never part of <see cref="All"/>, so they do not appear in the catalog.
    /// </param>
    /// <param name="retired">
    /// Tweaks taken out of the catalog that a PC may still have applied. Found by id, so they
    /// can be undone, but never part of <see cref="All"/>.
    /// </param>
    public TweakRegistry(IEnumerable<ITweak> tweaks, Func<string, ITweak?>? resolve = null, IEnumerable<ITweak>? retired = null)
    {
        _resolve = resolve;
        _byId = new Dictionary<string, ITweak>(StringComparer.OrdinalIgnoreCase);
        foreach (var tweak in tweaks)
        {
            if (!_byId.TryAdd(tweak.Metadata.Id, tweak))
                throw new InvalidOperationException($"Duplicate tweak id '{tweak.Metadata.Id}'.");
        }

        _retired = new Dictionary<string, ITweak>(StringComparer.OrdinalIgnoreCase);
        foreach (var tweak in retired ?? [])
        {
            if (!tweak.Metadata.Retired)
                throw new InvalidOperationException($"'{tweak.Metadata.Id}' is listed as retired but not marked so.");
            if (_byId.ContainsKey(tweak.Metadata.Id) || !_retired.TryAdd(tweak.Metadata.Id, tweak))
                throw new InvalidOperationException($"Duplicate tweak id '{tweak.Metadata.Id}'.");
        }
    }

    public IReadOnlyCollection<ITweak> All => _byId.Values;

    /// <summary>Tweaks no longer offered, which can still be read and undone.</summary>
    public IReadOnlyCollection<ITweak> Retired => _retired.Values;

    public ITweak? Find(string id)
        => _byId.GetValueOrDefault(id) ?? _retired.GetValueOrDefault(id) ?? _resolve?.Invoke(id);

    public ITweak Get(string id) => Find(id)
        ?? throw new KeyNotFoundException($"Unknown tweak '{id}'.");

    public IEnumerable<ITweak> Query(
        string? category = null,
        Risk maxRisk = Risk.Experimental,
        Evidence weakestEvidence = Evidence.Plausible)
    {
        return All
            .Where(t => category is null || string.Equals(t.Metadata.Category, category, StringComparison.OrdinalIgnoreCase))
            .Where(t => t.Metadata.Risk <= maxRisk)
            // Evidence is ordered best-first (Measured = 0), so "<=" means "at least this
            // trustworthy". With only two values left the default admits everything, which is
            // deliberate: hiding entries was how the old Folklore tier stopped being useful.
            .Where(t => t.Metadata.Evidence <= weakestEvidence)
            // Group first, so the Gaming half is never interleaved with the Windows half, then
            // category order within it -- which is the order a player prioritises rather than
            // A-Z, where the list would open on "Background & Cleanup".
            .OrderBy(t => TweakCategories.GroupOf(t.Metadata.Category))
            .ThenBy(t => TweakCategories.OrderOf(t.Metadata.Category))
            .ThenBy(t => t.Metadata.Id, StringComparer.Ordinal);
    }
}
