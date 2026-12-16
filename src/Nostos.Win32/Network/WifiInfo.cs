using System.Runtime.InteropServices;

namespace Nostos.Win32.Network;

/// <summary>
/// Signal and channel of a connected Wi-Fi adapter, from the WLAN API.
///
/// Since Windows 11 24H2 the connection details need location permission for desktop apps; with
/// it off the query is refused, and this returns nulls instead of guessing. The channel query is
/// separate, so a refused signal can still come with a band.
/// </summary>
public static partial class WifiInfo
{
    private const int CurrentConnection = 7;
    private const int ChannelNumber = 8;

    // WLAN_CONNECTION_ATTRIBUTES: state, mode, a 256-character profile name, then the association
    // attributes: SSID (4 + 32), BSS type, BSSID (6, padded to 8), PHY type, PHY index, signal.
    private const int SignalOffset = 576;

    public static (int? SignalPercent, int? Channel) Read(Guid adapter)
    {
        if (WlanOpenHandle(2, IntPtr.Zero, out _, out var handle) != 0)
            return (null, null);

        try
        {
            int? signal = null;
            if (WlanQueryInterface(handle, adapter, CurrentConnection, IntPtr.Zero, out var size, out var data, IntPtr.Zero) == 0)
            {
                if (size >= SignalOffset + 4)
                    signal = Marshal.ReadInt32(data, SignalOffset);
                WlanFreeMemory(data);
            }

            int? channel = null;
            if (WlanQueryInterface(handle, adapter, ChannelNumber, IntPtr.Zero, out size, out data, IntPtr.Zero) == 0)
            {
                if (size >= 4)
                    channel = Marshal.ReadInt32(data);
                WlanFreeMemory(data);
            }

            return (signal is >= 0 and <= 100 ? signal : null, channel is > 0 ? channel : null);
        }
        finally
        {
            WlanCloseHandle(handle, IntPtr.Zero);
        }
    }

    [LibraryImport("wlanapi.dll")]
    private static partial uint WlanOpenHandle(uint clientVersion, IntPtr reserved, out uint negotiatedVersion, out IntPtr handle);

    [LibraryImport("wlanapi.dll")]
    private static partial uint WlanCloseHandle(IntPtr handle, IntPtr reserved);

    [LibraryImport("wlanapi.dll")]
    private static partial uint WlanQueryInterface(
        IntPtr handle, in Guid interfaceGuid, int opCode, IntPtr reserved,
        out uint dataSize, out IntPtr data, IntPtr opcodeValueType);

    [LibraryImport("wlanapi.dll")]
    private static partial void WlanFreeMemory(IntPtr memory);
}
