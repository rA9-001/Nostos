//! The registry, always in its 64-bit view: several graphics and multimedia keys exist only
//! there, and silently landing in Wow6432Node makes a change that "applies" and does nothing.

use nostos_core::{Error, ErrorKind, Result, Timestamp};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, FILETIME, WIN32_ERROR,
};
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, PWSTR};

use crate::{from_wide, wide, win32_error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    LocalMachine,
    CurrentUser,
    ClassesRoot,
    Users,
}

impl Hive {
    pub fn parse(name: &str) -> Result<Self> {
        match name.to_ascii_uppercase().as_str() {
            "HKLM" | "HKEY_LOCAL_MACHINE" => Ok(Self::LocalMachine),
            "HKCU" | "HKEY_CURRENT_USER" => Ok(Self::CurrentUser),
            "HKCR" | "HKEY_CLASSES_ROOT" => Ok(Self::ClassesRoot),
            "HKU" | "HKEY_USERS" => Ok(Self::Users),
            _ => Err(Error::invalid(format!("Unsupported hive '{name}'."))),
        }
    }

    fn handle(self) -> HKEY {
        match self {
            Self::LocalMachine => HKEY_LOCAL_MACHINE,
            Self::CurrentUser => HKEY_CURRENT_USER,
            Self::ClassesRoot => HKEY_CLASSES_ROOT,
            Self::Users => HKEY_USERS,
        }
    }
}

pub const HKLM: Hive = Hive::LocalMachine;
pub const HKCU: Hive = Hive::CurrentUser;
pub const HKCR: Hive = Hive::ClassesRoot;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    String(String),
    /// Not expanded; see `paths::expand_env`.
    ExpandString(String),
    MultiString(Vec<String>),
    Dword(u32),
    Qword(u64),
    Binary(Vec<u8>),
    /// A type this program has no use for: REG_NONE and the hardware ones.
    Other(u32, Vec<u8>),
}

impl Value {
    fn from_raw(kind: u32, bytes: Vec<u8>) -> Self {
        let text = || {
            let units: Vec<u16> = bytes.as_chunks().0.iter().map(|&unit| u16::from_le_bytes(unit)).collect();
            from_wide(&units)
        };
        match REG_VALUE_TYPE(kind) {
            REG_SZ => Self::String(text()),
            REG_EXPAND_SZ => Self::ExpandString(text()),
            REG_MULTI_SZ => {
                let units: Vec<u16> = bytes.as_chunks().0.iter().map(|&unit| u16::from_le_bytes(unit)).collect();
                let mut items: Vec<String> = units.split(|&u| u == 0).map(String::from_utf16_lossy).collect();
                while items.last().is_some_and(String::is_empty) {
                    items.pop();
                }
                Self::MultiString(items)
            }
            REG_DWORD if bytes.len() >= 4 => Self::Dword(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
            REG_QWORD if bytes.len() >= 8 => Self::Qword(u64::from_le_bytes(bytes[..8].try_into().unwrap_or_default())),
            REG_BINARY => Self::Binary(bytes),
            _ => Self::Other(kind, bytes),
        }
    }

    fn to_raw(&self) -> (REG_VALUE_TYPE, Vec<u8>) {
        let units = |v: Vec<u16>| v.into_iter().flat_map(u16::to_le_bytes).collect();
        match self {
            Self::String(s) => (REG_SZ, units(wide(s))),
            Self::ExpandString(s) => (REG_EXPAND_SZ, units(wide(s))),
            Self::MultiString(items) => (REG_MULTI_SZ, units(items.iter().flat_map(wide).chain([0]).collect())),
            Self::Dword(v) => (REG_DWORD, v.to_le_bytes().to_vec()),
            Self::Qword(v) => (REG_QWORD, v.to_le_bytes().to_vec()),
            Self::Binary(b) => (REG_BINARY, b.clone()),
            Self::Other(kind, b) => (REG_VALUE_TYPE(*kind), b.clone()),
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) | Self::ExpandString(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_dword(&self) -> Option<u32> {
        if let Self::Dword(v) = self { Some(*v) } else { None }
    }

    /// The name .NET's `RegistryValueKind` gives the type. Journals on disk hold these names.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::String(_) => "String",
            Self::ExpandString(_) => "ExpandString",
            Self::MultiString(_) => "MultiString",
            Self::Dword(_) => "DWord",
            Self::Qword(_) => "QWord",
            Self::Binary(_) => "Binary",
            Self::Other(0, _) => "None",
            Self::Other(..) => "Unknown",
        }
    }
}

/// An open key.
pub struct Key(HKEY);

unsafe impl Send for Key {}

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn check(code: WIN32_ERROR) -> Result<()> {
    if code.is_ok() { Ok(()) } else { Err(win32_error(code.0)) }
}

fn missing(code: WIN32_ERROR) -> bool {
    code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND
}

impl Key {
    /// `None` when the key does not exist or may not be read.
    pub fn open(hive: Hive, path: &str) -> Option<Self> {
        Self::open_raw(hive.handle(), path, KEY_READ).ok()
    }

