//! The version block Windows files carry.

use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::core::PCWSTR;

use crate::{from_wide, wide};

/// Everything a file says about itself. Read once, asked many times.
pub struct FileVersion {
    block: Vec<u8>,
    language: Option<String>,
}

impl FileVersion {
    pub fn read(path: impl AsRef<Path>) -> Option<Self> {
        let name = wide(path.as_ref());
        let name = PCWSTR(name.as_ptr());
        unsafe {
            let size = GetFileVersionInfoSizeW(name, None);
            if size == 0 {
                return None;
            }
            let mut block = vec![0u8; size as usize];
            GetFileVersionInfoW(name, None, size, block.as_mut_ptr().cast()).ok()?;
            let mut this = Self { block, language: None };
            this.language = this
                .query("\\VarFileInfo\\Translation")
                .filter(|(_, len)| *len >= 4)
                .map(|(p, _)| *p.cast::<[u16; 2]>())
                .map(|[lang, page]| format!("{lang:04x}{page:04x}"));
            Some(this)
        }
    }

    unsafe fn query(&self, what: &str) -> Option<(*const c_void, u32)> {
        let what = wide(what);
        let (mut p, mut len) = (std::ptr::null_mut(), 0);
        let found = unsafe { VerQueryValueW(self.block.as_ptr().cast(), PCWSTR(what.as_ptr()), &mut p, &mut len) };
        (found.as_bool() && !p.is_null()).then_some((p.cast_const(), len))
    }

    /// Major, minor, build, revision of the file.
    pub fn file_version(&self) -> Option<[u16; 4]> {
        let (p, _) = unsafe { self.query("\\") }?;
        let info = unsafe { &*p.cast::<VS_FIXEDFILEINFO>() };
        let (hi, lo) = (info.dwFileVersionMS, info.dwFileVersionLS);
        Some([(hi >> 16) as u16, hi as u16, (lo >> 16) as u16, lo as u16])
    }

    /// `FileDescription`, `CompanyName`, `ProductName`, `FileVersion`, `ProductVersion` and so on.
    pub fn string(&self, name: &str) -> Option<String> {
        let languages = self.language.iter().map(String::as_str).chain(["040904b0", "040904e4", "04090000"]);
        for language in languages {
            if let Some((p, len)) = unsafe { self.query(&format!("\\StringFileInfo\\{language}\\{name}")) } {
                let text = from_wide(unsafe { std::slice::from_raw_parts(p.cast::<u16>(), len as usize) });
                if !text.trim().is_empty() {
                    return Some(text.trim().to_string());
                }
            }
        }
        None
    }
}
