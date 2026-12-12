using System.Text;
using Nostos.Core.SystemCheck;
using Nostos.Win32.SystemCheck;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// Reading the machine for the System check: the firmware's memory table, Steam's and Epic's
/// library files, and one pass over the real machine.
///
/// The parsers are tested against inputs built by hand, malformed ones included, because the
/// firmware table comes from whoever wrote the BIOS and a parser that trusts it reads past its
/// end. The real-machine test asserts only what every machine can settle.
/// </summary>
public sealed class SystemProbeTests
{
    // ------------------------------------------------------------------ SMBIOS

    private sealed class Table
    {
        private readonly List<byte> _bytes = [];

        public Table Structure(byte type, byte[] formatted, params string[] strings)
        {
            formatted[0] = type;
            formatted[1] = (byte)formatted.Length;
            _bytes.AddRange(formatted);

            if (strings.Length == 0)
            {
                _bytes.AddRange([0, 0]);
            }
            else
            {
                foreach (var text in strings)
                {
                    _bytes.AddRange(Encoding.ASCII.GetBytes(text));
                    _bytes.Add(0);
                }

                _bytes.Add(0);
            }

            return this;
        }

        public byte[] Raw()
        {
            var raw = new List<byte> { 0, 3, 6, 0 };
            raw.AddRange(BitConverter.GetBytes((uint)_bytes.Count));
            raw.AddRange(_bytes);
            return [.. raw];
        }
    }

    private static byte[] Module(ushort sizeMb, ushort speed, ushort configured, byte kind = 0x1A,
        byte locator = 1, byte manufacturer = 2, byte part = 3, uint extendedMb = 0, int length = 0x28)
    {
        var s = new byte[length];
        void Word(int at, ushort value)
        {
            if (at + 2 <= s.Length)
                BitConverter.GetBytes(value).CopyTo(s, at);
        }

        Word(0x0C, sizeMb);
        if (0x10 < s.Length) s[0x10] = locator;
        if (0x12 < s.Length) s[0x12] = kind;
        Word(0x15, speed);
        if (0x17 < s.Length) s[0x17] = manufacturer;
        if (0x1A < s.Length) s[0x1A] = part;
        if (0x20 <= s.Length) BitConverter.GetBytes(extendedMb).CopyTo(s, 0x1C);
        Word(0x20, configured);
        return s;
    }

    [Fact]
    public void A_populated_slot_reads_its_size_speeds_type_and_part_number()
    {
        var raw = new Table()
            .Structure(0, new byte[0x18], "BIOS vendor")
            .Structure(17, Module(16384, 2933, 2933), "ChannelA-DIMM1", "04EF", "TEAMGROUP-UD4-3200")
            .Structure(127, new byte[4])
            .Raw();

        var module = Assert.Single(Smbios.ParseMemoryModules(raw));

        Assert.Equal("ChannelA-DIMM1", module.Locator);
        Assert.Equal(16L * 1024 * 1024 * 1024, module.SizeBytes);
        Assert.Equal(2933, module.SpeedMts);
        Assert.Equal(2933, module.ConfiguredMts);
        Assert.Equal(0x1A, module.Kind);
        Assert.Equal("04EF", module.Manufacturer);
        Assert.Equal("TEAMGROUP-UD4-3200", module.PartNumber);
    }

    [Fact]
    public void An_empty_slot_is_not_a_module()
    {
        var raw = new Table()
            .Structure(17, Module(0, 0, 0, locator: 0, manufacturer: 0, part: 0))
            .Structure(17, Module(8192, 3200, 3200), "DIMM_B1", "Kingston", "KF432C16BB/8")
            .Raw();

        var module = Assert.Single(Smbios.ParseMemoryModules(raw));
        Assert.Equal("DIMM_B1", module.Locator);
    }

