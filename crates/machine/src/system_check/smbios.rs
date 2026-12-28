//! The memory modules, from the firmware's own SMBIOS table: the one Task Manager and WMI read,
//! taken directly. It needs no privilege.
//!
//! Type 17, "Memory Device", is one structure per slot, laid out in the DMTF specification
//! (DSP0134), section 7.18. What lies past a structure's own length counts as absent: older
//! firmware writes shorter ones, and reading on would read the next.

use nostos_checks::system_check::system_facts::MemoryModule;
use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

use super::device::{ascii, byte, dword, word};

/// RawSMBIOSData before the table.
const HEADER_SIZE: usize = 8;
const MEMORY_DEVICE: u8 = 17;
const END_OF_TABLE: u8 = 127;

pub fn read_memory_modules() -> Option<Vec<MemoryModule>> {
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut buffer = vec![0u8; size as usize];
    if size == 0 || unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buffer)) } != size {
        return None;
    }
    Some(parse_memory_modules(&buffer))
}

/// Every filled memory slot in a RawSMBIOSData blob.
pub fn parse_memory_modules(raw: &[u8]) -> Vec<MemoryModule> {
    let mut modules = Vec::new();
    let Some(table) = raw.get(HEADER_SIZE..) else { return modules };
    let table = &table[..table.len().min(dword(raw, 4) as usize)];

    let mut at = 0;
    while at + 4 <= table.len() {
        let (kind, length) = (table[at], usize::from(table[at + 1]));
        let Some(structure) = table.get(at..at + length).filter(|s| s.len() >= 4) else { break };
        let (strings, next) = strings_after(table, at + length);
        if kind == MEMORY_DEVICE {
            modules.extend(read_module(structure, &strings));
        }
        if kind == END_OF_TABLE {
            break;
        }
        at = next;
    }
    modules
}

fn read_module(s: &[u8], strings: &[String]) -> Option<MemoryModule> {
    if s.len() < 0x15 {
        return None;
    }
    // 0xFFFF sends to a longer field that newer firmware has.
    let speed = |short: usize, long: usize| match word(s, short) {
        0xFFFF => dword(s, long).min(i32::MAX as u32) as i32,
        speed => speed.into(),
    };
    // Counted from 1; 0 is "no text".
    let text = |at: usize| strings.get(usize::from(byte(s, at)).checked_sub(1)?).filter(|t| !t.is_empty()).cloned();
    Some(MemoryModule {
        locator: text(0x10).unwrap_or_default(),
        size_bytes: size_of_module(s).filter(|size| *size > 0)?,
        speed_mts: speed(0x15, 0x54),
        configured_mts: speed(0x20, 0x58),
        kind: byte(s, 0x12).into(),
        manufacturer: text(0x17),
        part_number: text(0x1A),
    })
}

/// 0 is an empty slot and 0xFFFF unknown. With bit 15 set the rest is in kilobytes, otherwise in
/// megabytes. 0x7FFF means "32 GB or more", told in a field of its own.
fn size_of_module(s: &[u8]) -> Option<i64> {
    Some(match word(s, 0x0C) {
        0 | 0xFFFF => return None,
        0x7FFF if s.len() < 0x20 => return None,
        0x7FFF => i64::from(dword(s, 0x1C) & 0x7FFF_FFFF) << 20,
        size if size & 0x8000 != 0 => i64::from(size & 0x7FFF) << 10,
        size => i64::from(size) << 20,
    })
}

