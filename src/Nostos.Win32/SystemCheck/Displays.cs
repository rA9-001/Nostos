using System.Runtime.InteropServices;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Every display attached to the desktop: what it runs at, the fastest it could run at the same
/// resolution, and which graphics adapter it is plugged into.
///
/// "The fastest it could" is the highest refresh rate in the modes Windows itself offers for
/// that display, which is the list Settings shows under Advanced display. A rate the monitor is
/// sold at but Windows does not list is not counted: that is a cable or port that cannot carry
/// it, and the page explains that case in words rather than inventing a number.
///
/// DISPLAY_DEVICEW and DEVMODEW are handled as byte buffers, the way DisplayInfo and the NvAPI
/// structures are: a handful of fields out of several hundred bytes, without marshalling.
/// </summary>
public static partial class Displays
{
    // DISPLAY_DEVICEW: cb, DeviceName[32], DeviceString[128], StateFlags, DeviceID[128], DeviceKey[128].
    private const int DisplayDeviceSize = 840;
    private const int DeviceNameOffset = 4;
    private const int DeviceStringOffset = 68;
    private const int StateFlagsOffset = 324;
    private const int DeviceIdOffset = 328;

    private const uint AttachedToDesktop = 0x1;
    private const uint PrimaryDevice = 0x4;

    // DEVMODEW, display half.
    private const int DevModeSize = 220;
    private const int DmSizeOffset = 68;
    private const int DmPelsWidthOffset = 172;
    private const int DmPelsHeightOffset = 176;
    private const int DmDisplayFlagsOffset = 180;
    private const int DmDisplayFrequencyOffset = 184;
    private const uint Interlaced = 0x2;
    private const int EnumCurrentSettings = -1;

    public static IReadOnlyList<DisplayFacts>? Read()
    {
        try
        {
            return ReadAll();
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return null;
        }
    }

    private static unsafe List<DisplayFacts> ReadAll()
    {
        var displays = new List<DisplayFacts>();
        var device = stackalloc byte[DisplayDeviceSize];

        for (uint index = 0; index < 32; index++)
        {
            new Span<byte>(device, DisplayDeviceSize).Clear();
            *(uint*)device = DisplayDeviceSize;

            if (!EnumDisplayDevicesW(null, index, device, 0))
                break;

            var flags = *(uint*)(device + StateFlagsOffset);
            if ((flags & AttachedToDesktop) == 0)
                continue;

            var name = Text(device + DeviceNameOffset, 32);
            if (Current(name) is not { } current)
                continue;

            displays.Add(new DisplayFacts(
                Name: name,
                AdapterName: Text(device + DeviceStringOffset, 128),
                AdapterDeviceId: Text(device + DeviceIdOffset, 128),
                IsPrimary: (flags & PrimaryDevice) != 0,
                Width: current.Width,
                Height: current.Height,
                CurrentHz: current.Hz,
                MaxHz: Math.Max(current.Hz, Fastest(name, current.Width, current.Height))));
        }

        return displays;
    }

    private readonly record struct Mode(int Width, int Height, int Hz, bool IsInterlaced);

    private static unsafe Mode? ModeAt(string device, int index)
    {
        var mode = stackalloc byte[DevModeSize];
        new Span<byte>(mode, DevModeSize).Clear();
        *(ushort*)(mode + DmSizeOffset) = DevModeSize;

        if (!EnumDisplaySettingsW(device, index, mode))
            return null;

        return new Mode(
            (int)*(uint*)(mode + DmPelsWidthOffset),
            (int)*(uint*)(mode + DmPelsHeightOffset),
            (int)*(uint*)(mode + DmDisplayFrequencyOffset),
            (*(uint*)(mode + DmDisplayFlagsOffset) & Interlaced) != 0);
    }

    private static Mode? Current(string device)
        => ModeAt(device, EnumCurrentSettings) is { Hz: > 1 and < 1000, Width: > 0 } mode ? mode : null;

    /// <summary>The highest progressive refresh rate offered at this resolution.</summary>
    private static int Fastest(string device, int width, int height)
    {
        var fastest = 0;
        for (var index = 0; index < 4096; index++)
        {
            if (ModeAt(device, index) is not { } mode)
                break;

            if (mode.Width == width && mode.Height == height && !mode.IsInterlaced && mode.Hz < 1000)
                fastest = Math.Max(fastest, mode.Hz);
        }

        return fastest;
    }

    private static unsafe string Text(byte* start, int chars)
        => new string((char*)start, 0, chars).Split('\0')[0].Trim();

    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool EnumDisplayDevicesW(string? device, uint index, byte* displayDevice, uint flags);

    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool EnumDisplaySettingsW(string? deviceName, int modeNumber, byte* devMode);
}