    [Fact]
    public void A_module_of_32_gigabytes_or_more_is_read_from_the_extended_size()
    {
        var raw = new Table()
            .Structure(17, Module(0x7FFF, 6000, 6000, kind: 0x22, extendedMb: 65536), "DIMM_A2", "G Skill", "F5-6000J3038F64G")
            .Raw();

        Assert.Equal(64L * 1024 * 1024 * 1024, Assert.Single(Smbios.ParseMemoryModules(raw)).SizeBytes);
    }

    [Fact]
    public void Old_firmware_with_a_short_structure_is_read_without_the_fields_it_does_not_have()
    {
        // SMBIOS 2.1 wrote 0x15 bytes: no speed, no configured speed, no part number.
        var raw = new Table()
            .Structure(17, Module(4096, 0, 0, part: 0, manufacturer: 0, length: 0x15), "DIMM0")
            .Raw();

        var module = Assert.Single(Smbios.ParseMemoryModules(raw));
        Assert.Equal(0, module.SpeedMts);
        Assert.Equal(0, module.ConfiguredMts);
        Assert.Null(module.PartNumber);
    }

    [Fact]
    public void A_table_cut_short_or_corrupt_reads_what_it_can_and_never_throws()
    {
        var raw = new Table()
            .Structure(17, Module(8192, 3200, 3200), "DIMM_A1", "Kingston", "KF432C16BB/8")
            .Structure(17, Module(8192, 3200, 3200), "DIMM_B1", "Kingston", "KF432C16BB/8")
            .Raw();

        for (var cut = 0; cut < raw.Length; cut++)
            _ = Smbios.ParseMemoryModules(raw.AsSpan(0, cut));

        var corrupt = (byte[])raw.Clone();
        corrupt[8 + 1] = 2;   // a structure claiming to be shorter than its own header
        Assert.Empty(Smbios.ParseMemoryModules(corrupt));
    }

    // ------------------------------------------------------------------ game libraries

    [Fact]
    public void Steams_library_list_is_read_with_its_escaping_undone()
    {
        const string vdf = """
            "libraryfolders"
            {
                "0"
                {
                    "path"		"C:\\Program Files (x86)\\Steam"
                    "label"		""
                    "apps" { "228980"		"0" }
                }
                "1"
                {
                    "path"		"D:\\SteamLibrary"
                }
            }
            """;

        Assert.Equal([@"C:\Program Files (x86)\Steam", @"D:\SteamLibrary"], Storage.ParseLibraryFolders(vdf));
    }

    [Fact]
    public void An_epic_manifest_gives_its_install_folder_and_a_broken_one_gives_nothing()
    {
        Assert.Equal(@"E:\Epic Games\Fortnite",
            Storage.EpicInstallLocation("""{ "DisplayName": "Fortnite", "InstallLocation": "E:\\Epic Games\\Fortnite" }"""));
        Assert.Null(Storage.EpicInstallLocation("""{ "DisplayName": "Fortnite" }"""));
        Assert.Null(Storage.EpicInstallLocation("not json"));
    }

    // ------------------------------------------------------------------ this machine

    [Fact]
    public void Reading_this_machine_never_throws_and_every_check_has_an_answer()
    {
        var facts = SystemProbe.Read();
        var results = SystemChecks.Evaluate(facts, DateOnly.FromDateTime(DateTime.Today));

        Assert.NotEmpty(results);
        Assert.All(results, r => Assert.Contains(r.Id, SystemChecks.Ids));

        // Every machine has a system drive and a Windows build, whatever else it lacks.
        Assert.Contains(facts.Drives!, d => d.IsSystem);
        Assert.True(facts.Windows!.Build > 0);
    }

    [Fact]
    public void The_system_drive_is_asked_whether_it_spins_without_privilege()
    {
        // Null is an acceptable answer (a RAID set, a VM's virtual disk); throwing is not.
        _ = Storage.IncursSeekPenalty(Path.GetPathRoot(Environment.SystemDirectory)!);
    }
}
