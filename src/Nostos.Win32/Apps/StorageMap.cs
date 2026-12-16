using Microsoft.Win32;

namespace Nostos.Win32.Apps;

/// <summary>What a drive's space goes to. The order is the order the bar is drawn in.</summary>
public enum StoragePart
{
    /// <summary>The folders of the programs and games on the Apps page.</summary>
    Programs,

    /// <summary>The Windows folder, the paging file and the hibernation file.</summary>
    Windows,

    /// <summary>Desktop, Documents, Downloads, Music, Pictures, Videos.</summary>
    Personal,

    /// <summary>What programs keep outside their own folder: caches, settings, saves.</summary>
    ProgramData,

    /// <summary>Everything the others do not account for.</summary>
    Other,
}

/// <summary>A folder or file whose part is known.</summary>
/// <param name="Open">
/// How many levels to look inside for the things to list. "AppData" says nothing; the folders
/// two levels into it are the ones with a program's name on them.
/// </param>
public sealed record StoragePlace(StoragePart Part, string Path, int Open = 0);

/// <summary>One thing that takes space: what the table lists.</summary>
/// <param name="Path">Where it is. Empty for space that could not be read.</param>
/// <param name="Node">What is in it, when it was read.</param>
/// <param name="Bytes">Its size, without any other program that happens to sit inside it.</param>
public sealed record StorageEntry(StoragePart Part, string Path, DiskNode? Node, long Bytes)
{
    /// <summary>Many small things gathered into one line, rather than one thing.</summary>
    public int Items { get; init; }
}

/// <summary>
/// Turns a scanned drive into the things somebody would recognise: their programs, their own
/// folders, what programs keep elsewhere, Windows, and the rest.
///
/// Every byte is in exactly one entry. A program inside Documents is a program and not a
/// document, and a game inside Steam's folder is the game and not Steam. Whatever the drive says
/// is used beyond what could be read becomes an entry of its own, so the parts always add up.
/// </summary>
public sealed class StorageMap
{
    private readonly DiskTree _tree;
    private readonly Dictionary<string, StoragePlace> _claims = new(StringComparer.OrdinalIgnoreCase);

    /// <param name="programs">The folders of the programs on the Apps page, wherever they are.</param>
    /// <param name="used">What Windows says is used on the drive.</param>
    public StorageMap(DiskTree tree, IEnumerable<string> programs, IEnumerable<StoragePlace> places, long used)
    {
        _tree = tree;
        foreach (var place in programs.Select(p => new StoragePlace(StoragePart.Programs, p)).Concat(places))
        {
            // A program wins over the place it is in, and one too small to have been kept is
            // counted with whatever it is inside.
            if (tree.Find(place.Path) is not null)
                _claims.TryAdd(place.Path.TrimEnd('\\'), place);
        }

        var entries = new List<StorageEntry>();
        var small = new Dictionary<StoragePart, (int Items, long Bytes)>();

        Collect(tree.Top, tree.Root.TrimEnd('\\'), new StoragePlace(StoragePart.Other, tree.Root, Open: 1), entries, small);
        foreach (var (path, place) in _claims)
        {
            var node = tree.Find(path)!;
            if (place.Part == StoragePart.Programs)
                entries.Add(new StorageEntry(place.Part, path, node, Net(path, node)));
            else
                Collect(node, path, place, entries, small);
        }

        foreach (var (part, (items, bytes)) in small)
        {
            if (bytes > 0)
                entries.Add(new StorageEntry(part, "", null, bytes) { Items = items });
        }

        var unread = used - entries.Sum(e => e.Bytes);
        if (unread >= DiskScan.Smallest)
            entries.Add(new StorageEntry(StoragePart.Other, "", null, unread));

        Entries = [.. entries.Where(e => e.Bytes > 0).OrderByDescending(e => e.Bytes)];
    }

    /// <summary>Everything on the drive, largest first.</summary>
    public IReadOnlyList<StorageEntry> Entries { get; }

    /// <summary>What is inside a folder, largest first, leaving out other programs that live in it.</summary>
    public IReadOnlyList<StorageEntry> Inside(StorageEntry folder)
    {
        if (folder.Node is not { } node)
            return [];

        var entries = node.Children
            .Select(c => (Path: folder.Path + "\\" + c.Name, Node: c))
            .Where(c => !_claims.ContainsKey(c.Path))
            .Select(c => new StorageEntry(folder.Part, c.Path, c.Node, Net(c.Path, c.Node)))
            .Where(e => e.Bytes > 0)
            .ToList();
        if (node.SmallBytes > 0)
            entries.Add(new StorageEntry(folder.Part, "", null, node.SmallBytes) { Items = node.SmallItems });

        return [.. entries.OrderByDescending(e => e.Bytes)];
    }

