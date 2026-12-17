using System.Security.Cryptography;

namespace Nostos.App.Startup;

/// <summary>
/// Programs <c>Nostos.exe</c> carries inside itself, so there is one thing to download: the
/// background watcher and the background service. Each is written out only when it is
/// installed, and written again when an update brings a different one.
/// </summary>
internal static class CarriedFiles
{
    public const string Watcher = "Nostos.watch.exe";
    public const string Service = "Nostos.service.exe";

    /// <summary>The carried copy, or null in a build made without it.</summary>
    public static Stream? Open(string name) => typeof(CarriedFiles).Assembly.GetManifestResourceStream(name);

    public static bool Has(string name)
    {
        using var stream = Open(name);
        return stream is not null;
    }

    /// <summary>Whether the file on disk is exactly the carried one.</summary>
    public static bool SameAs(Stream carried, string path)
    {
        if (!File.Exists(path))
            return false;

        using var installed = File.OpenRead(path);
        if (installed.Length != carried.Length)
            return false;

        carried.Position = 0;
        var same = SHA256.HashData(carried).AsSpan().SequenceEqual(SHA256.HashData(installed));
        carried.Position = 0;
        return same;
    }

    /// <summary>Whether the file on disk is exactly the carried one; false when nothing is carried.</summary>
    public static bool IsCurrent(string name, string path)
    {
        using var carried = Open(name);
        return carried is not null && SameAs(carried, path);
    }

    /// <summary>
    /// Writes the carried copy to <paramref name="path"/> through a temporary file, so a reader
    /// never finds half of it. A moment's retry, because a program that was just stopped can
    /// hold its file for a little while after it says it has stopped.
    /// </summary>
    public static void WriteTo(Stream carried, string path)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var temp = path + ".new";
        carried.Position = 0;
        using (var file = File.Create(temp))
            carried.CopyTo(file);

        for (var attempt = 0; ; attempt++)
        {
            try
            {
                File.Move(temp, path, overwrite: true);
                return;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException && attempt < 20)
            {
                Thread.Sleep(250);
            }
        }
    }
}
