using System.Runtime.InteropServices;

namespace Nostos.Win32.Nvidia;

/// <summary>How a driver setting stores its value.</summary>
public enum DriverSettingType
{
    Dword = 0,
    Binary = 1,
    String = 2,
    WString = 3,
    Qword = 4,
    Float = 5,
}

/// <summary>
/// Where the value a profile reports for a setting actually lives.
///
/// The driver resolves a setting the way a game sees it: the game's own profile first, then the
/// global profile, then the base profile, then the compiled-in default. Which one answered is
/// the most useful thing an inspector can show, because "this game has Low Latency on" means
/// something different when it is the game's profile saying so rather than the global one.
/// </summary>
public enum DriverSettingSource
{
    /// <summary>Stored on this profile.</summary>
    Profile = 0,

    /// <summary>Inherited from the current global profile.</summary>
    Global = 1,

    /// <summary>Inherited from the base profile.</summary>
    Base = 2,

    /// <summary>Not stored anywhere: the driver's built-in default.</summary>
    Default = 3,
}

/// <summary>One profile in the driver's database.</summary>
/// <param name="Name">The profile name, which is also how Nostos identifies it.</param>
/// <param name="IsBase">True for the base profile, which every other profile inherits from.</param>
/// <param name="IsGlobal">
/// True for the current global profile: what the NVIDIA Control Panel calls Global Settings, and
/// what a game inherits from when its own profile is silent. Usually the base profile itself.
/// </param>
/// <param name="IsPredefined">True when NVIDIA ships the profile, false when someone created it.</param>
/// <param name="Applications">The executables attached to it, as the driver matches them.</param>
/// <param name="ChangedCount">How many of its values are not NVIDIA's; see <see cref="DriverSetting.IsChanged"/>.</param>
public sealed record DriverProfile(
    string Name,
    bool IsBase,
    bool IsGlobal,
    bool IsPredefined,
    int SettingCount,
    IReadOnlyList<string> Applications,
    int ChangedCount = 0);

/// <summary>A setting as a particular profile sees it.</summary>
/// <param name="Source">Where the value came from; see <see cref="DriverSettingSource"/>.</param>
/// <param name="IsPredefined">
/// True when the value in force is the one NVIDIA predefined for this profile, false when
/// somebody has changed it. Only meaningful when <paramref name="Source"/> is Profile.
/// </param>
/// <param name="PredefinedDword">NVIDIA's predefined value for this profile, when it has one.</param>
/// <param name="Dword">The value in force, for DWORD settings.</param>
/// <param name="Text">The value in force, for string settings; a hex dump for binary ones.</param>
/// <param name="IsChanged">
/// True when this profile stores a value NVIDIA did not put there. On a game's profile that is a
/// value that is not NVIDIA's predefined one. The base profile has no predefined values at all --
/// the driver reports every one of them as user-set -- so there it means a value that differs
/// from the driver's default, which is the closest honest reading.
/// </param>
public sealed record DriverSetting(
    uint Id,
    string Name,
    DriverSettingType Type,
    DriverSettingSource Source,
    bool IsPredefined,
    uint? PredefinedDword,
    uint? Dword,
    string? Text,
    bool IsChanged = false);

/// <summary>A setting the installed driver knows about, whether or not any profile sets it.</summary>
/// <param name="Values">The values the driver lists for it. Empty means any 32-bit value.</param>
public sealed record DriverSettingInfo(
    uint Id,
    string Name,
    DriverSettingType Type,
    uint? DefaultDword,
    IReadOnlyList<uint> Values);

/// <summary>
/// Reads and writes NVIDIA driver profiles.
///
/// One session is kept loaded and reused while the database on disk is unchanged. Before every
/// call the database files' sizes and timestamps are compared with what they were when the
/// session was loaded; if anything has written them -- the NVIDIA Control Panel, Profile
/// Inspector, a driver update -- the session is thrown away and loaded again. That keeps the
/// property that matters (nothing here ever saves a stale copy of the database over somebody
/// else's change) without paying a quarter of a second to reload it for every read: a single
/// change used to load it five times.
///
/// Any call that writes, and any call that fails, discards the session afterwards. A write that
/// failed half way may have left edits in the session that were never saved, and the next
/// reader must not see them.
///
/// Profiles are named, not handled: a handle is only valid inside the session that produced it,
/// and the journal needs something that still means the same profile next month.
/// </summary>
public static unsafe class DriverProfiles
{
    /// <summary>What the driver calls the profile everything inherits from.</summary>
    public const string BaseProfileName = "Base Profile";

