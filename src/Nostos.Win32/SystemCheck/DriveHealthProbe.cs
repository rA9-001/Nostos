using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// What each drive says about its own health: wear, temperature, hours, errors.
///
/// <para>Asked of the drive with no access rights requested, which Windows allows any account:
/// an NVMe drive's SMART / Health Information log page through the storage stack's
/// protocol-specific query, and a SATA drive's SMART attribute table through the predict-failure
/// request. The same figures CrystalDiskInfo shows, without its administrator prompt. A drive
/// behind a USB bridge or a RAID controller usually answers neither, and is reported as such.</para>
///
/// <para>Nothing here writes to a drive or sends it a command beyond those two reads.</para>
/// </summary>
public static partial class DriveHealthProbe
{
    private const uint QueryProperty = 0x2D1400;          // IOCTL_STORAGE_QUERY_PROPERTY
    private const uint PredictFailure = 0x2D1100;         // IOCTL_STORAGE_PREDICT_FAILURE
    private const uint VolumeDiskExtents = 0x560000;      // IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS
    private const int DeviceProperty = 0;                 // StorageDeviceProperty
    private const int SeekPenaltyProperty = 7;            // StorageDeviceSeekPenaltyProperty
    private const int ProtocolSpecificProperty = 50;      // StorageDeviceProtocolSpecificProperty
    private const int BusNvme = 0x11;
    private const int BusUsb = 0x07;