    /// `Ok(None)` when there is no such key, an error when it is there and may not be read: a
    /// snapshot must not take the second for the first.
    pub fn try_open(hive: Hive, path: &str) -> Result<Option<Self>> {
        match Self::open_raw(hive.handle(), path, KEY_READ) {
            Ok(key) => Ok(Some(key)),
            Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn open_write(hive: Hive, path: &str) -> Result<Self> {
        Self::open_raw(hive.handle(), path, KEY_READ | KEY_WRITE)
    }

    /// The 32-bit view, for lists programs keep separately in each.
    pub fn open_32(hive: Hive, path: &str) -> Option<Self> {
        let path = wide(path);
        let mut key = HKEY::default();
        unsafe { RegOpenKeyExW(hive.handle(), PCWSTR(path.as_ptr()), None, KEY_READ | KEY_WOW64_32KEY, &mut key) }
            .is_ok()
            .then_some(Self(key))
    }

    fn open_raw(parent: HKEY, path: &str, access: REG_SAM_FLAGS) -> Result<Self> {
        let path = wide(path);
        let mut key = HKEY::default();
        check(unsafe { RegOpenKeyExW(parent, PCWSTR(path.as_ptr()), None, access | KEY_WOW64_64KEY, &mut key) })?;
        Ok(Self(key))
    }

    /// Opens for writing, creating every missing step of the path.
    pub fn create(hive: Hive, path: &str) -> Result<Self> {
        let path = wide(path);
        let mut key = HKEY::default();
        check(unsafe {
            RegCreateKeyExW(
                hive.handle(),
                PCWSTR(path.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                None,
                &mut key,
                None,
            )
        })?;
        Ok(Self(key))
    }

    pub fn subkey(&self, name: &str) -> Option<Self> {
        Self::open_raw(self.0, name, KEY_READ).ok()
    }

    pub fn subkey_write(&self, name: &str) -> Result<Self> {
        Self::open_raw(self.0, name, KEY_READ | KEY_WRITE)
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        self.try_get(name).ok().flatten()
    }

    /// `Ok(None)` when there is no such value.
    pub fn try_get(&self, name: &str) -> Result<Option<Value>> {
        let name = wide(name);
        let name = PCWSTR(name.as_ptr());
        let mut buffer = vec![0u8; 512];
        loop {
            let (mut kind, mut size) = (REG_VALUE_TYPE(0), buffer.len() as u32);
            let code = unsafe {
                RegQueryValueExW(self.0, name, None, Some(&mut kind), Some(buffer.as_mut_ptr()), Some(&mut size))
            };
            if code == ERROR_MORE_DATA {
                buffer.resize((size as usize).max(buffer.len() * 2), 0);
                continue;
            }
            if missing(code) {
                return Ok(None);
            }
            check(code)?;
            buffer.truncate(size as usize);
            return Ok(Some(Value::from_raw(kind.0, buffer)));
        }
    }

    pub fn string(&self, name: &str) -> Option<String> {
        self.get(name).and_then(|v| v.as_str().map(String::from))
    }

    /// A string with `%NAME%` replaced, as `Registry.GetValue` hands it out by default.
    pub fn string_expanded(&self, name: &str) -> Option<String> {
        match self.get(name)? {
            Value::ExpandString(s) => Some(crate::paths::expand_env(&s)),
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn dword(&self, name: &str) -> Option<u32> {
        self.get(name)?.as_dword()
    }

    pub fn qword(&self, name: &str) -> Option<u64> {
        match self.get(name)? {
            Value::Qword(v) => Some(v),
            Value::Dword(v) => Some(v.into()),
            _ => None,
        }
    }

    pub fn binary(&self, name: &str) -> Option<Vec<u8>> {
        match self.get(name)? {
            Value::Binary(b) => Some(b),
            _ => None,
        }
    }

    pub fn set(&self, name: &str, value: &Value) -> Result<()> {
        let name = wide(name);
        let (kind, bytes) = value.to_raw();
        check(unsafe { RegSetValueExW(self.0, PCWSTR(name.as_ptr()), None, kind, Some(&bytes)) })
    }

    /// Fine when there is no such value.
    pub fn delete_value(&self, name: &str) -> Result<()> {
        let name = wide(name);
        let code = unsafe { RegDeleteValueW(self.0, PCWSTR(name.as_ptr())) };
        if missing(code) { Ok(()) } else { check(code) }
    }

    pub fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buffer = [0u16; 256];
        for i in 0.. {
            let mut size = buffer.len() as u32;
            let name = PWSTR(buffer.as_mut_ptr());
            if unsafe { RegEnumKeyExW(self.0, i, Some(name), &mut size, None, None, None, None) }.is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&buffer[..size as usize]));
        }
        out
    }

    pub fn value_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buffer = vec![0u16; 16_384];
        for i in 0.. {
            let mut size = buffer.len() as u32;
            let name = PWSTR(buffer.as_mut_ptr());
            if unsafe { RegEnumValueW(self.0, i, Some(name), &mut size, None, None, None, None) }.is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&buffer[..size as usize]));
        }
        out
    }