    private static readonly object Gate = new();

    private static nint _session;
    private static DriverDatabaseStamp? _stamp;
    private static readonly Dictionary<uint, uint?> Defaults = [];

    /// <summary>Null when the NVIDIA driver interface is usable here, otherwise why not.</summary>
    public static string? Unavailable => NvApi.EnsureLoaded();

    public static bool IsAvailable => Unavailable is null;

    /// <summary>How many times the database has been loaded from disk. For tests and diagnostics.</summary>
    public static int LoadCount { get; private set; }

    // ------------------------------------------------------------------ reading

    /// <summary>
    /// Every profile in the database: the global profile first, the base profile next if it is
    /// a different one, then the rest by name.
    /// </summary>
    public static IReadOnlyList<DriverProfile> ListProfiles()
        => WithSession(session =>
        {
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            var globalHandle = CurrentGlobal(session, baseHandle);
            NvApi.Check(NvApi.GetNumProfiles(session, out var count), "GetNumProfiles");

            var profiles = new List<DriverProfile>((int)count);
            var info = Allocate(NvApi.ProfileSize);
            try
            {
                for (uint i = 0; i < count; i++)
                {
                    var status = NvApi.EnumProfiles(session, i, out var handle);
                    if (status == NvApi.EndEnumeration)
                        break;
                    NvApi.Check(status, "EnumProfiles");

                    profiles.Add(ReadProfile(session, handle, handle == baseHandle, handle == globalHandle, info));
                }
            }
            finally
            {
                NativeMemory.Free(info);
            }

            return (IReadOnlyList<DriverProfile>)profiles
                .OrderByDescending(p => p.IsGlobal)
                .ThenByDescending(p => p.IsBase)
                .ThenBy(p => p.Name, StringComparer.OrdinalIgnoreCase)
                .ToList();
        });

    /// <summary>One profile, or null when the database has none by that name.</summary>
    public static DriverProfile? ReadProfile(string profileName)
        => WithSession(session =>
        {
            if (TryOpenProfile(session, profileName) is not { } handle)
                return null;

            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            var globalHandle = CurrentGlobal(session, baseHandle);
            var info = Allocate(NvApi.ProfileSize);
            try
            {
                return ReadProfile(session, handle, handle == baseHandle, handle == globalHandle, info);
            }
            finally
            {
                NativeMemory.Free(info);
            }
        });

    /// <summary>The name of the current global profile: the one Global Settings edits.</summary>
    public static string GlobalProfileName()
        => WithSession(session =>
        {
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            var global = CurrentGlobal(session, baseHandle);
            return global == baseHandle ? BaseProfileName : ProfileNameOf(session, global);
        });

    /// <summary>The settings stored on one profile, by name. Inherited values are not listed.</summary>
    public static IReadOnlyList<DriverSetting> ReadProfileSettings(string profileName)
        => WithSession(session =>
        {
            var profile = OpenProfile(session, profileName);
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            return (IReadOnlyList<DriverSetting>)EnumSettings(session, profile, profile == baseHandle);
        });

    /// <summary>
    /// One setting as a profile resolves it, inheritance included. Null when nothing stores it
    /// and the driver's built-in default is in force.
    /// </summary>
    public static DriverSetting? ReadSetting(string profileName, uint settingId)
        => WithSession(session =>
        {
            var profile = OpenProfile(session, profileName);
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            return ReadSetting(session, profile, settingId, profile == baseHandle);
        });

    /// <summary>
    /// Several settings as one profile resolves them, in one session. A setting nothing stores
    /// maps to null: the driver's built-in default is in force.
    /// </summary>
    public static IReadOnlyDictionary<uint, DriverSetting?> ReadSettings(string profileName, IEnumerable<uint> settingIds)
        => WithSession(session =>
        {
            var profile = OpenProfile(session, profileName);
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            var resolved = new Dictionary<uint, DriverSetting?>();
            foreach (var id in settingIds)
                resolved[id] = ReadSetting(session, profile, id, profile == baseHandle);
            return (IReadOnlyDictionary<uint, DriverSetting?>)resolved;
        });

