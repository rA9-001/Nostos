using Microsoft.Win32;

namespace Nostos.Win32.Games;

/// <summary>The three per-program graphics settings Windows keeps, and the Games tab changes.</summary>
public enum GameSetting
{
    /// <summary>
    /// Settings › System › Display › Graphics, per app: which GPU it runs on.
    /// <c>GpuPreference</c> in <c>HKCU\Software\Microsoft\DirectX\UserGpuPreferences</c>:
    /// 0 let Windows decide, 1 power saving, 2 high performance.
    /// </summary>
    GpuPreference,

    /// <summary>
    /// "Optimizations for windowed games", per app (Windows 11 22H2 and later):
    /// <c>SwapEffectUpgradeEnable</c> in the same value, 1 on, 0 off.
    /// </summary>
    WindowedOptimizations,

    /// <summary>
    /// The exe's Properties › Compatibility › "Disable fullscreen optimizations":
    /// the <c>DISABLEDXMAXIMIZEDWINDOWEDMODE</c> flag in
    /// <c>HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers</c>.
    /// "1" here means the flag is set, so fullscreen optimizations are off.
    /// </summary>
    FullscreenOptimizationsOff,
}

/// <summary>
/// Reads and writes the per-program graphics settings, one field at a time.
///
/// <para>Both values are shared strings. One registry value per program holds
/// <c>GpuPreference=2;SwapEffectUpgradeEnable=1;</c>, and the compatibility value holds
/// <c>~ DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE</c>, where the other flags belong to whatever
/// else set them -- the Compatibility tab, an installer, another tool. So every change here
/// reads the string, changes its one field, and writes the rest back as it found it; a value
/// left with nothing in it is removed, which is how Windows itself stores "nothing set". Undo
/// puts back that one field, so undoing one setting never disturbs another.</para>
///
/// <para>The value name is the program's full path, which is how Settings and the
/// Compatibility tab write it.</para>
/// </summary>
public sealed class GameGraphicsStore(RegistryKey hive, string gpuKey, string layersKey)
{
    public const string GpuKeyPath = @"Software\Microsoft\DirectX\UserGpuPreferences";
    public const string LayersKeyPath = @"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
    public const string FullscreenFlag = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

    /// <summary>The signed-in user's own settings, the ones Windows reads.</summary>
    public static GameGraphicsStore Current { get; } = new(Registry.CurrentUser, GpuKeyPath, LayersKeyPath);

    /// <summary>The field's value, or null when it is not set (Windows' default).</summary>
    public string? Read(GameSetting setting, string exe) => setting switch
    {
        GameSetting.FullscreenOptimizationsOff => HasFlag(ReadValue(layersKey, exe), FullscreenFlag) ? "1" : null,
        _ => GetField(ReadValue(gpuKey, exe), FieldName(setting)),
    };

    /// <summary>Sets the field, or removes it when <paramref name="value"/> is null.</summary>
    public void Write(GameSetting setting, string exe, string? value)
    {
        if (setting == GameSetting.FullscreenOptimizationsOff)
        {
            var current = ReadValue(layersKey, exe);
            WriteValue(layersKey, exe, value == "1" ? AddFlag(current, FullscreenFlag) : RemoveFlag(current, FullscreenFlag));
            return;
        }

        WriteValue(gpuKey, exe, SetField(ReadValue(gpuKey, exe), FieldName(setting), value));
    }

    private static string FieldName(GameSetting setting) => setting switch
    {
        GameSetting.GpuPreference => "GpuPreference",
        GameSetting.WindowedOptimizations => "SwapEffectUpgradeEnable",
        _ => throw new ArgumentOutOfRangeException(nameof(setting)),
    };

    private string? ReadValue(string key, string name)
    {
        using var opened = hive.OpenSubKey(key);
        return opened?.GetValue(name) as string;
    }

    private void WriteValue(string key, string name, string? value)
    {
        if (string.IsNullOrEmpty(value))
        {
            using var existing = hive.OpenSubKey(key, writable: true);
            existing?.DeleteValue(name, throwOnMissingValue: false);
            return;
        }

        using var opened = hive.CreateSubKey(key, writable: true);
        opened.SetValue(name, value, RegistryValueKind.String);
    }

    // ------------------------------------------------------------------ the two string formats

    /// <summary>"GpuPreference=2;SwapEffectUpgradeEnable=1;" -> the value of one field, or null.</summary>
    public static string? GetField(string? text, string field)
    {
        foreach (var (name, value) in Fields(text))
        {
            if (string.Equals(name, field, StringComparison.OrdinalIgnoreCase))
                return value;
        }

        return null;
    }

    /// <summary>
    /// The string with one field set, or removed when <paramref name="value"/> is null. Other
    /// fields keep their order and their values. Null when nothing is left.
    /// </summary>
    public static string? SetField(string? text, string field, string? value)
    {
        var fields = Fields(text).ToList();
        var at = fields.FindIndex(f => string.Equals(f.Name, field, StringComparison.OrdinalIgnoreCase));

        if (value is null)
        {
            if (at >= 0)
                fields.RemoveAt(at);
        }
        else if (at >= 0)
        {
            fields[at] = (fields[at].Name, value);
        }
        else
        {
            fields.Add((field, value));
        }

        return fields.Count == 0 ? null : string.Concat(fields.Select(f => $"{f.Name}={f.Value};"));
    }

    private static IEnumerable<(string Name, string Value)> Fields(string? text)
    {
        foreach (var part in (text ?? "").Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            var equals = part.IndexOf('=');
            if (equals > 0)
                yield return (part[..equals].Trim(), part[(equals + 1)..].Trim());
        }
    }

    /// <summary>"~ DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE" -> whether one flag is in it.</summary>
    public static bool HasFlag(string? text, string flag)
        => Tokens(text).Any(t => string.Equals(t, flag, StringComparison.OrdinalIgnoreCase));

    /// <summary>
    /// The flags with one more. Written with the leading "~" the Compatibility tab writes, which
    /// marks the flags as settings rather than an emulated Windows version.
    /// </summary>
    public static string AddFlag(string? text, string flag)
    {
        if (HasFlag(text, flag))
            return text!;

        var tokens = Tokens(text).ToList();
        if (!tokens.Contains("~"))
            tokens.Insert(0, "~");

        tokens.Add(flag);
        return string.Join(' ', tokens);
    }

    /// <summary>The flags with one fewer. Null when nothing but the "~" is left.</summary>
    public static string? RemoveFlag(string? text, string flag)
    {
        var tokens = Tokens(text).Where(t => !string.Equals(t, flag, StringComparison.OrdinalIgnoreCase)).ToList();
        return tokens.All(t => t == "~") ? null : string.Join(' ', tokens);
    }

    private static IEnumerable<string> Tokens(string? text)
        => (text ?? "").Split(' ', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
}
