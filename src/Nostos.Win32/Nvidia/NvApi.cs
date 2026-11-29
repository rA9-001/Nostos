using System.Runtime.InteropServices;

namespace Nostos.Win32.Nvidia;

/// <summary>
/// The slice of NVIDIA's NvAPI that reads and writes driver profiles ("DRS").
///
/// NvAPI has one export, <c>nvapi_QueryInterface</c>, which hands back a function pointer for a
/// numeric id. The ids and the structure layouts below are NVIDIA's own, from the public NVAPI
/// SDK (nvapi.h). This is the same documented interface the NVIDIA Control Panel and NVIDIA
/// Profile Inspector use: it edits the driver's settings database on disk, and nothing in it
/// touches a running game.
///
/// The structures are handled as raw buffers with explicit offsets rather than declared as C#
/// structs. Every one of them embeds 4 KB strings and unions of those, and a buffer with named
/// offsets is far easier to check against the header than a struct of fixed arrays whose size
/// the marshaller decides.
/// </summary>
internal static unsafe class NvApi
{
    // ------------------------------------------------------------------ statuses

    internal const int Ok = 0;
    internal const int EndEnumeration = -7;
    internal const int IncompatibleStructVersion = -9;
    internal const int SettingNotFound = -160;
    internal const int ProfileNotFound = -163;
    internal const int ProfileNameInUse = -164;
    internal const int ExecutableNotFound = -166;
    internal const int ExecutableAlreadyInUse = -167;

    // ----------------------------------------------------------- structure sizes

    /// <summary>NvAPI_UnicodeString: NvU16[2048].</summary>
    internal const int UnicodeStringBytes = 2048 * 2;

    /// <summary>NVDRS_BINARY_SETTING: NvU32 length + NvU8[4096].</summary>
    internal const int BinarySettingBytes = 4 + 4096;

    /// <summary>The value unions: the largest member is the binary setting.</summary>
    internal const int ValueUnionBytes = BinarySettingBytes;

    // Every DRS structure is declared under #pragma pack(push, 4) in nvapi.h, so the 64-bit
    // members the value unions gained in later SDKs do not move anything.

    // NVDRS_PROFILE_V1
    internal const int ProfileSize = 4 + UnicodeStringBytes + 4 * 4;
    internal const int ProfileName = 4;
    internal const int ProfileIsPredefined = 4 + UnicodeStringBytes + 4;
    internal const int ProfileNumApps = ProfileIsPredefined + 4;
    internal const int ProfileNumSettings = ProfileNumApps + 4;

    // NVDRS_SETTING_V1
    internal const int SettingSize = 4 + UnicodeStringBytes + 5 * 4 + 2 * ValueUnionBytes;
    internal const int SettingName = 4;
    internal const int SettingId = 4 + UnicodeStringBytes;
    internal const int SettingType = SettingId + 4;
    internal const int SettingLocation = SettingType + 4;
    internal const int SettingIsCurrentPredefined = SettingLocation + 4;
    internal const int SettingIsPredefinedValid = SettingIsCurrentPredefined + 4;
    internal const int SettingPredefinedValue = SettingIsPredefinedValid + 4;
    internal const int SettingCurrentValue = SettingPredefinedValue + ValueUnionBytes;

    // NVDRS_APPLICATION_V3: version, isPredefined, four unicode strings, then a bitfield word.
    internal const int ApplicationSize = 8 + 4 * UnicodeStringBytes + 4;
    internal const int ApplicationName = 8;

    // NVDRS_SETTING_VALUES_V1
    internal const int MaxSettingValues = 100;
    internal const int SettingValuesSize = 12 + ValueUnionBytes + MaxSettingValues * ValueUnionBytes;
    internal const int SettingValuesCount = 4;
    internal const int SettingValuesType = 8;
    internal const int SettingValuesDefault = 12;
    internal const int SettingValuesList = 12 + ValueUnionBytes;

    /// <summary>MAKE_NVAPI_VERSION: the structure size in the low word, the revision above it.</summary>
    internal static uint Version(int size, int revision) => (uint)size | ((uint)revision << 16);

    // ------------------------------------------------------------ function table

    private static readonly object Gate = new();
    private static bool _loaded;
    private static string? _loadFailure;

