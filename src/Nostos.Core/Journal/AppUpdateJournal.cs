namespace Nostos.Core.Journal;

/// <summary>
/// Records a program being updated through winget, in the same log as everything else.
///
/// A committed line with no intent before it, as for a Windows update: the old version is gone
/// once the new one is installed, so there is no prior value to put back, and Revert everything
/// must not pretend there is.
/// </summary>
public static class AppUpdateJournal
{
    public const string IdPrefix = "app-update:";

    public const string Origin = "app-update";

    /// <summary>The same kind of line, for a program installed new from the Install view.</summary>
    public const string InstallOrigin = "app-install";

    /// <summary>A Windows app removed, or brought back from the Store, from the Windows apps view.</summary>
    public const string RemovedOrigin = "windows-app-removed";

    public const string RestoredOrigin = "windows-app-restored";

    public static bool Owns(string tweakId)
        => tweakId.StartsWith(IdPrefix, StringComparison.OrdinalIgnoreCase);

    /// <param name="name">The program's name, which History shows.</param>
    /// <param name="version">The version it was updated to, or tried to be.</param>
    public static Task RecordAsync(
        IJournal journal, string packageId, string name, string version, bool succeeded, string? error = null,
        CancellationToken ct = default, bool installed = false, string? origin = null)
        => journal.AppendAsync(
            new JournalEntry
            {
                EntryId = Guid.NewGuid().ToString("n"),
                TimestampUtc = DateTimeOffset.UtcNow,
                TweakId = IdPrefix + packageId,
                Action = succeeded ? JournalAction.ApplyCommitted : JournalAction.ApplyFailed,
                Origin = origin ?? (installed ? InstallOrigin : Origin),
                Detail = version.Length > 0 ? $"{name} {version}" : name,
                Error = error,
            },
            ct);
}