    /// <summary>
    /// The profile a program is attached to, matched on the name exactly as the driver stores
    /// it, ignoring case. Null when no profile has it.
    /// </summary>
    public static string? ProfileOfApplication(string appName)
        => WithSession(session =>
        {
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            NvApi.Check(NvApi.GetNumProfiles(session, out var count), "GetNumProfiles");
            for (uint i = 0; i < count; i++)
            {
                var status = NvApi.EnumProfiles(session, i, out var handle);
                if (status == NvApi.EndEnumeration)
                    break;
                NvApi.Check(status, "EnumProfiles");

                if (Applications(session, handle).Contains(appName, StringComparer.OrdinalIgnoreCase))
                    return handle == baseHandle ? BaseProfileName : ProfileNameOf(session, handle);
            }

            return null;
        });

    /// <summary>Every setting the installed driver knows, with its name and listed values.</summary>
    public static IReadOnlyList<DriverSettingInfo> ListKnownSettings()
    {
        RequireAvailable();
        lock (Gate)
        {
            uint count = 4096;
            var ids = new uint[count];
            fixed (uint* idPointer = ids)
                NvApi.Check(NvApi.EnumAvailableSettingIds(idPointer, ref count), "EnumAvailableSettingIds");

            var known = new List<DriverSettingInfo>((int)count);
            for (var i = 0; i < count; i++)
            {
                var id = ids[i];
                var name = NvApi.GetSettingNameFromId(id);
                if (string.IsNullOrWhiteSpace(name))
                    continue;

                known.Add(AvailableValues(id) is { } values
                    ? values with { Name = name }
                    : new DriverSettingInfo(id, name, DriverSettingType.Dword, null, []));
            }

            return known;
        }
    }

    /// <summary>
    /// The driver's default for a setting: what applies when nothing stores one. Null when the
    /// driver does not say, which is the case for the settings it does not document.
    /// </summary>
    public static uint? DriverDefaultOf(uint settingId)
    {
        RequireAvailable();
        lock (Gate)
            return DefaultLocked(settingId);
    }

    // ------------------------------------------------------------------ writing

    /// <summary>Stores a DWORD value on a profile and saves the database.</summary>
    public static void SetDword(string profileName, uint settingId, uint value)
        => WithSession(session =>
        {
            var profile = OpenProfile(session, profileName);
            var buffer = Allocate(NvApi.SettingSize);
            try
            {
                NvApi.WriteU32(buffer, 0, SettingVersion);
                NvApi.WriteU32(buffer, NvApi.SettingId, settingId);
                NvApi.WriteU32(buffer, NvApi.SettingType, (uint)DriverSettingType.Dword);
                NvApi.WriteU32(buffer, NvApi.SettingLocation, (uint)DriverSettingSource.Profile);
                NvApi.WriteU32(buffer, NvApi.SettingCurrentValue, value);
                NvApi.Check(NvApi.SetSetting(session, profile, buffer), "SetSetting");
            }
            finally
            {
                NativeMemory.Free(buffer);
            }

            NvApi.Check(NvApi.SaveSettings(session), "SaveSettings");
            return true;
        }, writes: true);

    /// <summary>
    /// Removes a value somebody stored on a profile, so it inherits again. A setting that was
    /// not stored there is already in that state, and is not an error.
    /// </summary>
    public static void DeleteSetting(string profileName, uint settingId)
        => WithSession(session =>
        {
            var profile = OpenProfile(session, profileName);
            var status = NvApi.DeleteProfileSetting(session, profile, settingId);
            if (status != NvApi.SettingNotFound)
                NvApi.Check(status, "DeleteProfileSetting");
            NvApi.Check(NvApi.SaveSettings(session), "SaveSettings");
            return true;
        }, writes: true);

    /// <summary>Puts a setting back to the value NVIDIA predefined for this profile.</summary>
    public static void RestorePredefined(string profileName, uint settingId)
        => WithSession(session =>
        {
            var profile = OpenProfile(session, profileName);
            var status = NvApi.RestoreProfileDefaultSetting(session, profile, settingId);
            if (status != NvApi.SettingNotFound)
                NvApi.Check(status, "RestoreProfileDefaultSetting");
            NvApi.Check(NvApi.SaveSettings(session), "SaveSettings");
            return true;
        }, writes: true);

