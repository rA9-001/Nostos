using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Each battery's capacity now against its capacity when new, asked of the battery driver.
///
/// <para>The same figures <c>powercfg /batteryreport</c> prints, but that command wants
/// administrator rights and the battery driver does not: it is the documented way to enumerate
/// batteries (SetupAPI over the battery device class, then IOCTL_BATTERY_QUERY_INFORMATION).
/// A desktop has none and gets an empty list; a UPS reports itself as not the system's battery
/// and is left out.</para>
/// </summary>
public static partial class BatteryProbe
{
    private static readonly Guid BatteryClass = new("72631E54-78A4-11D0-BCF7-00AA00B7B32A");
    private const uint QueryTag = 0x294040;            // IOCTL_BATTERY_QUERY_TAG
    private const uint QueryInformation = 0x294044;    // IOCTL_BATTERY_QUERY_INFORMATION
    private const uint Present = 0x2, DeviceInterface = 0x10;
    private const uint SystemBattery = 0x80000000, RelativeCapacity = 0x40000000;

    public static unsafe IReadOnlyList<BatteryHealth> Read()
    {
        var found = new List<BatteryHealth>();
        var guid = BatteryClass;
        var set = SetupDiGetClassDevsW(ref guid, IntPtr.Zero, IntPtr.Zero, Present | DeviceInterface);
        if (set == new IntPtr(-1))
            return found;

        // SP_DEVICE_INTERFACE_DATA: cbSize, Guid, Flags, Reserved (pointer) = 32 bytes on x64.
        var data = stackalloc byte[32];
        try
        {
            for (uint index = 0; index < 8; index++)
            {
                new Span<byte>(data, 32).Clear();
                *(int*)data = 32;
                if (!SetupDiEnumDeviceInterfaces(set, IntPtr.Zero, ref guid, index, data))
                    break;

                SetupDiGetDeviceInterfaceDetailW(set, data, IntPtr.Zero, 0, out var required, IntPtr.Zero);
                if (required <= 8)
                    continue;

                var detail = Marshal.AllocHGlobal((int)required);
                try
                {
                    *(int*)detail = 8;   // sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W) on x64
                    if (!SetupDiGetDeviceInterfaceDetailW(set, data, detail, required, out _, IntPtr.Zero))
                        continue;

                    var path = Marshal.PtrToStringUni(detail + 4);
                    if (path is not null && Query(path) is { } battery)
                        found.Add(battery);
                }
                finally
                {
                    Marshal.FreeHGlobal(detail);
                }
            }
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(set);
        }

        return found;
    }

    private static BatteryHealth? Query(string path)
    {
        using var handle = CreateFileW(path, 0xC0000000, 3, IntPtr.Zero, 3, 0x80, IntPtr.Zero);
        if (handle.IsInvalid)
            return null;

        var tagOut = new byte[4];
        if (!DeviceIoControl(handle, QueryTag, new byte[4], 4, tagOut, 4, out _, IntPtr.Zero))
            return null;
        var tag = BitConverter.ToUInt32(tagOut);
        if (tag == 0)
            return null;

        // BATTERY_INFORMATION: Capabilities, Technology, Reserved[3], Chemistry[4], DesignedCapacity,
        // FullChargedCapacity, DefaultAlert1, DefaultAlert2, CriticalBias, CycleCount.
        var info = new byte[36];
        if (!DeviceIoControl(handle, QueryInformation, Request(tag, 0), 12, info, info.Length, out var returned, IntPtr.Zero) || returned < 36)
            return null;

        var capabilities = BitConverter.ToUInt32(info, 0);
        if ((capabilities & SystemBattery) == 0 || (capabilities & RelativeCapacity) != 0)
            return null;

        var name = new byte[256];
        var named = DeviceIoControl(handle, QueryInformation, Request(tag, 4), 12, name, name.Length, out var nameLength, IntPtr.Zero);

        return new BatteryHealth(
            named ? Encoding.Unicode.GetString(name, 0, nameLength).TrimEnd('\0').Trim() : null,
            DesignMilliwattHours: BitConverter.ToUInt32(info, 12),
            FullChargeMilliwattHours: BitConverter.ToUInt32(info, 16),
            CycleCount: BitConverter.ToUInt32(info, 32) is var cycles and > 0 ? (int)cycles : null);
    }

    /// <summary>BATTERY_QUERY_INFORMATION: tag, level (0 information, 4 device name), AtRate.</summary>
    private static byte[] Request(uint tag, int level)
    {
        var request = new byte[12];
        BitConverter.GetBytes(tag).CopyTo(request, 0);
        BitConverter.GetBytes(level).CopyTo(request, 4);
        return request;
    }

    [LibraryImport("setupapi.dll", SetLastError = true)]
    private static partial IntPtr SetupDiGetClassDevsW(ref Guid classGuid, IntPtr enumerator, IntPtr parent, uint flags);

    [LibraryImport("setupapi.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool SetupDiEnumDeviceInterfaces(IntPtr set, IntPtr info, ref Guid classGuid, uint index, byte* data);

    [LibraryImport("setupapi.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool SetupDiGetDeviceInterfaceDetailW(IntPtr set, byte* data, IntPtr detail, uint size, out uint required, IntPtr info);

    [LibraryImport("setupapi.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetupDiDestroyDeviceInfoList(IntPtr set);

    [LibraryImport("kernel32.dll", EntryPoint = "CreateFileW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    private static partial SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeviceIoControl(SafeFileHandle device, uint code, byte[] input, int inputSize,
        byte[] output, int outputSize, out int returned, IntPtr overlapped);
}
