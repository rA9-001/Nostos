using System.IO.Enumeration;

namespace Nostos.Win32.Apps;

/// <summary>A folder or file on a scanned drive, with everything inside it added up.</summary>
/// <param name="Children">
/// What is in it, largest first. Only what is worth a row of its own: the rest is counted in
/// <paramref name="SmallItems"/> and <paramref name="SmallBytes"/>, because a drive has a million
/// files and nobody is looking for the ones that take nothing.
/// </param>
public sealed record DiskNode(
    string Name,
    long Bytes,
    bool IsFile,
    IReadOnlyList<DiskNode> Children,
    int SmallItems = 0,
    long SmallBytes = 0);

/// <summary>A drive, scanned.</summary>
public sealed record DiskTree(string Root, DiskNode Top)
{
    /// <summary>The folder or file at a full path, or null when it is elsewhere, gone or too small to have been kept.</summary>
    public DiskNode? Find(string path)
    {
        if (!path.StartsWith(Root, StringComparison.OrdinalIgnoreCase))
            return null;

        var node = Top;
        foreach (var part in path[Root.Length..].Split('\\', StringSplitOptions.RemoveEmptyEntries))
        {
            if (node.Children.FirstOrDefault(c => c.Name.Equals(part, StringComparison.OrdinalIgnoreCase)) is not { } next)
                return null;

            node = next;
        }

        return node;
    }
}

/// <summary>
/// Reads every folder on a drive once and adds it up.
///
/// One pass rather than a walk per question, so that the parts of the drive, the programs and
/// any folder somebody opens all come from the same numbers and cannot disagree. Only names and
/// lengths are read, never a file's contents, and folders this user may not read are passed over.
/// </summary>
public static class DiskScan
{
    /// <summary>Smaller than this is not kept as a row of its own.</summary>
    public const long Smallest = 5 * 1024 * 1024;

    /// <param name="parallel">
    /// Several folders at a time. Much faster on an SSD, and slower on a hard disk, which then
    /// spends its time moving the head between them.
    /// </param>
    /// <param name="found">Told the bytes found as they are, from several threads at once.</param>
    public static DiskTree Scan(string root, bool parallel, Action<long>? found = null,
        CancellationToken cancel = default, long smallest = Smallest)
    {
        var top = new Pending(root, root);
        var options = new ParallelOptions
        {
            MaxDegreeOfParallelism = parallel ? Math.Clamp(Environment.ProcessorCount * 3 / 4, 1, 16) : 1,
            CancellationToken = cancel,
        };

        // A level of folders at a time, shared out evenly however the drive is arranged. Sharing
        // out whole branches instead left one thread finishing the deepest alone.
        var level = new List<Pending> { top };
        while (level.Count > 0)
        {
            Parallel.ForEach(level, options, folder => Read(folder, found, smallest));
            level = [.. level.SelectMany(folder => folder.Folders)];
        }

        return new DiskTree(root.EndsWith('\\') ? root : root + "\\", Total(top, smallest));
    }

    /// <summary>A folder on its way to being a <see cref="DiskNode"/>: read, but not yet added up.</summary>
    private sealed class Pending(string path, string name)
    {
        /// <summary>Needed only to read it, and let go after: a drive's worth of full paths is most of the memory.</summary>
        public string? Path { get; set; } = path;
        public string Name { get; } = name;
        public List<Pending> Folders { get; } = [];
        public List<DiskNode> Kept { get; } = [];
        public long Bytes { get; private set; }
        public int SmallItems { get; private set; }
        public long SmallBytes { get; private set; }

        public void AddSmall(long bytes)
        {
            Bytes += bytes;
            SmallBytes += bytes;
            SmallItems++;
        }

        public void AddKept(DiskNode node)
        {
            Bytes += node.Bytes;
            Kept.Add(node);
        }
    }

    private static readonly EnumerationOptions Options = new()
    {
        RecurseSubdirectories = false,
        IgnoreInaccessible = true,
        AttributesToSkip = 0,
        ReturnSpecialDirectories = false,
    };

    private readonly record struct Entry(string? Name, long Length, FileAttributes Attributes)
    {
        public bool IsFolder => (Attributes & FileAttributes.Directory) != 0;
    }

    /// <summary>Reads one folder's own listing: its files are counted, its folders noted for the next level.</summary>
    private static void Read(Pending folder, Action<long>? found, long smallest)
    {
        long here = 0;
        var at = folder.Path!;
        folder.Path = null;

        try
        {
            // A name is only worth making for what might be kept. There are a million files on a
            // drive, and nearly all of them are only ever added up.
            foreach (var entry in new FileSystemEnumerable<Entry>(at,
                         (ref FileSystemEntry e) => new Entry(
                             e.IsDirectory || e.Length >= smallest ? e.FileName.ToString() : null,
                             e.IsDirectory ? 0 : e.Length, e.Attributes), Options))
            {
                if (entry.IsFolder)
                {
                    var path = Path.Join(at, entry.Name);
                    if ((entry.Attributes & FileAttributes.ReparsePoint) == 0 || !IsLink(path))
                        folder.Folders.Add(new Pending(path, entry.Name!));
                }
                else if ((entry.Attributes & AppFolder.OnlineOnly) == 0)
                {
                    here += entry.Length;
                    if (entry.Name is null)
                        folder.AddSmall(entry.Length);
                    else
                        folder.AddKept(new DiskNode(entry.Name, entry.Length, IsFile: true, []));
                }
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // Not ours to read, or gone since its parent was read. What was found still counts.
        }

        if (here > 0)
            found?.Invoke(here);
    }

    /// <summary>Adds a folder up from the bottom, keeping only what is worth a row.</summary>
    private static DiskNode Total(Pending folder, long smallest)
    {
        foreach (var inside in folder.Folders)
        {
            var node = Total(inside, smallest);
            if (node.Bytes >= smallest)
                folder.AddKept(node);
            else
                folder.AddSmall(node.Bytes);
        }

        folder.Kept.Sort((a, b) => b.Bytes.CompareTo(a.Bytes));
        return new DiskNode(folder.Name, folder.Bytes, IsFile: false, folder.Kept, folder.SmallItems, folder.SmallBytes);
    }

    /// <summary>
    /// A junction or symbolic link, whose contents are somewhere else and counted there. OneDrive
    /// marks its folders with the same attribute, and those do hold files.
    /// </summary>
    private static bool IsLink(string path)
    {
        try
        {
            return new DirectoryInfo(path).LinkTarget is not null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return true;
        }
    }
}