    /// <summary>
    /// Attaches a program to a profile, creating the profile first when asked to. Both happen in
    /// one save, so there is never a moment where the profile exists without the program.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// The profile already exists when asked to create it, or does not exist when not; or the
    /// program already belongs to a profile. A program can only be in one.
    /// </exception>
    public static void AttachApplication(string profileName, string appName, bool createProfile)
        => WithSession(session =>
        {
            nint profile;
            if (createProfile)
            {
                if (TryOpenProfile(session, profileName) is not null)
                    throw new InvalidOperationException($"a profile called '{profileName}' already exists");

                var info = Allocate(NvApi.ProfileSize);
                try
                {
                    NvApi.WriteU32(info, 0, ProfileVersion);
                    NvApi.WriteUnicode(info + NvApi.ProfileName, profileName);
                    var created = NvApi.CreateProfile(session, info, out profile);
                    if (created == NvApi.ProfileNameInUse)
                        throw new InvalidOperationException($"a profile called '{profileName}' already exists");
                    NvApi.Check(created, "CreateProfile");
                }
                finally
                {
                    NativeMemory.Free(info);
                }
            }
            else
            {
                profile = TryOpenProfile(session, profileName)
                          ?? throw new InvalidOperationException($"the driver has no profile called '{profileName}'");
            }

            var app = Allocate(NvApi.ApplicationSize);
            try
            {
                NvApi.WriteU32(app, 0, ApplicationVersion);
                NvApi.WriteUnicode(app + NvApi.ApplicationName, appName);
                var status = NvApi.CreateApplication(session, profile, app);
                if (status == NvApi.ExecutableAlreadyInUse)
                    throw new InvalidOperationException($"'{appName}' already belongs to another profile");
                NvApi.Check(status, "CreateApplication");
            }
            finally
            {
                NativeMemory.Free(app);
            }

            NvApi.Check(NvApi.SaveSettings(session), "SaveSettings");
            return true;
        }, writes: true);

    /// <summary>
    /// Takes a program off a profile. With <paramref name="deleteProfileIfEmpty"/>, the profile
    /// goes too once nothing is attached to it any more -- which is how a profile this program
    /// created is undone. A profile or program that is already gone is the state being asked
    /// for, and is not an error.
    /// </summary>
    public static void DetachApplication(string profileName, string appName, bool deleteProfileIfEmpty)
        => WithSession(session =>
        {
            if (TryOpenProfile(session, profileName) is not { } profile)
                return true;

            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");

            var status = NvApi.DeleteApplication(session, profile, appName);
            if (status != NvApi.ExecutableNotFound)
                NvApi.Check(status, "DeleteApplication");

            // Never the base profile, whatever the caller thinks it created.
            if (deleteProfileIfEmpty && profile != baseHandle && Applications(session, profile).Count == 0)
                NvApi.Check(NvApi.DeleteProfile(session, profile), "DeleteProfile");

            NvApi.Check(NvApi.SaveSettings(session), "SaveSettings");
            return true;
        }, writes: true);

    // ------------------------------------------------------------------ plumbing

    private static readonly uint SettingVersion = NvApi.Version(NvApi.SettingSize, 1);
    private static readonly uint ProfileVersion = NvApi.Version(NvApi.ProfileSize, 1);
    private static readonly uint ApplicationVersion = NvApi.Version(NvApi.ApplicationSize, 3);
    private static readonly uint SettingValuesVersion = NvApi.Version(NvApi.SettingValuesSize, 1);

    private static void RequireAvailable()
    {
        if (Unavailable is { } reason)
            throw new InvalidOperationException($"NVIDIA driver profiles are unavailable: {reason}.");
    }

    private static T WithSession<T>(Func<nint, T> work, bool writes = false)
    {
        RequireAvailable();

        // One caller at a time in this process. NvAPI is documented as not thread-safe, and the
        // app's refresh and a click can otherwise arrive together.
        lock (Gate)
        {
            var session = Current();
            var succeeded = false;
            try
            {
                var result = work(session);
                succeeded = true;
                return result;
            }
            finally
            {
                // After a write the files on disk are newer than the stamp, and re-reading the
                // stamp now could miss a third party's save that landed in between. Loading
                // again next time is the only answer that cannot be wrong.
                if (writes || !succeeded)
                    Discard();
            }
        }
    }

