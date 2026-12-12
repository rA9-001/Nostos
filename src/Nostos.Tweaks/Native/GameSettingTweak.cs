using System.Text.Json.Nodes;
using Nostos.Core.Abstractions;
using Nostos.Win32.Games;
using Nostos.Win32.Services;

namespace Nostos.Tweaks.Native;

/// <summary>
/// One per-program graphics setting for one game, as a reversible change: which GPU it runs on,
/// optimizations for windowed games, or fullscreen optimizations.
///
/// Like the NVIDIA settings, these are not in the catalog -- there is one per game per setting
/// -- and are resolved from their id. Ids look like <c>game:gpu:C:\Games\Foo\foo.exe</c>: the
/// setting, then the program's full path, which is how Windows keys them. The value travels as
/// the <c>value</c> option and the journal keeps it.
///
/// Values: <c>gpu</c> takes 1 (power saving) or 2 (high performance); <c>windowed</c> takes 1
/// (on) or 0 (off); <c>fullscreen</c> takes 1 (fullscreen optimizations off). Every setting also
/// takes <c>default</c>, which takes the setting off so Windows decides again. Undo puts back
/// exactly what was there before, including "nothing".
///
/// User-scoped: these live in the signed-in user's own registry hive, so the window makes them
/// itself, never the service, whose HKCU is SYSTEM's.
/// </summary>
public sealed class GameSettingTweak : ITweak
{
    public const string IdPrefix = "game:";
    public const string ValueOption = "value";
    public const string DefaultValue = "default";

    /// <summary>Optimizations for windowed games arrived in Windows 11 22H2.</summary>
    public const int WindowedOptimizationsBuild = 22621;

    private readonly GameGraphicsStore _store;

    private GameSettingTweak(GameSetting setting, string executable, GameGraphicsStore store)
    {
        Setting = setting;
        Executable = executable;
        _store = store;
        Metadata = new TweakMetadata
        {
            Id = IdFor(setting, executable),
            Title = TitleOf(setting, executable),
            Summary = $"{NameOf(setting)} for {executable}, the way Windows' own setting for it is stored.",
            Category = TweakCategories.Performance,
            Scope = TweakScope.User,
            RequiresElevation = false,
            Lifetime = TweakLifetime.Persistent,
            ReappliesOnDrift = false,
            Risk = Risk.Safe,
            Evidence = Evidence.Plausible,
            Tags = ["game", "graphics"],
        };
    }

    public TweakMetadata Metadata { get; }

    public GameSetting Setting { get; }

    public string Executable { get; }

    public static bool Owns(string tweakId) => tweakId.StartsWith(IdPrefix, StringComparison.OrdinalIgnoreCase);

    public static string IdFor(GameSetting setting, string executable) => $"{IdPrefix}{Token(setting)}:{executable}";

    private static string Token(GameSetting setting) => setting switch
    {
        GameSetting.GpuPreference => "gpu",
        GameSetting.WindowedOptimizations => "windowed",
        _ => "fullscreen",
    };

    public static bool TryParse(string tweakId, out GameSetting setting, out string executable)
    {
        setting = default;
        executable = "";
        if (!Owns(tweakId))
            return false;

        var rest = tweakId[IdPrefix.Length..];
        var colon = rest.IndexOf(':');
        if (colon <= 0)
            return false;

        GameSetting? parsed = rest[..colon].ToLowerInvariant() switch
        {
            "gpu" => GameSetting.GpuPreference,
            "windowed" => GameSetting.WindowedOptimizations,
            "fullscreen" => GameSetting.FullscreenOptimizationsOff,
            _ => null,
        };

        executable = rest[(colon + 1)..];
        if (parsed is null || !IsProgramPath(executable))
            return false;

        setting = parsed.Value;
        return true;
    }

    /// <summary>A full path to a .exe, with nothing in it Windows would refuse.</summary>
    public static bool IsProgramPath(string path)
        => Path.IsPathFullyQualified(path)
           && path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
           && path.IndexOfAny(Path.GetInvalidPathChars()) < 0
           && Path.GetFileName(path).IndexOfAny(Path.GetInvalidFileNameChars()) < 0;

    public static ITweak? TryCreate(string tweakId) => TryCreate(tweakId, GameGraphicsStore.Current);

    /// <summary>The same, against another registry location: what the tests use.</summary>
    public static ITweak? TryCreate(string tweakId, GameGraphicsStore store)
        => TryParse(tweakId, out var setting, out var executable) ? new GameSettingTweak(setting, executable, store) : null;