    private static delegate* unmanaged<int> _initialize;
    private static delegate* unmanaged<int, byte*, int> _getErrorMessage;
    private static delegate* unmanaged<nint*, int> _createSession;
    private static delegate* unmanaged<nint, int> _destroySession;
    private static delegate* unmanaged<nint, int> _loadSettings;
    private static delegate* unmanaged<nint, int> _saveSettings;
    private static delegate* unmanaged<nint, nint*, int> _getBaseProfile;
    private static delegate* unmanaged<nint, uint*, int> _getNumProfiles;
    private static delegate* unmanaged<nint, uint, nint*, int> _enumProfiles;
    private static delegate* unmanaged<nint, nint, byte*, int> _getProfileInfo;
    private static delegate* unmanaged<nint, char*, nint*, int> _findProfileByName;
    private static delegate* unmanaged<nint, nint, uint, uint*, byte*, int> _enumApplications;
    private static delegate* unmanaged<nint, nint, uint, byte*, int> _getSetting;
    private static delegate* unmanaged<nint, nint, byte*, int> _setSetting;
    private static delegate* unmanaged<nint, nint, uint, uint*, byte*, int> _enumSettings;
    private static delegate* unmanaged<nint, nint, uint, int> _deleteProfileSetting;
    private static delegate* unmanaged<nint, nint, uint, int> _restoreProfileDefaultSetting;
    private static delegate* unmanaged<uint*, uint*, int> _enumAvailableSettingIds;
    private static delegate* unmanaged<uint, uint*, byte*, int> _enumAvailableSettingValues;
    private static delegate* unmanaged<uint, char*, int> _getSettingNameFromId;
    private static delegate* unmanaged<nint, nint*, int> _getCurrentGlobalProfile;
    private static delegate* unmanaged<nint, byte*, nint*, int> _createProfile;
    private static delegate* unmanaged<nint, nint, int> _deleteProfile;
    private static delegate* unmanaged<nint, nint, byte*, int> _createApplication;
    private static delegate* unmanaged<nint, nint, char*, int> _deleteApplication;
    private static delegate* unmanaged<nint, char*, nint*, byte*, int> _findApplicationByName;

    /// <summary>
    /// Loads nvapi64.dll and initialises it, once. Returns null on success, or why it failed.
    ///
    /// The failure is remembered: a machine without an NVIDIA driver will not grow one while
    /// the program is running, and retrying a missing DLL on every refresh only costs time.
    /// </summary>
    internal static string? EnsureLoaded()
    {
        lock (Gate)
        {
            if (_loaded)
                return null;
            if (_loadFailure is not null)
                return _loadFailure;

            _loadFailure = Load();
            _loaded = _loadFailure is null;
            return _loadFailure;
        }
    }