    /// <summary>The loaded session, reloaded when anything has written the database since.</summary>
    private static nint Current()
    {
        // Read before loading, never after: a save that lands between the two then makes the
        // stamp look stale and costs one extra load, rather than making a stale session look
        // current.
        var stamp = DriverDatabaseStamp.Read();
        if (_session != 0 && stamp is not null && stamp == _stamp)
            return _session;

        Discard();
        NvApi.Check(NvApi.CreateSession(out var session), "CreateSession");
        var status = NvApi.LoadSettings(session);
        if (status != NvApi.Ok)
        {
            NvApi.DestroySession(session);
            NvApi.Check(status, "LoadSettings");
        }

        LoadCount++;
        _session = session;
        _stamp = stamp;
        return session;
    }

    private static void Discard()
    {
        if (_session != 0)
            NvApi.DestroySession(_session);
        _session = 0;
        _stamp = null;
    }

    private static nint CurrentGlobal(nint session, nint baseHandle)
        => NvApi.GetCurrentGlobalProfile(session, out var global) == NvApi.Ok && global != 0 ? global : baseHandle;

    private static nint OpenProfile(nint session, string profileName)
        => TryOpenProfile(session, profileName)
           ?? throw new KeyNotFoundException($"the driver has no profile called '{profileName}'");

    private static nint? TryOpenProfile(nint session, string profileName)
    {
        if (string.Equals(profileName, BaseProfileName, StringComparison.OrdinalIgnoreCase))
        {
            NvApi.Check(NvApi.GetBaseProfile(session, out var baseHandle), "GetBaseProfile");
            return baseHandle;
        }

        var status = NvApi.FindProfileByName(session, profileName, out var handle);
        if (status == NvApi.ProfileNotFound)
            return null;
        NvApi.Check(status, "FindProfileByName");
        return handle;
    }

    private static string ProfileNameOf(nint session, nint handle)
    {
        var info = Allocate(NvApi.ProfileSize);
        try
        {
            NvApi.WriteU32(info, 0, ProfileVersion);
            NvApi.Check(NvApi.GetProfileInfo(session, handle, info), "GetProfileInfo");
            return NvApi.ReadUnicode(info + NvApi.ProfileName);
        }
        finally
        {
            NativeMemory.Free(info);
        }
    }

    private static DriverProfile ReadProfile(nint session, nint handle, bool isBase, bool isGlobal, byte* info)
    {
        NativeMemory.Clear(info, NvApi.ProfileSize);
        NvApi.WriteU32(info, 0, ProfileVersion);
        NvApi.Check(NvApi.GetProfileInfo(session, handle, info), "GetProfileInfo");

        var name = NvApi.ReadUnicode(info + NvApi.ProfileName);
        var settings = EnumSettings(session, handle, isBase);

        return new DriverProfile(
            isBase ? BaseProfileName : name,
            isBase,
            isGlobal,
            NvApi.ReadU32(info, NvApi.ProfileIsPredefined) != 0,
            (int)NvApi.ReadU32(info, NvApi.ProfileNumSettings),
            Applications(session, handle),
            settings.Count(s => s.IsChanged));
    }

    /// <summary>
    /// The programs attached to a profile. All in one call: the start index EnumApplications
    /// takes is no more a position in its result than EnumSettings' is.
    /// </summary>
    private static List<string> Applications(nint session, nint handle)
    {
        var info = Allocate(NvApi.ProfileSize);
        int appCount;
        try
        {
            NvApi.WriteU32(info, 0, ProfileVersion);
            NvApi.Check(NvApi.GetProfileInfo(session, handle, info), "GetProfileInfo");
            appCount = (int)NvApi.ReadU32(info, NvApi.ProfileNumApps);
        }
        finally
        {
            NativeMemory.Free(info);
        }

        var applications = new List<string>(appCount);
        if (appCount == 0)
            return applications;

        var apps = Allocate(NvApi.ApplicationSize * appCount);
        try
        {
            for (var i = 0; i < appCount; i++)
                NvApi.WriteU32(apps + i * NvApi.ApplicationSize, 0, ApplicationVersion);

            var got = (uint)appCount;
            var status = NvApi.EnumApplications(session, handle, 0, ref got, apps);
            if (status == NvApi.EndEnumeration)
                return applications;
            NvApi.Check(status, "EnumApplications");

            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            for (var i = 0; i < Math.Min(got, (uint)appCount); i++)
            {
                var app = NvApi.ReadUnicode(apps + i * NvApi.ApplicationSize + NvApi.ApplicationName);
                if (app.Length > 0 && seen.Add(app))
                    applications.Add(app);
            }

            return applications;
        }
        finally
        {
            NativeMemory.Free(apps);
        }
    }