    public static IReadOnlyList<DriveHealth> Read()
    {
        var letters = LettersByDisk();
        var found = new List<DriveHealth>();
        var misses = 0;

        for (var disk = 0; disk < 32 && misses < 4; disk++)
        {
            using var handle = CreateFileW($@"\\.\PhysicalDrive{disk}", 0, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
            if (handle.IsInvalid)
            {
                misses++;
                continue;
            }

            misses = 0;
            try
            {
                var (model, bus) = Describe(handle);
                var name = string.IsNullOrWhiteSpace(model) ? $"Disk {disk}" : model.Trim();
                var drives = letters.TryGetValue(disk, out var l) ? string.Join(" ", l.Order()) : "";
                var ssd = SeekPenalty(handle) is { } penalty ? !penalty : (bool?)null;

                found.Add(bus == BusNvme
                    ? Nvme(handle, name, drives) ?? Unreadable(name, drives, ssd: true, bus)
                    : Ata(handle, name, drives, ssd) ?? Unreadable(name, drives, ssd, bus));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
            {
                // A disk that went away mid-read is not listed.
            }
        }

        return found;
    }

    private static DriveHealth Unreadable(string name, string letters, bool? ssd, int bus)
        => new(name, letters, bus == BusNvme, ssd, bus == BusUsb, Readable: false);

    // ------------------------------------------------------------------ NVMe

    private static DriveHealth? Nvme(SafeFileHandle handle, string name, string letters)
    {
        // STORAGE_PROPERTY_QUERY header, then STORAGE_PROTOCOL_SPECIFIC_DATA (40 bytes), then the
        // 512-byte log page the drive fills in.
        var query = new byte[8 + 40 + 512];
        BitConverter.GetBytes(ProtocolSpecificProperty).CopyTo(query, 0);
        BitConverter.GetBytes(3).CopyTo(query, 8);      // ProtocolTypeNvme
        BitConverter.GetBytes(2).CopyTo(query, 12);     // NVMeDataTypeLogPage
        BitConverter.GetBytes(2).CopyTo(query, 16);     // log page 2: SMART / Health Information
        BitConverter.GetBytes(40).CopyTo(query, 24);    // ProtocolDataOffset
        BitConverter.GetBytes(512).CopyTo(query, 28);   // ProtocolDataLength
        var answer = new byte[query.Length];

        if (!DeviceIoControl(handle, QueryProperty, query, query.Length, answer, answer.Length, out var returned, IntPtr.Zero)
            || returned < 48 + 192)
        {
            return null;
        }

        return ParseNvmeLog(name, letters, answer.AsSpan(48, 512));
    }

    /// <summary>The NVMe SMART / Health Information log (NVM Express base specification, log page 02h).</summary>
    public static DriveHealth ParseNvmeLog(string name, string letters, ReadOnlySpan<byte> log)
    {
        var kelvin = BitConverter.ToUInt16(log[1..3]);
        return new DriveHealth(name, letters, IsNvme: true, IsSsd: true, IsUsb: false, Readable: true,
            CriticalWarning: log[0],
            TemperatureC: kelvin > 200 ? kelvin - 273 : null,
            AvailableSparePercent: log[3],
            SpareThresholdPercent: log[4],
            LifeUsedPercent: log[5],
            PowerOnHours: (long)Math.Min(BitConverter.ToUInt64(log[128..136]), long.MaxValue),
            MediaErrors: (long)Math.Min(BitConverter.ToUInt64(log[160..168]), long.MaxValue));
    }

    // ------------------------------------------------------------------ SATA

    private static DriveHealth? Ata(SafeFileHandle handle, string name, string letters, bool? ssd)
    {
        // STORAGE_PREDICT_FAILURE: PredictFailure (4 bytes), then the drive's 512-byte SMART data.
        var answer = new byte[4 + 512];
        if (!DeviceIoControl(handle, PredictFailure, [], 0, answer, answer.Length, out var returned, IntPtr.Zero) || returned < 4 + 362)
            return null;

        return ParseAtaSmart(name, letters, ssd, BitConverter.ToUInt32(answer, 0) != 0, answer.AsSpan(4, 512));
    }

    /// <summary>
    /// An ATA SMART attribute table: a two-byte revision, then 30 entries of 12 bytes -- id,
    /// flags (2), current value, worst value, raw value (6), reserved.
    /// </summary>
    public static DriveHealth ParseAtaSmart(string name, string letters, bool? ssd, bool failurePredicted, ReadOnlySpan<byte> table)
    {
        var current = new Dictionary<int, int>();
        var raw = new Dictionary<int, long>();
        for (var i = 0; i < 30; i++)
        {
            var at = 2 + i * 12;
            if (at + 12 > table.Length)
                break;
            var id = table[at];
            if (id == 0)
                continue;
            current[id] = table[at + 3];
            long value = 0;
            for (var b = 5; b >= 0; b--)
                value = (value << 8) | table[at + 5 + b];
            raw[id] = value;
        }

        long? Raw(int id) => raw.TryGetValue(id, out var v) ? v : null;
        long? Low32(int id) => Raw(id) is { } v ? v & 0xFFFFFFFF : null;

        // Temperature is the low byte; the rest of the raw value packs the lowest and highest seen.
        int? temperature = (Raw(194) ?? Raw(190)) is { } t && (t & 0xFF) is > 0 and < 120 ? (int)(t & 0xFF) : null;

        // An SSD's remaining life, where its maker reports it as a normalised 100-to-0 value.
        // Different makers use different attributes for the same thing; the first one present wins.
        int? lifeUsed = null;
        if (ssd != false)
        {
            foreach (var id in new[] { 231, 233, 177, 169, 202 })
            {
                if (current.TryGetValue(id, out var left) && left is > 0 and <= 100)
                {
                    lifeUsed = 100 - left;
                    break;
                }
            }
        }

        return new DriveHealth(name, letters, IsNvme: false, IsSsd: ssd, IsUsb: false, Readable: true,
            FailurePredicted: failurePredicted,
            TemperatureC: temperature,
            LifeUsedPercent: lifeUsed,
            PowerOnHours: Low32(9),
            Reallocated: Low32(5),
            Pending: Low32(197),
            MediaErrors: Low32(198));
    }

    // ------------------------------------------------------------------ the drive itself

    private static (string? Model, int Bus) Describe(SafeFileHandle handle)
    {
        var query = new byte[12];
        BitConverter.GetBytes(DeviceProperty).CopyTo(query, 0);
        var answer = new byte[1024];
        if (!DeviceIoControl(handle, QueryProperty, query, query.Length, answer, answer.Length, out var returned, IntPtr.Zero) || returned < 36)
            return (null, 0);

        string? Text(int offsetAt)
        {
            var offset = BitConverter.ToInt32(answer, offsetAt);
            if (offset <= 0 || offset >= returned)
                return null;
            var end = Array.IndexOf(answer, (byte)0, offset);
            return Encoding.ASCII.GetString(answer, offset, (end < 0 ? returned : end) - offset).Trim();
        }

        var vendor = Text(12);
        var product = Text(16);
        var model = string.IsNullOrEmpty(vendor) || product?.StartsWith(vendor, StringComparison.OrdinalIgnoreCase) == true
            ? product
            : $"{vendor} {product}";
        return (model, BitConverter.ToInt32(answer, 28));
    }

    private static bool? SeekPenalty(SafeFileHandle handle)
    {
        var query = new byte[12];
        BitConverter.GetBytes(SeekPenaltyProperty).CopyTo(query, 0);
        var answer = new byte[12];
        return DeviceIoControl(handle, QueryProperty, query, query.Length, answer, answer.Length, out var returned, IntPtr.Zero) && returned >= 9
            ? answer[8] != 0
            : null;
    }

    /// <summary>Drive letters by disk number, so a row can say "C: D:" rather than "Disk 2".</summary>
    private static Dictionary<int, List<string>> LettersByDisk()
    {
        var map = new Dictionary<int, List<string>>();
        foreach (var drive in DriveInfo.GetDrives())
        {
            try
            {
                if (drive.DriveType is not (DriveType.Fixed or DriveType.Removable))
                    continue;

                var letter = drive.Name.TrimEnd('\\');
                using var volume = CreateFileW($@"\\.\{letter}", 0, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
                if (volume.IsInvalid)
                    continue;

                var answer = new byte[8 + 24 * 8];
                if (!DeviceIoControl(volume, VolumeDiskExtents, [], 0, answer, answer.Length, out var returned, IntPtr.Zero) || returned < 32)
                    continue;

                var count = BitConverter.ToInt32(answer, 0);
                for (var i = 0; i < count && 8 + i * 24 + 4 <= returned; i++)
                {
                    var disk = BitConverter.ToInt32(answer, 8 + i * 24);
                    if (!map.TryGetValue(disk, out var list))
                        map[disk] = list = [];
                    if (!list.Contains(letter))
                        list.Add(letter);
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
            }
        }

        return map;
    }

    [LibraryImport("kernel32.dll", EntryPoint = "CreateFileW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    private static partial SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeviceIoControl(SafeFileHandle device, uint code, byte[] input, int inputSize,
        byte[] output, int outputSize, out int returned, IntPtr overlapped);
}