/// The texts after a structure, each ended by a NUL and the set by one more, and where the next
/// structure starts. A structure without texts is followed by two NULs.
fn strings_after(table: &[u8], start: usize) -> (Vec<String>, usize) {
    if table.get(start..start + 2) == Some(&[0, 0]) {
        return (Vec::new(), start + 2);
    }
    let (mut strings, mut at) = (Vec::new(), start);
    while at < table.len() && table[at] != 0 {
        let rest = &table[at..];
        let text = &rest[..rest.iter().position(|b| *b == 0).unwrap_or(rest.len())];
        strings.push(ascii(text));
        at += text.len() + 1;
    }
    (strings, at + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Table(Vec<u8>);

    impl Table {
        fn with(mut self, kind: u8, mut structure: Vec<u8>, strings: &[&str]) -> Self {
            structure[0] = kind;
            structure[1] = structure.len() as u8;
            self.0.extend(structure);
            for text in strings {
                self.0.extend(text.as_bytes());
                self.0.push(0);
            }
            self.0.extend(if strings.is_empty() { &[0, 0][..] } else { &[0] });
            self
        }

        fn raw(self) -> Vec<u8> {
            [&[0, 3, 6, 0], &(self.0.len() as u32).to_le_bytes()[..], &self.0].concat()
        }
    }

    /// `size` in megabytes, `speed` for both, and the texts 1 to 3 as locator, maker and part.
    fn module(size: u16, speed: u16, kind: u8, extended_size: u32) -> Vec<u8> {
        let mut s = vec![0u8; 0x28];
        s[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        s[0x10] = 1;
        s[0x12] = kind;
        s[0x15..0x17].copy_from_slice(&speed.to_le_bytes());
        s[0x17] = 2;
        s[0x1A] = 3;
        s[0x1C..0x20].copy_from_slice(&extended_size.to_le_bytes());
        s[0x20..0x22].copy_from_slice(&speed.to_le_bytes());
        s
    }

    #[test]
    fn a_filled_slot_reads_its_size_speeds_type_and_part_number() {
        let raw = Table::default()
            .with(0, vec![0; 0x18], &["BIOS vendor"])
            .with(17, module(16384, 2933, 0x1A, 0), &["ChannelA-DIMM1", "04EF", "TEAMGROUP-UD4-3200  "])
            .with(127, vec![0; 4], &[])
            .with(17, module(16384, 2933, 0x1A, 0), &["after the end"])
            .raw();
        let expected = MemoryModule {
            locator: "ChannelA-DIMM1".into(),
            size_bytes: 16 << 30,
            speed_mts: 2933,
            configured_mts: 2933,
            kind: 0x1A,
            manufacturer: Some("04EF".into()),
            part_number: Some("TEAMGROUP-UD4-3200".into()),
        };
        assert_eq!(parse_memory_modules(&raw), [expected]);
    }

    #[test]
    fn an_empty_slot_is_not_a_module() {
        let raw = Table::default()
            .with(17, module(0, 0, 0, 0), &[])
            .with(17, module(8192, 3200, 0x1A, 0), &["DIMM_B1", "Kingston", "KF432C16BB/8"])
            .raw();
        let modules = parse_memory_modules(&raw);
        assert_eq!(modules.iter().map(|m| m.locator.as_str()).collect::<Vec<_>>(), ["DIMM_B1"]);
    }

    #[test]
    fn a_module_of_32_gigabytes_or_more_is_read_from_the_extended_size() {
        let raw = Table::default().with(17, module(0x7FFF, 6000, 0x22, 65536), &["DIMM_A2"]).raw();
        assert_eq!(parse_memory_modules(&raw)[0].size_bytes, 64 << 30);
    }

    #[test]
    fn old_firmware_with_a_short_structure_is_read_without_the_fields_it_does_not_have() {
        // SMBIOS 2.1 wrote 0x15 bytes: no speeds and no part number.
        let mut short = module(4096, 0, 0x1A, 0);
        short.truncate(0x15);
        let module = &parse_memory_modules(&Table::default().with(17, short, &["DIMM0"]).raw())[0];
        assert_eq!((module.speed_mts, module.configured_mts), (0, 0));
        assert_eq!((&module.manufacturer, &module.part_number), (&None, &None));
    }

    #[test]
    fn a_table_cut_short_or_corrupt_reads_what_it_can_and_never_panics() {
        let strings = ["DIMM_A1", "Kingston", "KF432C16BB/8"];
        let mut raw = Table::default()
            .with(17, module(8192, 3200, 0x1A, 0), &strings)
            .with(17, module(8192, 3200, 0x1A, 0), &strings)
            .raw();
        for cut in 0..raw.len() {
            parse_memory_modules(&raw[..cut]);
        }
        // A structure that claims to be shorter than its own header.
        raw[HEADER_SIZE + 1] = 2;
        assert!(parse_memory_modules(&raw).is_empty());
    }
}