    /// <summary>
    /// The settings a profile stores. One call sized from the profile's own count, rather than
    /// pages: the start index EnumSettings takes is not a position in the list it returns. Asked
    /// for 32 at a time, the second page began again at the sixteenth setting, and the base
    /// profile came back with 22 duplicates and a slot of garbage. NVIDIA Profile Inspector reads
    /// them the same way.
    /// </summary>
    private static List<DriverSetting> EnumSettings(nint session, nint profile, bool isBase)
    {
        var info = Allocate(NvApi.ProfileSize);
        uint count;
        try
        {
            NvApi.WriteU32(info, 0, ProfileVersion);
            NvApi.Check(NvApi.GetProfileInfo(session, profile, info), "GetProfileInfo");
            count = NvApi.ReadU32(info, NvApi.ProfileNumSettings);
        }
        finally
        {
            NativeMemory.Free(info);
        }

        if (count == 0)
            return [];

        var buffer = Allocate(NvApi.SettingSize * (int)count);
        try
        {
            for (var i = 0; i < count; i++)
                NvApi.WriteU32(buffer + i * NvApi.SettingSize, 0, SettingVersion);

            var got = count;
            var status = NvApi.EnumSettings(session, profile, 0, ref got, buffer);
            if (status == NvApi.EndEnumeration)
                return [];
            NvApi.Check(status, "EnumSettings");

            // Repeats, and the empty slots the driver leaves when it returns fewer settings than
            // the count promised (an id of 0xFFFFFFFF or 0), are dropped.
            var seen = new HashSet<uint>();
            var settings = new List<DriverSetting>((int)got);
            for (var i = 0; i < Math.Min(got, count); i++)
            {
                var setting = ReadSetting(buffer + i * NvApi.SettingSize, isBase);
                if (setting.Id is not (0 or uint.MaxValue) && seen.Add(setting.Id))
                    settings.Add(setting);
            }

            return settings;
        }
        finally
        {
            NativeMemory.Free(buffer);
        }
    }

    private static DriverSetting? ReadSetting(nint session, nint profile, uint settingId, bool isBase)
    {
        var buffer = Allocate(NvApi.SettingSize);
        try
        {
            NvApi.WriteU32(buffer, 0, SettingVersion);
            var status = NvApi.GetSetting(session, profile, settingId, buffer);
            if (status == NvApi.SettingNotFound)
                return null;
            NvApi.Check(status, "GetSetting");
            return ReadSetting(buffer, isBase);
        }
        finally
        {
            NativeMemory.Free(buffer);
        }
    }

    private static DriverSetting ReadSetting(byte* setting, bool isBase)
    {
        var id = NvApi.ReadU32(setting, NvApi.SettingId);
        var type = (DriverSettingType)NvApi.ReadU32(setting, NvApi.SettingType);
        var source = (DriverSettingSource)NvApi.ReadU32(setting, NvApi.SettingLocation);
        var isPredefined = NvApi.ReadU32(setting, NvApi.SettingIsCurrentPredefined) != 0;
        var predefinedValid = NvApi.ReadU32(setting, NvApi.SettingIsPredefinedValid) != 0;

        var name = NvApi.ReadUnicode(setting + NvApi.SettingName);
        if (string.IsNullOrWhiteSpace(name))
            name = NvApi.GetSettingNameFromId(id) ?? DriverSettingLabels.NameOf(id) ?? $"0x{id:X8}";

        uint? dword = null, predefined = null;
        string? text = null;
        var current = setting + NvApi.SettingCurrentValue;

        switch (type)
        {
            case DriverSettingType.Dword:
                dword = NvApi.ReadU32(current, 0);
                if (predefinedValid)
                    predefined = NvApi.ReadU32(setting, NvApi.SettingPredefinedValue);
                break;

            case DriverSettingType.WString:
            case DriverSettingType.String:
                text = NvApi.ReadUnicode(current);
                break;

            case DriverSettingType.Qword:
                text = $"0x{*(ulong*)current:X16}";
                break;

            case DriverSettingType.Float:
                text = (*(float*)current).ToString(System.Globalization.CultureInfo.InvariantCulture);
                break;

            case DriverSettingType.Binary:
                var length = (int)Math.Min(NvApi.ReadU32(current, 0), 4096u);
                text = Convert.ToHexString(new ReadOnlySpan<byte>(current + 4, length));
                break;
        }

        var changed = source == DriverSettingSource.Profile && !isPredefined
            && (!isBase || (dword is { } value && DefaultLocked(id) is { } fallback && value != fallback));

        return new DriverSetting(id, name, type, source, isPredefined, predefined, dword, text, changed);
    }

