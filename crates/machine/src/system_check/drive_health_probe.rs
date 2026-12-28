//! What each drive says about its own health: wear, temperature, hours, errors.
//!
//! Asked without any access rights, which Windows allows every account: an NVMe drive's health log
//! through the protocol-specific query, a SATA drive's SMART table through the predict-failure
//! request. A drive behind a USB bridge or a RAID controller usually answers neither. Nothing here
//! writes to a drive or sends it a command beyond those two reads.

use std::thread;

use nostos_checks::system_check::system_facts::DriveHealth;
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};

use super::device::{self, Device, ascii, byte, dword, qword, word};

const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 0x2D_1100;
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x56_0000;
const BUS_USB: u32 = 0x07;
const BUS_NVME: u32 = 0x11;

pub fn read() -> Vec<DriveHealth> {
    let mut disks = Vec::new();
    let mut misses = 0;
    // Numbers can have gaps where a drive was taken out.
    for disk in 0..32 {
        if misses == 4 {
            break;
        }
        let Some(device) = Device::open(&format!(r"\\.\PhysicalDrive{disk}"), 0) else {
            misses += 1;
            continue;
        };
        misses = 0;
        disks.push((disk, device));
    }
    let letters = letters_by_disk();
    let read = |(disk, device): (u32, Device)| {
        let mut own: Vec<_> = letters.iter().filter(|l| l.0 == disk).map(|l| l.1.as_str()).collect();
        own.sort_unstable();
        own.dedup();
        read_disk(&device, disk, &own.join(" "))
    };
    // A hard disk takes a third of a second to give its SMART data, so all are asked at once.
    thread::scope(|scope| {
        let read = &read;
        let running: Vec<_> = disks.into_iter().map(|disk| scope.spawn(move || read(disk))).collect();
        running.into_iter().filter_map(|disk| disk.join().ok()).collect()
    })
}

fn read_disk(device: &Device, disk: u32, letters: &str) -> DriveHealth {
    let (model, bus) = describe(device).unwrap_or_default();
    let name = if model.is_empty() { format!("Disk {disk}") } else { model };
    let nvme = bus == BUS_NVME;
    let is_ssd = if nvme { Some(true) } else { device.incurs_seek_penalty().map(|penalty| !penalty) };
    let health = if nvme { read_nvme(device, &name, letters) } else { read_ata(device, &name, letters, is_ssd) };
    health.unwrap_or_else(|| DriveHealth {
        name,
        letters: letters.into(),
        is_nvme: nvme,
        is_ssd,
        is_usb: bus == BUS_USB,
        ..Default::default()
    })
}

fn read_nvme(device: &Device, name: &str, letters: &str) -> Option<DriveHealth> {
    const PROTOCOL_SPECIFIC: u32 = 50;
    const NVME: u32 = 3;
    const LOG_PAGE: u32 = 2;
    const HEALTH_LOG: u32 = 2;
    // The query's head, STORAGE_PROTOCOL_SPECIFIC_DATA in 40 bytes, then room for the page.
    let mut question = [0u32; (8 + 40 + 512) / 4];
    question[0] = PROTOCOL_SPECIFIC;
    question[2..5].copy_from_slice(&[NVME, LOG_PAGE, HEALTH_LOG]);
    question[6..8].copy_from_slice(&[40, 512]);
    let mut answer = [0u8; 8 + 40 + 512];
    if device.property(&question, &mut answer)?.len() < 48 + 192 {
        return None;
    }
    Some(parse_nvme_log(name, letters, &answer[48..]))
}

/// The NVMe SMART / Health Information log: NVM Express base specification, log page 02h.
pub fn parse_nvme_log(name: &str, letters: &str, log: &[u8]) -> DriveHealth {
    let kelvin = i32::from(word(log, 1));
    let long = |at| Some(qword(log, at).min(i64::MAX as u64) as i64);
    DriveHealth {
        name: name.into(),
        letters: letters.into(),
        is_nvme: true,
        is_ssd: Some(true),
        readable: true,
        critical_warning: Some(byte(log, 0).into()),
        temperature_c: (kelvin > 200).then_some(kelvin - 273),
        available_spare_percent: Some(byte(log, 3).into()),
        spare_threshold_percent: Some(byte(log, 4).into()),
        life_used_percent: Some(byte(log, 5).into()),
        power_on_hours: long(128),
        media_errors: long(160),
        ..Default::default()
    }
}

fn read_ata(device: &Device, name: &str, letters: &str, is_ssd: Option<bool>) -> Option<DriveHealth> {
    // STORAGE_PREDICT_FAILURE: the verdict, then the drive's 512 bytes of SMART data.
    let mut answer = [0u8; 4 + 512];
    if device.ask(IOCTL_STORAGE_PREDICT_FAILURE, &[], &mut answer)?.len() < 4 + 362 {
        return None;
    }
    Some(parse_ata_smart(name, letters, is_ssd, dword(&answer, 0) != 0, &answer[4..]))
}

