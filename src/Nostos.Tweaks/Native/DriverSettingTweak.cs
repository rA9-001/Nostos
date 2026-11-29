using System.Globalization;
using System.Text.Json.Nodes;
using Nostos.Core.Abstractions;
using Nostos.Win32.Nvidia;

namespace Nostos.Tweaks.Native;

/// <summary>
/// One NVIDIA driver setting on one driver profile, as a reversible change.
///
/// These are not in the catalog. The driver has thousands of profiles and over a hundred
/// settings, and which ones matter is a decision about a particular game, not something this
/// program can rate. The NVIDIA tab builds the id for the cell somebody edits, and the registry
/// resolves it through <see cref="TryCreate"/>. After that it is an ordinary tweak: the prior
/// value goes to the journal before the driver is touched, a failed save rolls back, and
/// <c>nos revert --all</c> puts it back with everything else.
///
/// Ids look like <c>nvidia:Base Profile:1057EB71</c>: the profile by name, because a handle
/// means nothing outside the session that produced it, and the setting by its hex id. The value
/// to set travels as the <c>value</c> option, which the journal keeps as the record of what was
/// asked for. <c>value=reset</c> asks for NVIDIA's own state back instead: the value NVIDIA
/// predefined for this profile, or no value at all so the setting is inherited again.
/// </summary>
public sealed class DriverSettingTweak : ITweak
{
    /// <summary>The prefix that marks an id as a driver setting rather than a catalog tweak.</summary>
    public const string IdPrefix = "nvidia:";

    /// <summary>The option that carries the value to set.</summary>
    public const string ValueOption = "value";

    /// <summary>The <see cref="ValueOption"/> that asks for NVIDIA's own state rather than a number.</summary>
    public const string ResetValue = "reset";

    private DriverSettingTweak(string profile, uint settingId)
    {
        Profile = profile;
        SettingId = settingId;

        var name = DriverSettingLabels.NameOf(settingId) ?? $"0x{settingId:X8}";
        Metadata = new TweakMetadata
        {
            Id = IdFor(profile, settingId),
            Title = $"NVIDIA: {name}",
            Summary = $"Driver setting 0x{settingId:X8} on the profile '{profile}'.",
            Category = TweakCategories.Performance,

            // The database is machine-wide: one profile serves every user. But the driver takes
            // the write from the signed-in user, the way the NVIDIA Control Panel does, so the
            // window carries these out itself rather than asking the service -- see
            // SplitBackend. That also keeps them working with a service built before they existed.
            Scope = TweakScope.Machine,
            RequiresElevation = false,
            Lifetime = TweakLifetime.Persistent,
            ReappliesOnDrift = false,

            // Raw driver settings carry no evidence rating, because the program cannot honestly
            // give them one. The tab says so; this only satisfies the type.
            Risk = Risk.Moderate,
            Evidence = Evidence.Plausible,
            Tags = ["nvidia", "driver-profile"],
        };
    }

    public TweakMetadata Metadata { get; }

    public string Profile { get; }

    public uint SettingId { get; }

    /// <summary>True when an id names a driver setting.</summary>
    public static bool Owns(string tweakId)
        => tweakId.StartsWith(IdPrefix, StringComparison.OrdinalIgnoreCase);

    public static string IdFor(string profile, uint settingId)
        => $"{IdPrefix}{profile}:{settingId:X8}";

    /// <summary>
    /// Splits an id back into its profile and setting. The setting is everything after the last
    /// colon, so a profile whose name contains a colon still round-trips.
    /// </summary>
    public static bool TryParse(string tweakId, out string profile, out uint settingId)
    {
        profile = "";
        settingId = 0;
        if (!Owns(tweakId))
            return false;

        var rest = tweakId[IdPrefix.Length..];
        var colon = rest.LastIndexOf(':');
        if (colon <= 0 || colon == rest.Length - 1)
            return false;

        profile = rest[..colon];
        return uint.TryParse(rest[(colon + 1)..], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out settingId);
    }

    /// <summary>
    /// A readable name for a journal line, e.g. "NVIDIA: Power management mode (Base Profile)".
    /// Null when the id is not a driver setting. Needs no driver: History shows these lines on a
    /// machine whose NVIDIA card has since been taken out.
    /// </summary>
    public static string? TitleFor(string tweakId)
        => TryParse(tweakId, out var profile, out var settingId)
            ? $"NVIDIA: {DriverSettingLabels.NameOf(settingId) ?? $"0x{settingId:X8}"} ({profile})"
            : null;

    /// <summary>The resolver the registry is built with. Null for anything that is not a driver setting.</summary>
    public static ITweak? TryCreate(string tweakId)
        => TryParse(tweakId, out var profile, out var settingId) ? new DriverSettingTweak(profile, settingId) : null;