    private void Collect(
        DiskNode node, string path, StoragePlace place, List<StorageEntry> entries, Dictionary<StoragePart, (int Items, long Bytes)> small)
    {
        if (node.IsFile || (place.Open == 0 && !ClaimsInside(path).Any()))
        {
            entries.Add(new StorageEntry(place.Part, path, node, node.Bytes));
            return;
        }

        foreach (var child in node.Children)
        {
            var at = path + "\\" + child.Name;
            if (!_claims.ContainsKey(at))
                Collect(child, at, place with { Open = Math.Max(0, place.Open - 1) }, entries, small);
        }

        var (items, bytes) = small.GetValueOrDefault(place.Part);
        small[place.Part] = (items + node.SmallItems, bytes + node.SmallBytes);
    }

    private IEnumerable<string> ClaimsInside(string path)
        => _claims.Keys.Where(c => c.Length > path.Length + 1 && c[path.Length] == '\\'
                                   && c.StartsWith(path, StringComparison.OrdinalIgnoreCase));

    /// <summary>A folder's size without the claimed folders in it, each taken off once however deep they nest.</summary>
    private long Net(string path, DiskNode node)
    {
        var inside = ClaimsInside(path).ToList();
        return node.Bytes - inside
            .Where(c => !inside.Any(o => o.Length < c.Length && c[o.Length] == '\\' && c.StartsWith(o, StringComparison.OrdinalIgnoreCase)))
            .Sum(c => _tree.Find(c)!.Bytes);
    }

    // ------------------------------------------------------------------ where things are on this PC

    public static IReadOnlyList<StoragePlace> Places()
    {
        static string Known(Environment.SpecialFolder folder) => Environment.GetFolderPath(folder);

        var windows = Known(Environment.SpecialFolder.Windows);
        var root = Path.GetPathRoot(windows) ?? @"C:\";
        var profile = Known(Environment.SpecialFolder.UserProfile);

        StoragePlace[] places =
        [
            new(StoragePart.Windows, windows, Open: 1),
            new(StoragePart.Windows, Path.Combine(root, "pagefile.sys")),
            new(StoragePart.Windows, Path.Combine(root, "hiberfil.sys")),
            new(StoragePart.Windows, Path.Combine(root, "swapfile.sys")),
            new(StoragePart.Personal, Known(Environment.SpecialFolder.DesktopDirectory)),
            new(StoragePart.Personal, Known(Environment.SpecialFolder.MyDocuments)),
            new(StoragePart.Personal, Downloads()),
            new(StoragePart.Personal, Known(Environment.SpecialFolder.MyMusic)),
            new(StoragePart.Personal, Known(Environment.SpecialFolder.MyPictures)),
            new(StoragePart.Personal, Known(Environment.SpecialFolder.MyVideos)),
            new(StoragePart.ProgramData, Path.Combine(profile, "AppData"), Open: 2),
            new(StoragePart.ProgramData, Known(Environment.SpecialFolder.CommonApplicationData), Open: 1),

            // Not parts of their own, but folders that would hide what is in them.
            new(StoragePart.Other, Known(Environment.SpecialFolder.ProgramFiles), Open: 1),
            new(StoragePart.Other, Known(Environment.SpecialFolder.ProgramFilesX86), Open: 1),
            new(StoragePart.Other, profile, Open: 1),
            new(StoragePart.Other, Path.GetDirectoryName(profile) ?? "", Open: 1),
        ];

        return [.. places.Where(p => p.Path.Length > 3).DistinctBy(p => p.Path.TrimEnd('\\'), StringComparer.OrdinalIgnoreCase)];
    }

    /// <summary>Downloads has no SpecialFolder; Explorer keeps it here, and people do move it.</summary>
    private static string Downloads()
    {
        using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders");
        return key?.GetValue("{374DE290-123F-4565-9164-39C4925E467B}") as string is { Length: > 0 } moved
            ? Environment.ExpandEnvironmentVariables(moved)
            : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
    }
}
