using System.Runtime.InteropServices;
using System.Text;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Every graphics adapter Device Manager lists as present, with the properties Device Manager's
/// Details tab shows: name, PCI Express link, driver version and date.
///
/// Read through the configuration manager (cfgmgr32) rather than WMI's Win32_VideoController,
/// which has no link properties at all. Property keys are from the Windows SDK: pciprop.h for
/// the link (fmtid 3AB22E31-..., pids 9 to 12) and devpkey.h for the rest.
/// </summary>
public static partial class GraphicsAdapters
{
    private const string DisplayClass = "{4d36e968-e325-11ce-bfc1-08002be10318}";
    private const uint FilterClass = 0x200;
    private const uint FilterPresent = 0x100;
    private const uint Success = 0;

    private static readonly Guid PciDevice = new("3ab22e31-8264-4b4e-9af5-a8d2d8e33e62");
    private static readonly Guid DeviceProperties = new("a45c254e-df1c-4efd-8020-67d146a850e0");
    private static readonly Guid DriverProperties = new("a8b865dd-2e3d-4094-ad97-e593a70c75d6");

    private static readonly PropertyKey CurrentLinkSpeed = new(PciDevice, 9);
    private static readonly PropertyKey CurrentLinkWidth = new(PciDevice, 10);
    private static readonly PropertyKey MaxLinkSpeed = new(PciDevice, 11);
    private static readonly PropertyKey MaxLinkWidth = new(PciDevice, 12);
    private static readonly PropertyKey DeviceDescription = new(DeviceProperties, 2);
    private static readonly PropertyKey FriendlyName = new(DeviceProperties, 14);
    private static readonly PropertyKey DriverDate = new(DriverProperties, 2);
    private static readonly PropertyKey DriverVersion = new(DriverProperties, 3);

    public static IReadOnlyList<GpuFacts>? Read()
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

    private static List<GpuFacts>? ReadAll()
    {
        const uint flags = FilterClass | FilterPresent;
        if (CM_Get_Device_ID_List_SizeW(out var length, DisplayClass, flags) != Success)
            return null;

        var buffer = new char[Math.Max(length, 2)];
        if (CM_Get_Device_ID_ListW(DisplayClass, buffer, (uint)buffer.Length, flags) != Success)
            return null;

        var gpus = new List<GpuFacts>();
        foreach (var instance in new string(buffer).Split('\0', StringSplitOptions.RemoveEmptyEntries))
        {
            if (CM_Locate_DevNodeW(out var node, instance, 0) != Success)
                continue;

            gpus.Add(new GpuFacts(
                Name: Text(node, FriendlyName) ?? Text(node, DeviceDescription) ?? instance,
                InstanceId: instance,
                LinkWidth: UInt(node, CurrentLinkWidth),
                MaxLinkWidth: UInt(node, MaxLinkWidth),
                LinkSpeed: UInt(node, CurrentLinkSpeed),
                MaxLinkSpeed: UInt(node, MaxLinkSpeed),
                DriverDate: Date(node, DriverDate),
                DriverVersion: Text(node, DriverVersion)));
        }

        return gpus;
    }

    private static byte[]? Raw(uint node, PropertyKey key)
    {
        uint size = 0;
        _ = CM_Get_DevNode_PropertyW(node, key, out _, null, ref size, 0);
        if (size == 0 || size > 64 * 1024)
            return null;

        var buffer = new byte[size];
        return CM_Get_DevNode_PropertyW(node, key, out _, buffer, ref size, 0) == Success ? buffer : null;
    }

    private static int? UInt(uint node, PropertyKey key)
        => Raw(node, key) is { Length: >= 4 } bytes ? BitConverter.ToInt32(bytes, 0) : null;

    private static string? Text(uint node, PropertyKey key)
        => Raw(node, key) is { Length: >= 2 } bytes && Encoding.Unicode.GetString(bytes).TrimEnd('\0').Trim() is { Length: > 0 } text
            ? text
            : null;

    private static DateOnly? Date(uint node, PropertyKey key)
    {
        if (Raw(node, key) is not { Length: >= 8 } bytes)
            return null;

        var ticks = BitConverter.ToInt64(bytes, 0);
        if (ticks <= 0)
            return null;

        try
        {
            // Driver dates are written as midnight UTC; read in UTC so the day does not move.
            return DateOnly.FromDateTime(DateTime.FromFileTimeUtc(ticks));
        }
        catch (ArgumentOutOfRangeException)
        {
            return null;
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private readonly struct PropertyKey(Guid fmtid, uint pid)
    {
        public readonly Guid FormatId = fmtid;
        public readonly uint PropertyId = pid;
    }

    [LibraryImport("cfgmgr32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint CM_Get_Device_ID_List_SizeW(out uint length, string filter, uint flags);

    [LibraryImport("cfgmgr32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint CM_Get_Device_ID_ListW(string filter, [Out] char[] buffer, uint length, uint flags);

    [LibraryImport("cfgmgr32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint CM_Locate_DevNodeW(out uint node, string deviceId, uint flags);

    [LibraryImport("cfgmgr32.dll")]
    private static partial uint CM_Get_DevNode_PropertyW(
        uint node, in PropertyKey key, out uint type, [Out] byte[]? buffer, ref uint size, uint flags);
}
