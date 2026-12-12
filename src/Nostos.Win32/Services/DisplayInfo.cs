using System.Runtime.InteropServices;

namespace Nostos.Win32.Services;

/// <summary>
/// What the primary display is running at.
///
/// Needed for one thing: a frame cap that keeps G-SYNC in range is set a few frames below the
/// refresh rate, and "a few below what" is a question the person should not have to answer by
/// looking it up.
/// </summary>
public static partial class DisplayInfo
{
    // DEVMODEW, handled as bytes like the NvAPI structures: one field is needed out of 220.
    private const int DevModeSize = 220;
    private const int DmSizeOffset = 68;
    private const int DmDisplayFrequencyOffset = 184;
    private const int EnumCurrentSettings = -1;

    /// <summary>
    /// The primary display's refresh rate in hertz, or null when Windows will not say. Windows
    /// reports 0 or 1 for "the hardware default", which is not a number anybody can cap below,
    /// so those are null as well.
    /// </summary>
    public static unsafe int? PrimaryRefreshRate()
    {
        var mode = stackalloc byte[DevModeSize];
        new Span<byte>(mode, DevModeSize).Clear();
        *(ushort*)(mode + DmSizeOffset) = DevModeSize;

        try
        {
            if (!EnumDisplaySettingsW(null, EnumCurrentSettings, mode))
                return null;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return null;
        }

        var hertz = *(uint*)(mode + DmDisplayFrequencyOffset);
        return hertz > 1 && hertz < 1000 ? (int)hertz : null;
    }

    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool EnumDisplaySettingsW(string? deviceName, int modeNumber, byte* devMode);
}