/// An ATA SMART table: a two-byte revision, then 30 entries of 12 bytes with an id, flags (2), the
/// current value, the worst, the raw value (6) and one spare.
pub fn parse_ata_smart(name: &str, letters: &str, is_ssd: Option<bool>, failing: bool, table: &[u8]) -> DriveHealth {
    let entries = || table.get(2..).unwrap_or_default().as_chunks::<12>().0.iter().take(30);
    // Should an id be there twice, the later one counts.
    let entry = |id: u8| entries().rfind(|e| e[0] == id);
    let raw = |id| entry(id).map(|e| (qword(e, 4) >> 8 & 0xFFFF_FFFF_FFFF) as i64);
    let low = |id| raw(id).map(|v| v & 0xFFFF_FFFF);

    // An SSD's remaining life, where its maker counts it down from 100. Each uses an attribute of
    // his own for it.
    let life = [231, 233, 177, 169, 202]
        .into_iter()
        .filter(|_| is_ssd != Some(false))
        .filter_map(|id| entry(id).map(|e| i32::from(e[3])))
        .find(|left| (1..=100).contains(left));
    DriveHealth {
        name: name.into(),
        letters: letters.into(),
        is_ssd,
        readable: true,
        failure_predicted: Some(failing),
        // The low byte. The rest packs the lowest and highest seen.
        temperature_c: raw(194).or_else(|| raw(190)).map(|t| (t & 0xFF) as i32).filter(|t| (1..120).contains(t)),
        life_used_percent: life.map(|left| 100 - left),
        power_on_hours: low(9),
        reallocated: low(5),
        pending: low(197),
        media_errors: low(198),
        ..Default::default()
    }
}

/// STORAGE_DEVICE_DESCRIPTOR: the model and the bus it is on.
fn describe(device: &Device) -> Option<(String, u32)> {
    let mut answer = [0u8; 1024];
    let answer = device.property(&[0, 0, 0], &mut answer).filter(|a| a.len() >= 36)?;
    let text = |offset_at: usize| {
        let text = answer.get(dword(answer, offset_at) as usize..).filter(|_| dword(answer, offset_at) != 0)?;
        Some(ascii(text.split(|b| *b == 0).next()?))
    };
    let (vendor, product) = (text(12).unwrap_or_default(), text(16).unwrap_or_default());
    let repeated = product.get(..vendor.len()).is_some_and(|start| start.eq_ignore_ascii_case(&vendor));
    let model = if repeated { product } else { format!("{vendor} {product}").trim().into() };
    Some((model, dword(answer, 28)))
}

/// Which disk each drive letter is on, so a row can say "C: D:" rather than "Disk 2".
fn letters_by_disk() -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for (root, _) in device::drives().filter(|(_, kind)| matches!(*kind, DRIVE_FIXED | DRIVE_REMOVABLE)) {
        let letter = root.trim_end_matches('\\');
        // VOLUME_DISK_EXTENTS: a count, then 24 bytes for each part of the volume.
        let mut answer = [0u8; 8 + 24 * 8];
        let Some(device) = Device::open(&format!(r"\\.\{letter}"), 0) else { continue };
        let Some(answer) = device.ask(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut answer) else { continue };
        let count = dword(answer, 0) as usize;
        let parts = answer.get(8..).unwrap_or_default().chunks(24).take(count).filter(|p| p.len() >= 4);
        found.extend(parts.map(|part| (dword(part, 0), letter.to_string())));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_nvme_health_log_gives_its_figures() {
        let mut log = [0u8; 512];
        log[1..3].copy_from_slice(&(273u16 + 41).to_le_bytes());
        log[3..6].copy_from_slice(&[100, 10, 7]);
        log[128..136].copy_from_slice(&5_123u64.to_le_bytes());
        log[160..168].copy_from_slice(&u64::MAX.to_le_bytes());
        let drive = parse_nvme_log("Samsung", "C:", &log);
        assert!(drive.is_nvme && drive.readable);
        assert_eq!((drive.temperature_c, drive.life_used_percent), (Some(41), Some(7)));
        assert_eq!((drive.available_spare_percent, drive.spare_threshold_percent), (Some(100), Some(10)));
        assert_eq!((drive.power_on_hours, drive.media_errors), (Some(5_123), Some(i64::MAX)));
        // 0 kelvin is a drive that does not measure.
        assert_eq!(parse_nvme_log("Samsung", "C:", &[0; 512]).temperature_c, None);
    }

    fn table(entries: &[(u8, u8, u64)]) -> Vec<u8> {
        let mut table = vec![0u8; 512];
        for (entry, (id, current, raw)) in table[2..].as_chunks_mut::<12>().0.iter_mut().zip(entries) {
            entry[0] = *id;
            entry[3] = *current;
            entry[5..11].copy_from_slice(&raw.to_le_bytes()[..6]);
            // The spare byte is no part of the value.
            entry[11] = 0xFF;
        }
        table
    }

    #[test]
    fn a_smart_table_gives_its_figures() {
        let table = table(&[
            (5, 100, 8),
            (9, 90, 0x0001_0000_1388),
            (194, 60, 0x0030_0014_0000 | 38),
            (197, 100, 2),
            (198, 100, 1),
            (177, 93, 0),
        ]);
        let drive = parse_ata_smart("Crucial", "D:", Some(true), true, &table);
        assert_eq!(drive.failure_predicted, Some(true));
        assert_eq!((drive.reallocated, drive.pending, drive.media_errors), (Some(8), Some(2), Some(1)));
        // Only the low half counts hours; makers keep other things in the rest.
        assert_eq!((drive.power_on_hours, drive.temperature_c), (Some(5_000), Some(38)));
        assert_eq!(drive.life_used_percent, Some(7));
        // The same attribute on a hard disk is something else.
        assert_eq!(parse_ata_smart("WD", "D:", Some(false), false, &table).life_used_percent, None);
        assert_eq!(parse_ata_smart("WD", "D:", None, false, &[]).power_on_hours, None);
    }
}
