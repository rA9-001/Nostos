using Microsoft.Win32;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Reads what the Privacy page judges. No privilege, nothing changed.
///
/// <para>Who used the camera, microphone and location comes from the record Windows keeps for
/// Settings' own "recent activity" list: one key per app under <c>CapabilityAccessManager</c>,
/// with the times it last started and stopped. A stop time of zero after a start is an app
/// using it right now.</para>
///
/// <para>The settings are read the way Windows resolves them: a policy, where one is set, wins
/// over the user's own switch, and a value that has never been written means Windows' default.</para>
/// </summary>
public static class PrivacyProbe
{
    private const string ConsentStore = @"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

    public static PrivacyFacts Read() => new(
        Camera: TryList(() => Access("webcam")),
        Microphone: TryList(() => Access("microphone")),
        Location: TryList(() => Access("location")),
        AdvertisingIdOn: Try<bool>(() => Machine(@"SOFTWARE\Policies\Microsoft\Windows\AdvertisingInfo", "DisabledByGroupPolicy") == 1
            ? false
            : User(@"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled") is not 0),
        ActivityHistoryOn: Try<bool>(() => Machine(@"SOFTWARE\Policies\Microsoft\Windows\System", "PublishUserActivities") is not 0
            && Machine(@"SOFTWARE\Policies\Microsoft\Windows\System", "UploadUserActivities") is not 0
            && User(@"Software\Microsoft\Windows\CurrentVersion\Privacy", "ActivityHistoryEnabled") is not 0),
        DiagnosticLevel: Try(DiagnosticLevel),
        TailoredExperiencesOn: Try<bool>(() => User(@"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled") is not 0),
        SuggestionsOn: Try<bool>(() =>
            User(@"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SystemPaneSuggestionsEnabled") is not 0
            || User(@"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SubscribedContent-338389Enabled") is not 0),
        OnlineSpeechOn: Try<bool>(() => User(@"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy", "HasAccepted") == 1),
        TypingDataOn: Try<bool>(() => User(@"Software\Microsoft\InputPersonalization", "RestrictImplicitTextCollection") is not 1),
        WebsiteLanguageOn: Try<bool>(() => User(@"Control Panel\International\User Profile", "HttpAcceptLanguageOptOut") is not 1),
        FeedbackRequestsOn: Try<bool>(() => User(@"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod") is not 0));

    /// <summary>The policy if set, else the level Settings chose; Windows' own default is optional.</summary>
    private static int? DiagnosticLevel()
        => Machine(@"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry")
           ?? Machine(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection", "AllowTelemetry")
           ?? 3;

    /// <summary>Every app with a record for this capability, Store apps and desktop programs alike.</summary>
    private static IReadOnlyList<AppAccess> Access(string capability)
    {
        var found = new List<AppAccess>();
        using var root = Registry.CurrentUser.OpenSubKey($@"{ConsentStore}\{capability}");
        if (root is null)
            return found;

        foreach (var name in root.GetSubKeyNames())
        {
            if (string.Equals(name, "NonPackaged", StringComparison.OrdinalIgnoreCase))
            {
                using var programs = root.OpenSubKey(name);
                foreach (var program in programs?.GetSubKeyNames() ?? [])
                {
                    using var key = programs!.OpenSubKey(program);
                    if (Record(key, ProgramName(program)) is { } access)
                        found.Add(access);
                }
            }
            else
            {
                using var key = root.OpenSubKey(name);
                if (Record(key, PackageName(name)) is { } access)
                    found.Add(access);
            }
        }

        return found;
    }

    private static AppAccess? Record(RegistryKey? key, string app)
    {
        if (key is null)
            return null;

        var start = key.GetValue("LastUsedTimeStart") is long s && s > 0 ? DateTime.FromFileTimeUtc(s) : (DateTime?)null;
        var stop = key.GetValue("LastUsedTimeStop") is long e ? e : -1;
        return start is null ? null : new AppAccess(app, start, InUse: stop == 0);
    }

    /// <summary>"C:#Program Files#Discord#app-1.0#Discord.exe" is how Windows files a program's path.</summary>
    public static string ProgramName(string key)
    {
        var path = key.Replace('#', '\\');
        var file = Path.GetFileNameWithoutExtension(path);

        // The name the program gives itself, "OBS Studio" rather than "obs64", where it has one.
        try
        {
            if (File.Exists(path))
            {
                var version = System.Diagnostics.FileVersionInfo.GetVersionInfo(path);
                foreach (var candidate in new[] { version.FileDescription, version.ProductName })
                {
                    if (candidate?.Trim() is { Length: > 1 and <= 40 } name)
                        return name;
                }
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
        {
        }

        return file.Length > 0 ? file : key;
    }

    /// <summary>Windows' own apps whose package names say nothing to a person.</summary>
    private static readonly Dictionary<string, string> KnownPackages = new(StringComparer.OrdinalIgnoreCase)
    {
        ["immersivecontrolpanel"] = "Settings",
        ["WindowsCamera"] = "Camera",
        ["ScreenSketch"] = "Snipping Tool",
        ["WindowsSoundRecorder"] = "Sound Recorder",
        ["WindowsMaps"] = "Maps",
        ["YourPhone"] = "Phone Link",
        ["549981C3F5F10"] = "Cortana",
    };

    /// <summary>"Microsoft.WindowsCamera_8wekyb3d8bbwe" to "WindowsCamera"; "Discord_abc" to "Discord".</summary>
    public static string PackageName(string key)
    {
        var name = key.Split('_')[0];
        var dot = name.LastIndexOf('.');
        var shortName = dot >= 0 && dot < name.Length - 1 ? name[(dot + 1)..] : name;
        return KnownPackages.GetValueOrDefault(shortName, shortName);
    }

    private static int? User(string key, string name)
    {
        using var opened = Registry.CurrentUser.OpenSubKey(key);
        return opened?.GetValue(name) as int?;
    }

    private static int? Machine(string key, string name)
    {
        using var opened = Registry.LocalMachine.OpenSubKey(key);
        return opened?.GetValue(name) as int?;
    }

    private static T? TryList<T>(Func<T?> read) where T : class
    {
        try
        {
            return read();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return null;
        }
    }

    private static T? Try<T>(Func<T?> read) where T : struct
    {
        try
        {
            return read();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return null;
        }
    }
}
