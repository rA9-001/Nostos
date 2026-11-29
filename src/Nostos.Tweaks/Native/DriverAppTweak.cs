using System.Text.Json.Nodes;
using Nostos.Core.Abstractions;
using Nostos.Win32.Nvidia;

namespace Nostos.Tweaks.Native;

/// <summary>
/// A program attached to an NVIDIA driver profile -- and, when the profile did not exist yet,
/// the profile itself -- as a reversible change.
///
/// This is how a game NVIDIA has never heard of gets settings of its own: make a profile for
/// it, attach its .exe, then change settings on that profile like any other. Undoing it takes
/// the program off again, and deletes the profile if this created it and nothing else is
/// attached to it any more. Settings changed on that profile are separate changes with their
/// own undo; reverting everything puts those back first, because the journal is undone newest
/// first.
///
/// Ids look like <c>nvidia-app:My Game|mygame.exe</c>. The bar cannot appear in a file name, so
/// splitting at the last one is unambiguous even for a profile whose name contains one.
///
/// Programs are named by file name alone, never by path. The driver lets a program belong to
/// only one profile, and a path and a bare name for the same file are where its own bookkeeping
/// is known to go wrong (Profile Inspector carries a workaround for exactly that); a bare name
/// keeps the question "which profile has this program" one this class can answer exactly.
/// </summary>
public sealed class DriverAppTweak : ITweak
{
    public const string IdPrefix = "nvidia-app:";

    /// <summary>
    /// Set to <c>true</c> when the profile is meant to be new. Without it, a profile that does
    /// not exist is refused rather than created, so a typo in "add to this profile" cannot
    /// quietly make a second one.
    /// </summary>
    public const string CreateOption = "create";

    private DriverAppTweak(string profile, string application)
    {
        Profile = profile;
        Application = application;
        Metadata = new TweakMetadata
        {
            Id = IdFor(profile, application),
            Title = $"NVIDIA: {application} on '{profile}'",
            Summary = $"Attaches {application} to the NVIDIA driver profile '{profile}', creating the profile if asked to.",
            Category = TweakCategories.Performance,
            Scope = TweakScope.Machine,
            RequiresElevation = false,
            Lifetime = TweakLifetime.Persistent,
            ReappliesOnDrift = false,
            Risk = Risk.Safe,
            Evidence = Evidence.Plausible,
            Tags = ["nvidia", "driver-profile"],
        };
    }

    public TweakMetadata Metadata { get; }

    public string Profile { get; }

    public string Application { get; }

    public static bool Owns(string tweakId)
        => tweakId.StartsWith(IdPrefix, StringComparison.OrdinalIgnoreCase);

    public static string IdFor(string profile, string application) => $"{IdPrefix}{profile}|{application}";

    public static bool TryParse(string tweakId, out string profile, out string application)
    {
        profile = "";
        application = "";
        if (!Owns(tweakId))
            return false;

        var rest = tweakId[IdPrefix.Length..];
        var bar = rest.LastIndexOf('|');
        if (bar <= 0 || bar == rest.Length - 1)
            return false;

        profile = rest[..bar];
        application = rest[(bar + 1)..];
        return CheckApplication(application) is null && CheckProfile(profile) is null;
    }

    public static ITweak? TryCreate(string tweakId)
        => TryParse(tweakId, out var profile, out var application) ? new DriverAppTweak(profile, application) : null;

    /// <summary>"NVIDIA: mygame.exe on 'My Game'", for History. Null when the id is not one of these.</summary>
    public static string? TitleFor(string tweakId)
        => TryParse(tweakId, out var profile, out var application) ? $"NVIDIA: {application} on '{profile}'" : null;

    /// <summary>
    /// Why a name cannot be attached, or null when it can: a bare file name ending in .exe, with
    /// no folder in it and nothing Windows would refuse in a file name.
    /// </summary>
    public static NameProblem? CheckApplication(string? application)
    {
        if (string.IsNullOrWhiteSpace(application))
            return new("app.empty", "enter the program's file name, such as mygame.exe");
        if (application != application.Trim())
            return new("app.spaces", "the program's name starts or ends with a space");
        if (application.IndexOfAny(['\\', '/']) >= 0)
            return new("app.folder", "enter the file name only, such as mygame.exe, without a folder");
        if (application.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
            return new("app.invalid", $"'{application}' is not a valid file name");
        if (!application.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) || application.Length <= 4)
            return new("app.notexe", "the program's name has to end in .exe");
        if (application.Length > 255)
            return new("app.long", "the program's name is longer than Windows allows");
        return null;
    }

    /// <summary>Why a profile name cannot be used, or null when it can.</summary>
    public static NameProblem? CheckProfile(string? profile)
    {
        if (string.IsNullOrWhiteSpace(profile))
            return new("profile.empty", "enter a name for the profile");
        if (profile != profile.Trim())
            return new("profile.spaces", "the profile's name starts or ends with a space");
        if (profile.Length > 2000)
            return new("profile.long", "the profile's name is too long");
        return null;
    }

    // ------------------------------------------------------------------ ITweak