    private static string? Load()
    {
        if (!Environment.Is64BitProcess)
            return "the NVIDIA driver interface is only used from a 64-bit process";

        // System32 only. The DLL ships with the driver and lives nowhere else; searching the
        // application directory first would let a planted nvapi64.dll beside the executable be
        // loaded into a process that may be running as SYSTEM.
        if (!NativeLibrary.TryLoad("nvapi64.dll", typeof(NvApi).Assembly,
                DllImportSearchPath.System32, out var library))
        {
            return "no NVIDIA driver is installed (nvapi64.dll was not found)";
        }

        if (!NativeLibrary.TryGetExport(library, "nvapi_QueryInterface", out var queryAddress))
            return "nvapi64.dll does not export nvapi_QueryInterface";

        var query = (delegate* unmanaged<uint, nint>)queryAddress;

        try
        {
            _initialize = (delegate* unmanaged<int>)Resolve(query, 0x0150E828, "Initialize");
            _getErrorMessage = (delegate* unmanaged<int, byte*, int>)Resolve(query, 0x6C2D048C, "GetErrorMessage");
            _createSession = (delegate* unmanaged<nint*, int>)Resolve(query, 0x0694D52E, "DRS_CreateSession");
            _destroySession = (delegate* unmanaged<nint, int>)Resolve(query, 0xDAD9CFF8, "DRS_DestroySession");
            _loadSettings = (delegate* unmanaged<nint, int>)Resolve(query, 0x375DBD6B, "DRS_LoadSettings");
            _saveSettings = (delegate* unmanaged<nint, int>)Resolve(query, 0xFCBC7E14, "DRS_SaveSettings");
            _getBaseProfile = (delegate* unmanaged<nint, nint*, int>)Resolve(query, 0xDA8466A0, "DRS_GetBaseProfile");
            _getNumProfiles = (delegate* unmanaged<nint, uint*, int>)Resolve(query, 0x1DAE4FBC, "DRS_GetNumProfiles");
            _enumProfiles = (delegate* unmanaged<nint, uint, nint*, int>)Resolve(query, 0xBC371EE0, "DRS_EnumProfiles");
            _getProfileInfo = (delegate* unmanaged<nint, nint, byte*, int>)Resolve(query, 0x61CD6FD6, "DRS_GetProfileInfo");
            _findProfileByName = (delegate* unmanaged<nint, char*, nint*, int>)Resolve(query, 0x7E4A9A0B, "DRS_FindProfileByName");
            _enumApplications = (delegate* unmanaged<nint, nint, uint, uint*, byte*, int>)Resolve(query, 0x7FA2173A, "DRS_EnumApplications");
            _getSetting = (delegate* unmanaged<nint, nint, uint, byte*, int>)Resolve(query, 0x73BF8338, "DRS_GetSetting");
            _setSetting = (delegate* unmanaged<nint, nint, byte*, int>)Resolve(query, 0x577DD202, "DRS_SetSetting");
            _enumSettings = (delegate* unmanaged<nint, nint, uint, uint*, byte*, int>)Resolve(query, 0xAE3039DA, "DRS_EnumSettings");
            _deleteProfileSetting = (delegate* unmanaged<nint, nint, uint, int>)Resolve(query, 0xE4A26362, "DRS_DeleteProfileSetting");
            _restoreProfileDefaultSetting = (delegate* unmanaged<nint, nint, uint, int>)Resolve(query, 0x53F0381E, "DRS_RestoreProfileDefaultSetting");
            _enumAvailableSettingIds = (delegate* unmanaged<uint*, uint*, int>)Resolve(query, 0xF020614A, "DRS_EnumAvailableSettingIds");
            _enumAvailableSettingValues = (delegate* unmanaged<uint, uint*, byte*, int>)Resolve(query, 0x2EC39F90, "DRS_EnumAvailableSettingValues");
            _getSettingNameFromId = (delegate* unmanaged<uint, char*, int>)Resolve(query, 0xD61CBE6E, "DRS_GetSettingNameFromId");

            // Profile and program management. The ids were checked against NVIDIA Profile
            // Inspector's wrapper, which uses the same ones; the signatures are nvapi.h's.
            _getCurrentGlobalProfile = (delegate* unmanaged<nint, nint*, int>)Resolve(query, 0x617BFF9F, "DRS_GetCurrentGlobalProfile");
            _createProfile = (delegate* unmanaged<nint, byte*, nint*, int>)Resolve(query, 0xCC176068, "DRS_CreateProfile");
            _deleteProfile = (delegate* unmanaged<nint, nint, int>)Resolve(query, 0x17093206, "DRS_DeleteProfile");
            _createApplication = (delegate* unmanaged<nint, nint, byte*, int>)Resolve(query, 0x4347A9DE, "DRS_CreateApplication");
            _deleteApplication = (delegate* unmanaged<nint, nint, char*, int>)Resolve(query, 0x2C694BC6, "DRS_DeleteApplication");
            _findApplicationByName = (delegate* unmanaged<nint, char*, nint*, byte*, int>)Resolve(query, 0xEEE566B2, "DRS_FindApplicationByName");
        }
        catch (EntryPointNotFoundException e)
        {
            return e.Message;
        }

        var status = _initialize();
        return status == Ok
            ? null
            : $"the NVIDIA driver did not initialise ({Describe(status)}); this usually means no NVIDIA GPU is active";
    }

    private static nint Resolve(delegate* unmanaged<uint, nint> query, uint id, string name)
    {
        var address = query(id);
        return address != 0
            ? address
            : throw new EntryPointNotFoundException($"this NVIDIA driver does not provide NvAPI_{name}");
    }

    // ------------------------------------------------------------------ wrappers

    /// <summary>NVIDIA's own text for a status, with the number, e.g. "NVAPI_SETTING_NOT_FOUND (-160)".</summary>
    internal static string Describe(int status)
    {
        if (_getErrorMessage is null)
            return $"status {status}";

        var buffer = stackalloc byte[64];
        if (_getErrorMessage(status, buffer) != Ok)
            return $"status {status}";

        var text = Marshal.PtrToStringAnsi((nint)buffer)?.Trim();
        return string.IsNullOrEmpty(text) ? $"status {status}" : $"{text} ({status})";
    }

    internal static void Check(int status, string what)
    {
        if (status != Ok)
            throw new NvApiException(status, $"{what} failed: {Describe(status)}");
    }

    internal static int CreateSession(out nint session)
    {
        nint handle;
        var status = _createSession(&handle);
        session = handle;
        return status;
    }

    internal static int DestroySession(nint session) => _destroySession(session);
    internal static int LoadSettings(nint session) => _loadSettings(session);
    internal static int SaveSettings(nint session) => _saveSettings(session);

    internal static int GetBaseProfile(nint session, out nint profile)
    {
        nint handle;
        var status = _getBaseProfile(session, &handle);
        profile = handle;
        return status;
    }

    internal static int GetNumProfiles(nint session, out uint count)
    {
        uint value;
        var status = _getNumProfiles(session, &value);
        count = value;
        return status;
    }