    /// When anything in the key last changed.
    pub fn last_write(&self) -> Option<Timestamp> {
        let mut time = FILETIME::default();
        unsafe { RegQueryInfoKeyW(self.0, None, None, None, None, None, None, None, None, None, None, Some(&mut time)) }
            .is_ok()
            .then(|| crate::time::from_filetime(time))
    }

    /// Deletes a key below this one with everything in it. Fine when it does not exist.
    pub fn delete_tree(&self, name: &str) -> Result<()> {
        let name = wide(name);
        let code = unsafe { RegDeleteTreeW(self.0, PCWSTR(name.as_ptr())) };
        if missing(code) { Ok(()) } else { check(code) }
    }

    /// The raw handle, for the functions with no wrapper here.
    pub fn raw(&self) -> HKEY {
        self.0
    }
}

pub fn exists(hive: Hive, path: &str) -> bool {
    Key::open(hive, path).is_some()
}

pub fn read(hive: Hive, path: &str, name: &str) -> Option<Value> {
    Key::open(hive, path)?.get(name)
}

pub fn read_string(hive: Hive, path: &str, name: &str) -> Option<String> {
    Key::open(hive, path)?.string(name)
}

pub fn read_dword(hive: Hive, path: &str, name: &str) -> Option<u32> {
    Key::open(hive, path)?.dword(name)
}

pub fn write(hive: Hive, path: &str, name: &str, value: &Value) -> Result<()> {
    Key::create(hive, path)?.set(name, value).map_err(|e| {
        if e.code != Some(win32_error(ERROR_ACCESS_DENIED.0).code.unwrap_or(0)) {
            return e;
        }
        // The key opened for writing and then refused this one value: a kernel callback enforcing
        // a Group Policy that owns the setting. Windows' own message sends people to look at
        // permissions and at running as administrator, neither of which is the problem.
        let hive = match hive {
            Hive::LocalMachine => "HKLM",
            Hive::CurrentUser => "HKCU",
            Hive::ClassesRoot => "HKCR",
            Hive::Users => "HKU",
        };
        Error::new(
            ErrorKind::Access,
            format!(
                "Windows refused to set {hive}\\{path}\\{name}. The key itself is writable, so this is not a \
                 permissions problem: a Group Policy on this machine owns that setting and blocks writes to it from \
                 anything else. Running as administrator will not help."
            ),
        )
    })
}

pub fn delete_value(hive: Hive, path: &str, name: &str) -> Result<()> {
    match Key::open_write(hive, path) {
        Ok(key) => key.delete_value(name),
        Err(e) if e.kind == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_round_trips() {
        let path = format!("Software\\NostosTests\\sys-{}", std::process::id());
        let values = [
            Value::String("héllo".into()),
            Value::ExpandString("%PATH%".into()),
            Value::MultiString(vec!["a".into(), "b c".into()]),
            Value::Dword(u32::MAX),
            Value::Qword(1 << 40),
            Value::Binary((0..=255).cycle().take(3000).collect()),
        ];
        for value in &values {
            write(HKCU, &path, "x", value).unwrap();
            assert_eq!(read(HKCU, &path, "x").as_ref(), Some(value));
        }
        assert_eq!(Key::open(HKCU, &path).unwrap().value_names(), ["x"]);
        delete_value(HKCU, &path, "x").unwrap();
        delete_value(HKCU, &path, "x").unwrap();
        assert_eq!(read(HKCU, &path, "x"), None);
        Key::open_write(HKCU, "Software").unwrap().delete_tree(&path["Software\\".len()..]).unwrap();
        assert!(!exists(HKCU, &path));
    }
}