    /// <summary>The driver's default for one setting, asked once per process. Call under <see cref="Gate"/>.</summary>
    private static uint? DefaultLocked(uint settingId)
    {
        if (Defaults.TryGetValue(settingId, out var known))
            return known;

        var value = AvailableValues(settingId)?.DefaultDword ?? DriverSettingLabels.DefaultOf(settingId);
        Defaults[settingId] = value;
        return value;
    }

    private static DriverSettingInfo? AvailableValues(uint settingId)
    {
        var values = Allocate(NvApi.SettingValuesSize);
        try
        {
            NvApi.WriteU32(values, 0, SettingValuesVersion);
            uint max = NvApi.MaxSettingValues;
            if (NvApi.EnumAvailableSettingValues(settingId, ref max, values) != NvApi.Ok)
                return null;

            var type = (DriverSettingType)NvApi.ReadU32(values, NvApi.SettingValuesType);
            if (type != DriverSettingType.Dword)
                return new DriverSettingInfo(settingId, "", type, null, []);

            var listed = new List<uint>();
            var n = Math.Min(NvApi.ReadU32(values, NvApi.SettingValuesCount), (uint)NvApi.MaxSettingValues);
            for (var v = 0; v < n; v++)
                listed.Add(NvApi.ReadU32(values, NvApi.SettingValuesList + v * NvApi.ValueUnionBytes));

            // The driver lists the enum's MIN and MAX aliases as values too, so 0 and 5 turn up
            // twice in "power management mode". Once each is the honest list.
            return new DriverSettingInfo(
                settingId, "", type, NvApi.ReadU32(values, NvApi.SettingValuesDefault), [.. listed.Distinct()]);
        }
        finally
        {
            NativeMemory.Free(values);
        }
    }

    private static byte* Allocate(int bytes) => (byte*)NativeMemory.AllocZeroed((nuint)bytes);
}

/// <summary>
/// The size and last-write time of each file the driver keeps its settings database in.
///
/// Two stamps are equal only when every file is. That is what lets a loaded session be reused:
/// the NVIDIA Control Panel, Profile Inspector and the driver's own updater all save by writing
/// these files, and any of them doing so changes a stamp.
/// </summary>
public sealed record DriverDatabaseStamp(string Signature)
{
    /// <summary>The files a save writes. nvAppTimestamps is left out: it changes when a game starts.</summary>
    public static readonly IReadOnlyList<string> Files = ["nvdrsdb0.bin", "nvdrsdb1.bin", "nvdrssel.bin"];

    public static string DefaultDirectory { get; } = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "NVIDIA Corporation", "Drs");

    /// <summary>
    /// The current stamp, or null when it cannot be read -- no such folder, none of the files,
    /// or access refused. Null never equals anything, so a session is then loaded every time,
    /// which is slow and always right.
    /// </summary>
    public static DriverDatabaseStamp? Read(string? directory = null)
    {
        try
        {
            var folder = directory ?? DefaultDirectory;
            var parts = new List<string>(Files.Count);
            var any = false;
            foreach (var name in Files)
            {
                var file = new FileInfo(Path.Combine(folder, name));
                if (file.Exists)
                {
                    any = true;
                    parts.Add($"{name}:{file.Length}:{file.LastWriteTimeUtc.Ticks}");
                }
                else
                {
                    parts.Add($"{name}:missing");
                }
            }

            return any ? new DriverDatabaseStamp(string.Join('|', parts)) : null;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return null;
        }
    }
}
