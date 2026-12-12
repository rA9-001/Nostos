using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Text;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// The memory modules, from the firmware's own SMBIOS table.
///
/// The same table Task Manager and WMI's Win32_PhysicalMemory read, taken directly with
/// GetSystemFirmwareTable rather than through WMI: no COM, no service round trip, and nothing
/// that ahead-of-time compilation cannot see. It needs no privilege.
///
/// Type 17, "Memory Device", one structure per slot. Layout from the DMTF SMBIOS specification
/// (DSP0134), section 7.18. Offsets past the structure's own Length are treated as absent:
/// older firmware writes shorter structures, and reading past them reads the next one.
/// </summary>
public static partial class Smbios
{
    private const uint RawSmbiosSignature = 0x52534D42;   // 'RSMB'
    private const int HeaderSize = 8;                      // RawSMBIOSData before the table
    private const byte MemoryDeviceType = 17;
    private const byte EndOfTableType = 127;

    public static IReadOnlyList<MemoryModule>? ReadMemoryModules()
    {
        uint size;
        try
        {
            size = GetSystemFirmwareTable(RawSmbiosSignature, 0, null, 0);
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return null;
        }

        if (size == 0)
            return null;

        var buffer = new byte[size];
        if (GetSystemFirmwareTable(RawSmbiosSignature, 0, buffer, size) != size)
            return null;

        return ParseMemoryModules(buffer);
    }

    /// <summary>
    /// Every populated memory slot in a RawSMBIOSData blob. Public so it can be tested against
    /// tables built by hand, including malformed ones.
    /// </summary>
    public static IReadOnlyList<MemoryModule> ParseMemoryModules(ReadOnlySpan<byte> raw)
    {
        var modules = new List<MemoryModule>();
        if (raw.Length < HeaderSize)
            return modules;

        var length = (int)Math.Min(BinaryPrimitives.ReadUInt32LittleEndian(raw[4..8]), (uint)(raw.Length - HeaderSize));
        var table = raw.Slice(HeaderSize, length);

        var at = 0;
        while (at + 4 <= table.Length)
        {
            var type = table[at];
            var formatted = table[at + 1];
            if (formatted < 4 || at + formatted > table.Length)
                break;

            var structure = table.Slice(at, formatted);
            var strings = StringsAfter(table, at + formatted, out var next);

            if (type == MemoryDeviceType && ReadModule(structure, strings) is { } module)
                modules.Add(module);

            if (type == EndOfTableType)
                break;

            at = next;
        }

        return modules;
    }

    private static MemoryModule? ReadModule(ReadOnlySpan<byte> s, IReadOnlyList<string> strings)
    {
        if (s.Length < 0x15)
            return null;

        var sizeBytes = SizeOf(s);
        if (sizeBytes <= 0)
            return null;   // An empty slot.

        var speed = Word(s, 0x15);
        if (speed == 0xFFFF)
            speed = (int)Math.Min(DWord(s, 0x54), int.MaxValue);

        var configured = Word(s, 0x20);
        if (configured == 0xFFFF)
            configured = (int)Math.Min(DWord(s, 0x58), int.MaxValue);

        return new MemoryModule(
            Locator: StringAt(strings, Byte(s, 0x10)) ?? "",
            SizeBytes: sizeBytes,
            SpeedMts: speed,
            ConfiguredMts: configured,
            Kind: Byte(s, 0x12),
            Manufacturer: StringAt(strings, Byte(s, 0x17)),
            PartNumber: StringAt(strings, Byte(s, 0x1A)));
    }

    /// <summary>
    /// Size: 0 is an empty slot and 0xFFFF unknown. Bit 15 set means the rest is in kilobytes,
    /// otherwise megabytes; 0x7FFF means "32 GB or more, see Extended Size", a DWORD of megabytes.
    /// </summary>
    private static long SizeOf(ReadOnlySpan<byte> s)
    {
        var size = Word(s, 0x0C);
        if (size is 0 or 0xFFFF)
            return 0;

        if (size == 0x7FFF)
            return s.Length >= 0x20 ? (DWord(s, 0x1C) & 0x7FFFFFFF) * 1024L * 1024 : 0;

        return (size & 0x8000) != 0 ? (size & 0x7FFF) * 1024L : size * 1024L * 1024;
    }

    private static int Byte(ReadOnlySpan<byte> s, int offset) => offset < s.Length ? s[offset] : 0;

    private static int Word(ReadOnlySpan<byte> s, int offset)
        => offset + 2 <= s.Length ? BinaryPrimitives.ReadUInt16LittleEndian(s[offset..]) : 0;

    private static uint DWord(ReadOnlySpan<byte> s, int offset)
        => offset + 4 <= s.Length ? BinaryPrimitives.ReadUInt32LittleEndian(s[offset..]) : 0;

    /// <summary>
    /// The strings after a structure: each NUL-terminated, the set ending with an extra NUL. A
    /// structure with no strings is followed by two NULs. Indexes into it are 1-based; 0 means
    /// "no string".
    /// </summary>
    private static List<string> StringsAfter(ReadOnlySpan<byte> table, int start, out int next)
    {
        var strings = new List<string>();
        var at = start;

        if (at + 1 < table.Length && table[at] == 0 && table[at + 1] == 0)
        {
            next = at + 2;
            return strings;
        }

        while (at < table.Length && table[at] != 0)
        {
            var end = table[at..].IndexOf((byte)0);
            if (end < 0)
                end = table.Length - at;

            strings.Add(Encoding.ASCII.GetString(table.Slice(at, end)).Trim());
            at += end + 1;
        }

        next = at + 1;
        return strings;
    }

    private static string? StringAt(IReadOnlyList<string> strings, int index)
        => index >= 1 && index <= strings.Count && strings[index - 1] is { Length: > 0 } value ? value : null;

    [LibraryImport("kernel32.dll")]
    private static partial uint GetSystemFirmwareTable(uint provider, uint tableId, byte[]? buffer, uint size);
}