    public Task<Applicability> CheckApplicabilityAsync(TweakContext context, CancellationToken ct = default)
    {
        if (DriverProfiles.Unavailable is { } reason)
            return Task.FromResult(Applicability.No(reason));

        var create = context.GetBool(CreateOption, false);
        var target = DriverProfiles.ReadProfile(Profile);
        var exists = target is not null;

        // Every game already inherits from these; a program attached to one would be matched
        // against all of them by name.
        if (target is { IsBase: true } or { IsGlobal: true }
            || string.Equals(Profile, DriverProfiles.BaseProfileName, StringComparison.OrdinalIgnoreCase))
        {
            return Task.FromResult(Applicability.No(
                $"programs cannot be attached to '{Profile}', which every game already inherits from"));
        }
        var owner = DriverProfiles.ProfileOfApplication(Application);

        // Already done is not a refusal; Read reports it and the engine says "already applied".
        if (owner is not null && string.Equals(owner, Profile, StringComparison.OrdinalIgnoreCase))
            return Task.FromResult(Applicability.Applicable);

        if (owner is not null)
        {
            return Task.FromResult(Applicability.No(
                $"{Application} already belongs to the profile '{owner}'. A program can only be in one " +
                "profile, so change that profile's settings instead"));
        }

        if (create && exists)
        {
            return Task.FromResult(Applicability.No(
                $"a profile called '{Profile}' already exists. Pick it in the list and add the program there"));
        }

        if (!create && !exists)
            return Task.FromResult(Applicability.No($"the driver has no profile called '{Profile}'"));

        return Task.FromResult(Applicability.Applicable);
    }

    public Task<TweakState> ReadAsync(TweakContext context, CancellationToken ct = default)
    {
        // Only the target profile is looked at. Which other profile might have the program is a
        // question for the applicability check, and asking it here would scan eight thousand
        // profiles on every read.
        var profile = DriverProfiles.ReadProfile(Profile);
        var attached = profile is not null
                       && profile.Applications.Contains(Application, StringComparer.OrdinalIgnoreCase);

        return Task.FromResult(new TweakState(
            attached,
            profile is null
                ? $"there is no profile called '{Profile}'"
                : attached
                    ? $"{Application} is attached to '{Profile}'"
                    : $"{Application} is not attached to '{Profile}'"));
    }

    public Task<TweakSnapshot> CaptureAsync(TweakContext context, CancellationToken ct = default)
        => Task.FromResult(TweakSnapshot.Create(Metadata.Id, new JsonObject
        {
            ["profile"] = Profile,
            ["application"] = Application,

            // What decides whether undoing this deletes the profile. Only a profile that did not
            // exist before this change is ever deleted by undoing it.
            ["profileExisted"] = DriverProfiles.ReadProfile(Profile) is not null,
        }));

    public Task ApplyAsync(TweakContext context, CancellationToken ct = default)
    {
        var create = DriverProfiles.ReadProfile(Profile) is null;
        if (create && !context.GetBool(CreateOption, false))
            throw new InvalidOperationException($"the driver has no profile called '{Profile}'");

        DriverProfiles.AttachApplication(Profile, Application, create);
        context.Log.Info(create
            ? $"{Metadata.Id}: created the profile and attached {Application}"
            : $"{Metadata.Id}: attached {Application}");
        return Task.CompletedTask;
    }

    public Task RevertAsync(TweakSnapshot snapshot, TweakContext context, CancellationToken ct = default)
    {
        // A snapshot without the flag is treated as "the profile existed": the cautious reading,
        // because the other one deletes a profile.
        var existed = snapshot.Data["profileExisted"]?.GetValue<bool>() ?? true;
        DriverProfiles.DetachApplication(Profile, Application, deleteProfileIfEmpty: !existed);
        context.Log.Info($"{Metadata.Id}: detached {Application}" + (existed ? "" : " and removed the profile if empty"));
        return Task.CompletedTask;
    }

    public async Task<bool> VerifyAsync(TweakContext context, CancellationToken ct = default)
        => (await ReadAsync(context, ct).ConfigureAwait(false)).IsApplied;
}

/// <summary>
/// A name the NVIDIA tab cannot use, and why: <paramref name="Key"/> names the translated reason
/// (under <c>nvidia.name.</c>), <paramref name="Message"/> is the English one the CLI and the
/// log print.
/// </summary>
public sealed record NameProblem(string Key, string Message);

/// <summary>Everything the NVIDIA tab changes, by id: settings and attached programs.</summary>
public static class NvidiaChanges
{
    /// <summary>True for any id the NVIDIA tab produces.</summary>
    public static bool Owns(string tweakId) => DriverSettingTweak.Owns(tweakId) || DriverAppTweak.Owns(tweakId);

    /// <summary>The registry's resolver for both kinds.</summary>
    public static ITweak? TryCreate(string tweakId)
        => DriverSettingTweak.TryCreate(tweakId) ?? DriverAppTweak.TryCreate(tweakId);

    /// <summary>A readable title for a journal line, or null when the id is not one of these.</summary>
    public static string? TitleFor(string tweakId)
        => DriverSettingTweak.TitleFor(tweakId) ?? DriverAppTweak.TitleFor(tweakId);
}