    /// <summary>Reads "0x00000001" or "1". Null when it is neither.</summary>
    public static uint? ParseValue(string? text)
    {
        if (string.IsNullOrWhiteSpace(text))
            return null;

        var trimmed = text.Trim();
        if (trimmed.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
        {
            return uint.TryParse(trimmed[2..], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var hex)
                ? hex
                : null;
        }

        return uint.TryParse(trimmed, NumberStyles.None, CultureInfo.InvariantCulture, out var number) ? number : null;
    }

    // ------------------------------------------------------------------ ITweak

    /// <summary>True when the options ask for NVIDIA's own state rather than a number.</summary>
    public static bool IsReset(TweakContext context)
        => string.Equals(context.GetString(ValueOption)?.Trim(), ResetValue, StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// Why a value cannot be set on this setting, or null when it can. A value outside the range
    /// NVIDIA's SDK declares, and not one of the values it names, is refused before anything is
    /// journaled -- "1100" frames per second is a typo, not a request.
    /// </summary>
    public string? RefusalFor(uint value)
    {
        if (DriverSettingLabels.IsKnownValue(SettingId, value))
            return null;

        var (min, max) = DriverSettingLabels.RangeOf(SettingId)!.Value;
        return $"{value} is outside the range NVIDIA documents for this setting ({min} to {max})";
    }

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
    {
        if (DriverProfiles.Unavailable is { } reason)
            return Task.FromResult(Applicability.No(reason));

        // Only when a value is asked for: a status read carries no options, and is not a request
        // to set anything.
        var text = context.GetString(ValueOption);
        if (text is null || IsReset(context))
            return Task.FromResult(Applicability.Applicable);

        if (ParseValue(text) is not { } value)
            return Task.FromResult(Applicability.No($"'{text}' is not a value; use hex such as 0x00000001, or a plain number"));

        return Task.FromResult(RefusalFor(value) is { } refusal
            ? Applicability.No(refusal)
            : Applicability.Applicable);
    }

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
    {
        var setting = DriverProfiles.ReadSetting(Profile, SettingId);

        bool isApplied;
        if (IsReset(context))
        {
            // NVIDIA's state is either nothing stored here, or NVIDIA's own value stored here.
            isApplied = setting is null || setting.Source != DriverSettingSource.Profile || setting.IsPredefined;
        }
        else
        {
            var requested = ParseValue(context.GetString(ValueOption));
            isApplied = requested is not null
                        && setting is { Source: DriverSettingSource.Profile, Type: DriverSettingType.Dword }
                        && setting.Dword == requested;
        }

        return Task.FromResult(new TweakState(isApplied, Describe(setting)));
    }

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
    {
        var setting = DriverProfiles.ReadSetting(Profile, SettingId);
        if (setting is { Type: not DriverSettingType.Dword })
        {
            throw new NotSupportedException(
                $"0x{SettingId:X8} is a {setting.Type} setting; only DWORD settings can be changed here.");
        }

        // Three different prior states, and each one goes back a different way: inherited (the
        // profile did not store it), NVIDIA's predefined value for this profile, or a value
        // somebody set. Recording which one it was is what lets revert put back the same state
        // rather than the same number.
        var stored = setting is { Source: DriverSettingSource.Profile };
        return Task.FromResult(TweakSnapshot.Create(Metadata.Id, new JsonObject
        {
            ["profile"] = Profile,
            ["settingId"] = $"{SettingId:X8}",
            ["stored"] = stored,
            ["predefined"] = stored && setting!.IsPredefined,
            ["value"] = stored ? setting!.Dword : null,
            ["description"] = Describe(setting),
        }));
    }

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
    {
        if (IsReset(context))
        {
            // NVIDIA's predefined value where it has one; otherwise take the value off the
            // profile so it inherits, which on the base profile means the driver's default.
            var setting = DriverProfiles.ReadSetting(Profile, SettingId);
            if (setting is { Source: DriverSettingSource.Profile, PredefinedDword: not null })
                DriverProfiles.RestorePredefined(Profile, SettingId);
            else
                DriverProfiles.DeleteSetting(Profile, SettingId);

            context.Log.Info($"{Metadata.Id}: reset to NVIDIA's state");
            return Task.CompletedTask;
        }

        var value = ParseValue(context.GetString(ValueOption))
                    ?? throw new ArgumentException(
                        $"{Metadata.Id}: pass the value to set as {ValueOption}=0x... or a decimal number.");
        if (RefusalFor(value) is { } refusal)
            throw new ArgumentException($"{Metadata.Id}: {refusal}.");

        DriverProfiles.SetDword(Profile, SettingId, value);
        context.Log.Info($"{Metadata.Id}: set to {DriverSettingLabels.Describe(SettingId, value)}");
        return Task.CompletedTask;
    }

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
    {
        var data = snapshot.Data;
        var stored = data["stored"]?.GetValue<bool>() ?? false;
        var predefined = data["predefined"]?.GetValue<bool>() ?? false;
        var prior = data["value"]?.GetValue<uint>();

        try
        {
            if (!stored)
                DriverProfiles.DeleteSetting(Profile, SettingId);
            else if (predefined)
                DriverProfiles.RestorePredefined(Profile, SettingId);
            else if (prior is { } value)
                DriverProfiles.SetDword(Profile, SettingId, value);
            else
                throw new InvalidDataException($"{Metadata.Id}: snapshot says the value was stored but not what it was.");
        }
        catch (KeyNotFoundException)
        {
            // The profile is gone -- deleted in the Control Panel, or dropped by a driver
            // update. There is nothing left to put the value back on, which is the state a
            // revert is trying to reach anyway.
            context.Log.Warn($"{Metadata.Id}: the profile no longer exists; nothing to restore");
        }

        return Task.CompletedTask;
    }

    public async Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => (await ReadAsync(context, ct).ConfigureAwait(false)).IsApplied;

    private string Describe(DriverSetting? setting)
    {
        var name = setting?.Name ?? DriverSettingLabels.NameOf(SettingId) ?? $"0x{SettingId:X8}";
        if (setting is null)
            return $"{name} = driver default ({Profile})";

        var value = setting.Type == DriverSettingType.Dword && setting.Dword is { } dword
            ? DriverSettingLabels.Describe(SettingId, dword)
            : setting.Text ?? "";

        var where = setting.Source switch
        {
            DriverSettingSource.Profile when setting.IsPredefined => "NVIDIA's predefined value",
            DriverSettingSource.Profile => "set on this profile",
            DriverSettingSource.Global => "inherited from the global profile",
            DriverSettingSource.Base => "inherited from the base profile",
            _ => "driver default",
        };

        return $"{name} = {value}, {where} ({Profile})";
    }
}
