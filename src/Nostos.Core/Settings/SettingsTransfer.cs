using System.IO.Compression;
using System.Text.Json;
using System.Text.Json.Serialization;
using Nostos.Core.Watch;

namespace Nostos.Core.Settings;

/// <summary>
/// Everything a person chose in Nostos that is worth taking to another PC, in one file: the
/// tweaks they applied, the programs they switched off or moved to start later, and what the
/// watcher may do. Programs are named rather than identified, since another PC has its own
/// paths; what is not on that PC is passed over.
/// </summary>
/// <param name="Version">The format, so a later Nostos can still read an older file.</param>
/// <param name="Tweaks">The ids of the tweaks applied by Nostos when the file was made.</param>
/// <param name="StartupOff">Startup programs switched off, by name.</param>
/// <param name="StartLater">Startup programs moved to a minute after sign-in, by name.</param>
public sealed record SettingsBundle(
    int Version,
    DateTime ExportedUtc,
    string? FromVersion,
    IReadOnlyList<string> Tweaks,
    IReadOnlyList<string> StartupOff,
    IReadOnlyList<string> StartLater,
    WatchSettings? Watch)
{
    public const int CurrentVersion = 1;
}

[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    UseStringEnumConverter = true,
    WriteIndented = true,
    DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull)]
[JsonSerializable(typeof(SettingsBundle))]
public sealed partial class SettingsBundleJsonContext : JsonSerializerContext;

/// <summary>Writes and reads the settings zip: <c>nostos-settings.json</c> and a short note saying what it is.</summary>
public static class SettingsTransfer
{
    public const string EntryName = "nostos-settings.json";
    public const string NoteName = "READ ME.txt";

    /// <summary>"Nostos settings 2026-12-17.zip", in the given folder, numbered when the name is taken.</summary>
    public static string FileFor(string folder, DateTime nowLocal)
    {
        var stem = $"Nostos settings {nowLocal:yyyy-MM-dd}";
        var path = Path.Combine(folder, stem + ".zip");
        for (var n = 2; File.Exists(path); n++)
            path = Path.Combine(folder, $"{stem} ({n}).zip");
        return path;
    }

    public static void Write(string path, SettingsBundle bundle, string note)
    {
        var temp = path + ".tmp";
        using (var zip = ZipFile.Open(temp, ZipArchiveMode.Create))
        {
            using (var writer = new StreamWriter(zip.CreateEntry(EntryName).Open()))
                writer.Write(JsonSerializer.Serialize(bundle, SettingsBundleJsonContext.Default.SettingsBundle));
            using (var writer = new StreamWriter(zip.CreateEntry(NoteName).Open()))
                writer.Write(note);
        }

        File.Move(temp, path, overwrite: true);
    }

    /// <summary>The bundle in a settings zip, or null when the file is not one (or is from a newer Nostos).</summary>
    public static SettingsBundle? Read(string path)
    {
        try
        {
            using var zip = ZipFile.OpenRead(path);
            if (zip.GetEntry(EntryName) is not { } entry || entry.Length > 1024 * 1024)
                return null;
            using var reader = new StreamReader(entry.Open());
            var bundle = JsonSerializer.Deserialize(reader.ReadToEnd(), SettingsBundleJsonContext.Default.SettingsBundle);
            return bundle is { Version: >= 1 and <= SettingsBundle.CurrentVersion } ? bundle : null;
        }
        catch (Exception e) when (e is IOException or InvalidDataException or JsonException or UnauthorizedAccessException or NotSupportedException)
        {
            return null;
        }
    }
}
