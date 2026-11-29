using System.Globalization;
using System.Text.Json;

namespace Nostos.Win32.Nvidia;

/// <summary>
/// What NVIDIA calls each value of each driver setting.
///
/// The driver can name a setting and list the numbers it accepts, but it cannot say what the
/// numbers mean. NVIDIA's public NVAPI SDK can: NvApiDriverSettings.h has an enum per setting,
/// published under the MIT licence. scripts/gen-nvidia-labels.py turns that header into the
/// embedded driver-settings.json this reads. Nothing here is guessed or collected from forums;
/// a value the header does not name is shown as its number.
/// </summary>
public static class DriverSettingLabels
{
    private sealed record Entry(
        string Name, IReadOnlyDictionary<uint, string> Values, uint? Default, uint? Min, uint? Max);

    private static readonly Lazy<IReadOnlyDictionary<uint, Entry>> Table = new(Load);

    /// <summary>NVIDIA's name for a setting, when the SDK has one.</summary>
    public static string? NameOf(uint settingId)
        => Table.Value.TryGetValue(settingId, out var entry) ? entry.Name : null;

    /// <summary>NVIDIA's name for one value of a setting, e.g. "Prefer max" for power management 1.</summary>
    public static string? LabelOf(uint settingId, uint value)
        => Table.Value.TryGetValue(settingId, out var entry) && entry.Values.TryGetValue(value, out var label)
            ? label
            : null;

    /// <summary>Every named value of a setting, in numeric order.</summary>
    public static IReadOnlyDictionary<uint, string> ValuesOf(uint settingId)
        => Table.Value.TryGetValue(settingId, out var entry) ? entry.Values : new Dictionary<uint, string>();

    /// <summary>The SDK's default for a setting, which is what applies when nothing stores one.</summary>
    public static uint? DefaultOf(uint settingId)
        => Table.Value.TryGetValue(settingId, out var entry) ? entry.Default : null;

    /// <summary>
    /// The range the SDK declares, for a setting that takes a number rather than a code: frames
    /// per second for the frame rate limiter, frames queued for pre-rendered frames.
    /// </summary>
    public static (uint Min, uint Max)? RangeOf(uint settingId)
        => Table.Value.TryGetValue(settingId, out var entry) && entry is { Min: { } min, Max: { } max }
            ? (min, max)
            : null;

    /// <summary>
    /// Whether a value is one anybody can vouch for: inside the declared range, or named in the
    /// SDK. A setting with neither takes anything, because nothing says what it may not take.
    /// </summary>
    public static bool IsKnownValue(uint settingId, uint value)
    {
        if (!Table.Value.TryGetValue(settingId, out var entry))
            return true;
        if (entry.Values.ContainsKey(value))
            return true;
        return entry is not { Min: { } min, Max: { } max } || (value >= min && value <= max);
    }

    /// <summary>
    /// "Prefer max (1)" or "Passive (0x60925292)": the name where there is one, then the number.
    /// Decimal for a setting with a numeric range, because "141" frames per second means
    /// something and "0x0000008D" does not; hex for codes, which is how NVIDIA writes them.
    /// </summary>
    public static string Describe(uint settingId, uint value)
    {
        var number = RangeOf(settingId) is not null
            ? value.ToString(CultureInfo.InvariantCulture)
            : $"0x{value:X8}";
        return LabelOf(settingId, value) is { } label ? $"{label} ({number})" : number;
    }

    private static IReadOnlyDictionary<uint, Entry> Load()
    {
        var table = new Dictionary<uint, Entry>();
        using var stream = typeof(DriverSettingLabels).Assembly
            .GetManifestResourceStream("Nostos.Win32.Nvidia.driver-settings.json");
        if (stream is null)
            return table;

        using var document = JsonDocument.Parse(stream);
        foreach (var setting in document.RootElement.GetProperty("settings").EnumerateObject())
        {
            if (!TryHex(setting.Name, out var id))
                continue;

            var values = new SortedDictionary<uint, string>();
            if (setting.Value.TryGetProperty("values", out var listed))
            {
                foreach (var value in listed.EnumerateObject())
                {
                    if (TryHex(value.Name, out var number) && value.Value.GetString() is { } label)
                        values[number] = label;
                }
            }

            uint? defaultValue = setting.Value.TryGetProperty("default", out var d)
                                 && TryHex(d.GetString(), out var parsed)
                ? parsed
                : null;

            uint? min = setting.Value.TryGetProperty("min", out var low) && TryHex(low.GetString(), out var lo) ? lo : null;
            uint? max = setting.Value.TryGetProperty("max", out var high) && TryHex(high.GetString(), out var hi) ? hi : null;

            table[id] = new Entry(
                setting.Value.GetProperty("name").GetString() ?? $"0x{id:X8}", values, defaultValue, min, max);
        }

        return table;
    }

    private static bool TryHex(string? text, out uint value)
        => uint.TryParse(text, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out value);
}