    internal static int EnumProfiles(nint session, uint index, out nint profile)
    {
        nint handle;
        var status = _enumProfiles(session, index, &handle);
        profile = handle;
        return status;
    }

    internal static int GetProfileInfo(nint session, nint profile, byte* buffer)
        => _getProfileInfo(session, profile, buffer);

    internal static int FindProfileByName(nint session, string name, out nint profile)
    {
        var text = stackalloc char[2048];
        WriteUnicode((byte*)text, name);
        nint handle;
        var status = _findProfileByName(session, text, &handle);
        profile = handle;
        return status;
    }

    internal static int EnumApplications(nint session, nint profile, uint start, ref uint count, byte* buffer)
    {
        var value = count;
        var status = _enumApplications(session, profile, start, &value, buffer);
        count = value;
        return status;
    }

    internal static int GetSetting(nint session, nint profile, uint settingId, byte* buffer)
        => _getSetting(session, profile, settingId, buffer);

    internal static int SetSetting(nint session, nint profile, byte* buffer)
        => _setSetting(session, profile, buffer);

    internal static int EnumSettings(nint session, nint profile, uint start, ref uint count, byte* buffer)
    {
        var value = count;
        var status = _enumSettings(session, profile, start, &value, buffer);
        count = value;
        return status;
    }

    internal static int DeleteProfileSetting(nint session, nint profile, uint settingId)
        => _deleteProfileSetting(session, profile, settingId);

    internal static int RestoreProfileDefaultSetting(nint session, nint profile, uint settingId)
        => _restoreProfileDefaultSetting(session, profile, settingId);

    internal static int EnumAvailableSettingIds(uint* ids, ref uint count)
    {
        var value = count;
        var status = _enumAvailableSettingIds(ids, &value);
        count = value;
        return status;
    }

    internal static int EnumAvailableSettingValues(uint settingId, ref uint count, byte* buffer)
    {
        var value = count;
        var status = _enumAvailableSettingValues(settingId, &value, buffer);
        count = value;
        return status;
    }

    internal static string? GetSettingNameFromId(uint settingId)
    {
        var text = stackalloc char[2048];
        return _getSettingNameFromId(settingId, text) == Ok ? ReadUnicode((byte*)text) : null;
    }

    internal static int GetCurrentGlobalProfile(nint session, out nint profile)
    {
        nint handle;
        var status = _getCurrentGlobalProfile(session, &handle);
        profile = handle;
        return status;
    }

    internal static int CreateProfile(nint session, byte* profileInfo, out nint profile)
    {
        nint handle;
        var status = _createProfile(session, profileInfo, &handle);
        profile = handle;
        return status;
    }

    internal static int DeleteProfile(nint session, nint profile) => _deleteProfile(session, profile);

    internal static int CreateApplication(nint session, nint profile, byte* application)
        => _createApplication(session, profile, application);

    internal static int DeleteApplication(nint session, nint profile, string appName)
    {
        var text = stackalloc char[2048];
        WriteUnicode((byte*)text, appName);
        return _deleteApplication(session, profile, text);
    }

    internal static int FindApplicationByName(nint session, string appName, out nint profile, byte* application)
    {
        var text = stackalloc char[2048];
        WriteUnicode((byte*)text, appName);
        nint handle;
        var status = _findApplicationByName(session, text, &handle, application);
        profile = handle;
        return status;
    }

    // ------------------------------------------------------------ buffer helpers

    internal static uint ReadU32(byte* buffer, int offset) => *(uint*)(buffer + offset);

    internal static void WriteU32(byte* buffer, int offset, uint value) => *(uint*)(buffer + offset) = value;

    /// <summary>Reads a NUL-terminated UTF-16 string of at most 2048 characters.</summary>
    internal static string ReadUnicode(byte* at)
    {
        var chars = (char*)at;
        var length = 0;
        while (length < 2048 && chars[length] != '\0')
            length++;
        return new string(chars, 0, length);
    }

    internal static void WriteUnicode(byte* at, string value)
    {
        if (value.Length >= 2048)
            throw new ArgumentException("NVIDIA strings are limited to 2047 characters.", nameof(value));

        var chars = (char*)at;
        value.AsSpan().CopyTo(new Span<char>(chars, 2048));
        chars[value.Length] = '\0';
    }
}

/// <summary>An NvAPI call that returned something other than NVAPI_OK.</summary>
public sealed class NvApiException(int status, string message) : Exception(message)
{
    /// <summary>The raw NvAPI_Status, e.g. -160 for NVAPI_SETTING_NOT_FOUND.</summary>
    public int Status { get; } = status;
}
