using System.Diagnostics;

namespace Nostos.Win32.Apps;

/// <summary>
/// The version a program's own files carry, for when the version Windows has on record is wrong.
///
/// A program that updates itself does not always update its entry in the list of installed
/// programs. Rockstar Games Launcher is one: its files go to the new version, its entry keeps the
/// old one, and winget, which reads the entry, offers the same update for ever. The files say
/// what is actually installed.
/// </summary>
public static class InstalledVersion
{
    /// <summary>
    /// A version at least <paramref name="wanted"/> carried by one of the program's own files, or
    /// null when none does. Only files whose version starts like the wanted one count, so a
    /// runtime the program ships beside itself, with a version of its own, is not mistaken for it.
    /// </summary>
    public static string? AtLeast(InstalledApp app, string wanted)
    {
        if (!Version.TryParse(wanted, out var target))
            return null;

        foreach (var file in Candidates(app))
        {
            string? text;
            try
            {
                text = FileVersionInfo.GetVersionInfo(file).FileVersion;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
            {
                continue;
            }

            if (Parse(text) is { } found && found.Major == target.Major && found.Minor == target.Minor && found >= target)
                return found.ToString();
        }

        return null;
    }

    private static IEnumerable<string> Candidates(InstalledApp app)
    {
        if (app.IconPath is { Length: > 0 } icon)
        {
            var path = icon.Split(',')[0].Trim('"', ' ');
            if (path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && File.Exists(path))
                yield return path;
        }

        if (app.InstallLocation is { Length: > 0 } folder && Directory.Exists(folder))
        {
            IEnumerable<string> files;
            try
            {
                files = Directory.EnumerateFiles(folder, "*.exe", SearchOption.TopDirectoryOnly).ToList();
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                yield break;
            }

            foreach (var file in files)
                yield return file;
        }
    }

    /// <summary>"1.0.111.3202", also when a file writes it "1, 0, 111, 3202" or with words after it.</summary>
    private static Version? Parse(string? text)
    {
        if (string.IsNullOrWhiteSpace(text))
            return null;

        var cleaned = new string([.. text.Replace(", ", ".", StringComparison.Ordinal).Replace(',', '.')
            .TakeWhile(c => char.IsDigit(c) || c == '.')]);
        return Version.TryParse(cleaned.Trim('.'), out var version) ? version : null;
    }
}
