namespace Nostos.Core.Journal;

/// <summary>
/// Records a Windows update being installed, in the same log as everything else.
///
/// Like a startup switch, it is a committed line with no intent before it, which keeps it out
/// of <c>nos revert --all</c>: an installed update has no prior value this program could put
/// back. Some updates cannot be uninstalled at all, and the ones that can are uninstalled by
/// Windows, not by restoring a snapshot. So History shows what was installed and when, and
/// Revert everything does not pretend it could undo it.
/// </summary>
public static class WindowsUpdateJournal
{
    public const string IdPrefix = "windows-update:";

    public const string Origin = "windows-update";

    public static bool Owns(string tweakId)
        => tweakId.StartsWith(IdPrefix, StringComparison.OrdinalIgnoreCase);

    /// <summary>"Windows Update: KB5048685", for History. Null when the id is not one of these.</summary>
    public static string? TitleFor(string tweakId)
        => Owns(tweakId) ? $"Windows Update: {tweakId[IdPrefix.Length..]}" : null;

    /// <param name="label">The KB number when the update has one, otherwise its update id.</param>
    /// <param name="title">The update's own title, which goes in the line's detail.</param>
    public static Task RecordAsync(
        IJournal journal,
        string label,
        string title,
        bool succeeded,
        string? error = null,
        CancellationToken ct = default)
        => journal.AppendAsync(
            new JournalEntry
            {
                EntryId = Guid.NewGuid().ToString("n"),
                TimestampUtc = DateTimeOffset.UtcNow,
                TweakId = IdPrefix + label,
                Action = succeeded ? JournalAction.ApplyCommitted : JournalAction.ApplyFailed,
                Origin = Origin,
                Detail = title,
                Error = error,
            },
            ct);
}
