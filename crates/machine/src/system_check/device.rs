//! Questions to device drivers, and the lists Windows keeps of drives and devices.

use nostos_sys::{Handle, from_wide, wide};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::PCWSTR;

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x2D_1400;

pub struct Device(Handle);

impl Device {
    /// With `access` 0 a device answers questions about itself to any account.
    pub fn open(path: &str, access: u32) -> Option<Self> {
        let path = wide(path);
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let name = PCWSTR(path.as_ptr());
        unsafe { CreateFileW(name, access, share, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) }
            .ok()
            .map(|h| Self(Handle(h)))
    }

    /// Sends a question and gives the part of `answer` that was filled in.
    pub fn ask<'a>(&self, code: u32, question: &[u32], answer: &'a mut [u8]) -> Option<&'a [u8]> {
        let mut size = 0;
        let input = (!question.is_empty()).then_some(question.as_ptr().cast());
        let output = Some(answer.as_mut_ptr().cast());
        unsafe {
            let (asked, room) = (size_of_val(question) as u32, answer.len() as u32);
            DeviceIoControl(self.0.get(), code, input, asked, output, room, Some(&mut size), None).ok()?;
        }
        answer.get(..size as usize)
    }

    /// STORAGE_PROPERTY_QUERY: a property's number, the standard query, and what the property wants.
    pub fn property<'a>(&self, question: &[u32], answer: &'a mut [u8]) -> Option<&'a [u8]> {
        self.ask(IOCTL_STORAGE_QUERY_PROPERTY, question, answer)
    }

    /// Whether it has to move a head to get anywhere, which is Windows' own test for a hard disk.
    /// `None` when the drive does not say.
    pub fn incurs_seek_penalty(&self) -> Option<bool> {
        const SEEK_PENALTY: u32 = 7;
        let mut answer = [0; 12];
        self.property(&[SEEK_PENALTY, 0, 0], &mut answer)?.get(8).map(|b| *b != 0)
    }
}

/// `C:\` and so on, with GetDriveType's answer for each.
pub fn drives() -> impl Iterator<Item = (String, u32)> {
    let present = unsafe { GetLogicalDrives() };
    (0..26u8).filter(move |n| present & 1 << n != 0).map(|n| {
        let root = format!("{}:\\", char::from(b'A' + n));
        let kind = unsafe { GetDriveTypeW(PCWSTR(wide(&root).as_ptr())) };
        (root, kind)
    })
}

/// The texts in one of the configuration manager's lists.
pub fn split_list(buffer: &[u16]) -> impl Iterator<Item = String> {
    buffer.split(|unit| *unit == 0).filter(|text| !text.is_empty()).map(String::from_utf16_lossy)
}

/// Fixed-size reads that give 0 past the end.
pub fn byte(data: &[u8], at: usize) -> u8 {
    data.get(at).copied().unwrap_or(0)
}

pub fn word(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

pub fn dword(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes)
}

pub fn qword(data: &[u8], at: usize) -> u64 {
    data.get(at..at + 8).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes)
}

/// Text from a driver: UTF-16 up to a NUL.
pub fn utf16(bytes: &[u8]) -> String {
    let units: Vec<_> = bytes.as_chunks::<2>().0.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    from_wide(&units).trim().into()
}

/// Text in firmware and drives: ASCII, padded with spaces.
pub fn ascii(bytes: &[u8]) -> String {
    let text: String = bytes.iter().map(|b| if b.is_ascii() { char::from(*b) } else { '?' }).collect();
    text.trim().into()
}