    public static string? TitleFor(string tweakId)
        => TryParse(tweakId, out var setting, out var executable) ? TitleOf(setting, executable) : null;

    private static string TitleOf(GameSetting setting, string executable)
        => $"Game: {NameOf(setting)} for {Path.GetFileName(executable)}";

    private static string NameOf(GameSetting setting) => setting switch
    {
        GameSetting.GpuPreference => "graphics processor",
        GameSetting.WindowedOptimizations => "optimizations for windowed games",
        _ => "fullscreen optimizations",
    };

    /// <summary>The values a setting accepts, besides <see cref="DefaultValue"/>.</summary>
    public static IReadOnlyList<string> ValuesOf(GameSetting setting) => setting switch
    {
        GameSetting.GpuPreference => ["1", "2"],
        GameSetting.WindowedOptimizations => ["0", "1"],
        _ => ["1"],
    };

    /// <summary>The value asked for, as stored: null for "default".</summary>
    private string? Requested(TweakContext context)
    {
        var value = context.GetString(ValueOption)?.Trim();
        return value is null || string.Equals(value, DefaultValue, StringComparison.OrdinalIgnoreCase) ? null : value;
    }

    // ------------------------------------------------------------------ ITweak

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
    {
        if (Setting == GameSetting.WindowedOptimizations && SystemInfo.Build < WindowedOptimizationsBuild)
            return Task.FromResult(Applicability.No("optimizations for windowed games need Windows 11 version 22H2 or later"));

        // A status read carries no value and is not a request to change anything.
        var value = context.GetString(ValueOption)?.Trim();
        if (value is null)
            return Task.FromResult(Applicability.Applicable);

        if (!string.Equals(value, DefaultValue, StringComparison.OrdinalIgnoreCase) && !ValuesOf(Setting).Contains(value))
            return Task.FromResult(Applicability.No($"'{value}' is not a value for {NameOf(Setting)}"));

        if (!File.Exists(Executable))
            return Task.FromResult(Applicability.No($"{Executable} is not there any more"));

        return Task.FromResult(Applicability.Applicable);
    }

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
    {
        var current = _store.Read(Setting, Executable);
        var requested = Requested(context);
        return Task.FromResult(new TweakState(
            string.Equals(current, requested, StringComparison.OrdinalIgnoreCase),
            $"{NameOf(Setting)} for {Path.GetFileName(Executable)}: {current ?? "Windows default"}"));
    }

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(TweakSnapshot.Create(Metadata.Id, new JsonObject
        {
            ["executable"] = Executable,
            ["setting"] = Token(Setting),
            ["value"] = _store.Read(Setting, Executable),
        }));

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
    {
        var value = Requested(context);
        _store.Write(Setting, Executable, value);
        context.Log.Info($"{Metadata.Id}: set to {value ?? "Windows default"}");
        return Task.CompletedTask;
    }

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
    {
        var prior = snapshot.Data["value"]?.GetValue<string>();
        _store.Write(Setting, Executable, prior);
        context.Log.Info($"{Metadata.Id}: put back to {prior ?? "Windows default"}");
        return Task.CompletedTask;
    }

    public async Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => (await ReadAsync(context, ct).ConfigureAwait(false)).IsApplied;
}

/// <summary>Everything the Games tab changes, by id.</summary>
public static class GameChanges
{
    public static bool Owns(string tweakId) => GameSettingTweak.Owns(tweakId);

    public static ITweak? TryCreate(string tweakId) => GameSettingTweak.TryCreate(tweakId);

    public static string? TitleFor(string tweakId) => GameSettingTweak.TitleFor(tweakId);
}

/// <summary>
/// Changes the window makes itself, as the signed-in user, and the service leaves alone: NVIDIA
/// driver profiles and per-game settings. One place, so the service and the window cannot
/// disagree about which these are.
/// </summary>
public static class AppMadeChanges
{
    public static bool Owns(string tweakId) => NvidiaChanges.Owns(tweakId) || GameChanges.Owns(tweakId);

    public static ITweak? TryCreate(string tweakId) => NvidiaChanges.TryCreate(tweakId) ?? GameChanges.TryCreate(tweakId);

    public static string? TitleFor(string tweakId) => NvidiaChanges.TitleFor(tweakId) ?? GameChanges.TitleFor(tweakId);
}
