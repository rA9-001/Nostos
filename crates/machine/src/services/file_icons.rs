//! The icon Windows would draw for a file, as plain pixels. Reads files on disk; opens no process.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use nostos_sys::com::ComGuard;
use nostos_sys::wide;
use windows::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    ReleaseDC,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::UI::Shell::{
    ExtractIconExW, SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::PCWSTR;

/// Top-down BGRA with premultiplied alpha, `width * height * 4` bytes: what Direct2D takes as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPixels {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

struct Icon(HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { DeleteObject(self.0.into()) };
        }
    }
}

/// A file's icon, or `None` when it has none to show: uninstalled, on a missing drive, a dead shortcut.
pub fn try_read(path: &str) -> Option<IconPixels> {
    if path.trim().is_empty() {
        return None;
    }
    // The second try answers from the name alone. A Store app's launcher under WindowsApps is a
    // zero-length link the shell cannot open, and Teams is exactly that.
    read(path, SHGFI_ICON | SHGFI_LARGEICON)
        .or_else(|| read(path, SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES))
}

/// The icon inside an .ico, .exe or .dll, whatever the file is called. The shell goes by the
/// extension, and Windows Installer's cached product icons ("ProductICO", "ARPIco") have none, so
/// it would answer with a blank page.
pub fn try_read_resource(path: &str) -> Option<IconPixels> {
    if path.trim().is_empty() || !Path::new(path).is_file() {
        return None;
    }
    let name = wide(path);
    let mut large = HICON::default();
    let count = unsafe { ExtractIconExW(PCWSTR(name.as_ptr()), 0, Some(&mut large), None, 1) };
    if count == 0 || count == u32::MAX || large.is_invalid() {
        return try_read(path);
    }
    pixels(&Icon(large)).or_else(|| try_read(path))
}

/// The icon for a kind of file, from its extension (".msi"). No such file need exist.
pub fn try_read_file_type(extension: &str) -> Option<IconPixels> {
    if extension.trim().is_empty() {
        return None;
    }
    read(&format!("package{extension}"), SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES)
}

/// One question at a time: while the shell starts up in this process, it has no icon for whoever
/// asks beside the first.
static SHELL: Mutex<()> = Mutex::new(());

fn read(path: &str, flags: SHGFI_FLAGS) -> Option<IconPixels> {
    let _turn = SHELL.lock().unwrap_or_else(PoisonError::into_inner);
    let _com = ComGuard::sta();
    let name = wide(path);
    let mut info = SHFILEINFOW::default();
    let size = size_of::<SHFILEINFOW>() as u32;
    let found = unsafe { SHGetFileInfoW(PCWSTR(name.as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut info), size, flags) };
    if found == 0 || info.hIcon.is_invalid() {
        return None;
    }
    pixels(&Icon(info.hIcon))
}

fn pixels(icon: &Icon) -> Option<IconPixels> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(icon.0, &mut info) }.ok()?;
    let (color, mask) = (Bitmap(info.hbmColor), Bitmap(info.hbmMask));
    if color.0.is_invalid() {
        return None;
    }

    let mut size = BITMAP::default();
    let wanted = size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(color.0.into(), wanted, Some((&raw mut size).cast())) } == 0 {
        return None;
    }
    let (width, height) = (size.bmWidth, size.bmHeight);
    if !(1..=512).contains(&width) || !(1..=512).contains(&height) {
        return None;
    }

    let mut pixels = bits(&color, width, height)?;
    // An icon from before 32-bit colour has no alpha and would be invisible. Its shape is in the
    // AND mask, which is set where the pixel is transparent.
    if transparent(&pixels) && !mask.0.is_invalid() {
        for (pixel, mask) in
            pixels.as_chunks_mut::<4>().0.iter_mut().zip(bits(&mask, width, height)?.as_chunks::<4>().0)
        {
            pixel[3] = if mask[0] == 0 { 255 } else { 0 };
        }
    }
    if transparent(&pixels) {
        return None;
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Some(IconPixels { width: width as u32, height: height as u32, pixels })
}

fn transparent(pixels: &[u8]) -> bool {
    pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0)
}

fn bits(bitmap: &Bitmap, width: i32, height: i32) -> Option<Vec<u8>> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative asks for the top row first.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let lines =
            GetDIBits(screen, bitmap.0, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        (lines != 0).then_some(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_draws_something_for_a_program_and_for_a_file_type() {
        let explorer = nostos_sys::paths::windows().join("explorer.exe");
        let explorer = explorer.to_string_lossy();
        for icon in [try_read(&explorer), try_read_resource(&explorer), try_read_file_type(".txt")] {
            let icon = icon.unwrap();
            assert_eq!(icon.pixels.len(), (icon.width * icon.height * 4) as usize);
            assert!(icon.pixels.as_chunks::<4>().0.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
        }
        assert_eq!(try_read(""), None);
        assert_eq!(try_read_resource(r"C:\no\such\file"), None);
    }
}
