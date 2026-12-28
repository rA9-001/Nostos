//! The slice of NVIDIA's NvAPI that reads and writes driver profiles ("DRS").
//!
//! NvAPI has one export, `nvapi_QueryInterface`, which hands back a function pointer for a numeric
//! id. The ids and the layouts below are NVIDIA's own, from the public NVAPI SDK (nvapi.h). It is
//! the interface the NVIDIA Control Panel and Profile Inspector use: it edits the driver's settings
//! database on disk, and nothing in it touches a running game.

use std::ffi::c_void;
use std::sync::OnceLock;

use nostos_core::{Error, Result};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{s, w};

pub const OK: i32 = 0;
pub const END_ENUMERATION: i32 = -7;
pub const SETTING_NOT_FOUND: i32 = -160;
pub const PROFILE_NOT_FOUND: i32 = -163;
pub const PROFILE_NAME_IN_USE: i32 = -164;
pub const EXECUTABLE_NOT_FOUND: i32 = -166;
pub const EXECUTABLE_ALREADY_IN_USE: i32 = -167;

/// Handles live only inside the session that handed them out.
pub type Handle = *mut c_void;
pub type UnicodeString = [u16; 2048];
/// The value unions: the largest member is the binary setting, a length and 4096 bytes. Everything
/// is declared under `#pragma pack(4)`, so the 64-bit members of later SDKs move nothing.
pub type ValueUnion = [u32; 1025];

/// NVDRS_PROFILE_V1
#[repr(C)]
pub struct Profile {
    pub version: u32,
    pub name: UnicodeString,
    pub gpu_support: u32,
    pub is_predefined: u32,
    pub app_count: u32,
    pub setting_count: u32,
}

/// NVDRS_SETTING_V1
#[repr(C)]
pub struct Setting {
    pub version: u32,
    pub name: UnicodeString,
    pub id: u32,
    pub kind: u32,
    pub location: u32,
    pub is_current_predefined: u32,
    pub is_predefined_valid: u32,
    pub predefined: ValueUnion,
    pub current: ValueUnion,
}

/// NVDRS_APPLICATION_V3
#[repr(C)]
pub struct Application {
    pub version: u32,
    pub is_predefined: u32,
    pub name: UnicodeString,
    pub friendly_name: UnicodeString,
    pub launcher: UnicodeString,
    pub file_in_folder: UnicodeString,
    pub flags: u32,
}

/// NVDRS_SETTING_VALUES_V1
#[repr(C)]
pub struct SettingValues {
    pub version: u32,
    pub count: u32,
    pub kind: u32,
    pub default: ValueUnion,
    pub values: [ValueUnion; 100],
}

/// A structure NvAPI fills, which must say which revision of it the caller means.
///
/// # Safety
/// Only for plain structures of integers: they are created from zeroed memory.
pub unsafe trait Versioned: Sized {
    const REVISION: u32;
    /// MAKE_NVAPI_VERSION
    const VERSION: u32 = size_of::<Self>() as u32 | (Self::REVISION << 16);

    /// Ready to be filled once more. The driver takes some fields as part of the question
    /// (GetSetting answers a leftover id with that setting) and leaves others, such as a name it
    /// does not know, as they were; so whatever says what is in it has to go.
    fn clear(&mut self);

    /// Never on the stack: a list of values is 400 KB.
    fn zeroed() -> Box<Self> {
        let mut this = unsafe { Box::<Self>::new_zeroed().assume_init() };
        this.clear();
        this
    }
}

macro_rules! versioned {
    ($($name:ident = $size:literal, $revision:literal, |$this:ident| $clear:block;)*) => {$(
        const _: () = assert!(size_of::<$name>() == $size);
        unsafe impl Versioned for $name {
            const REVISION: u32 = $revision;
            fn clear(&mut self) {
                self.version = Self::VERSION;
                let $this = self;
                $clear
            }
        }
    )*};
}

versioned! {
    Profile = 4116, 1, |p| {
        (p.name[0], p.gpu_support, p.is_predefined, p.app_count, p.setting_count) = (0, 0, 0, 0, 0);
    };
    Setting = 12_320, 1, |s| {
        (s.name[0], s.id, s.kind, s.location) = (0, 0, 0, 0);
        (s.is_current_predefined, s.is_predefined_valid, s.predefined[0], s.current[0]) = (0, 0, 0, 0);
    };
    Application = 16_396, 3, |a| {
        (a.is_predefined, a.flags) = (0, 0);
        (a.name[0], a.friendly_name[0], a.launcher[0], a.file_in_folder[0]) = (0, 0, 0, 0);
    };
    SettingValues = 414_112, 1, |v| {
        (v.count, v.kind, v.default[0]) = (0, 0, 0);
    };
}

macro_rules! functions {
    ($($(#[$doc:meta])* $name:ident = $id:literal, $label:literal, fn($($arg:ty),*);)*) => {
        pub struct NvApi {
            $($(#[$doc])* pub $name: unsafe extern "C" fn($($arg),*) -> i32,)*
        }

        impl NvApi {
            unsafe fn resolve(query: unsafe extern "C" fn(u32) -> *const c_void) -> Result<Self, String> {
                Ok(Self {$(
                    $name: unsafe {
                        let address = query($id);
                        if address.is_null() {
                            return Err(format!("this NVIDIA driver does not provide NvAPI_{}", $label));
                        }
                        std::mem::transmute::<*const c_void, unsafe extern "C" fn($($arg),*) -> i32>(address)
                    },
                )*})
            }
        }
    };
}

// The profile and program ids were checked against NVIDIA Profile Inspector's wrapper, which uses
// the same ones; the signatures are nvapi.h's.
functions! {
    initialize = 0x0150_E828, "Initialize", fn();
    get_error_message = 0x6C2D_048C, "GetErrorMessage", fn(i32, *mut u8);
    create_session = 0x0694_D52E, "DRS_CreateSession", fn(*mut Handle);
    destroy_session = 0xDAD9_CFF8, "DRS_DestroySession", fn(Handle);
    load_settings = 0x375D_BD6B, "DRS_LoadSettings", fn(Handle);
    save_settings = 0xFCBC_7E14, "DRS_SaveSettings", fn(Handle);
    get_base_profile = 0xDA84_66A0, "DRS_GetBaseProfile", fn(Handle, *mut Handle);
    get_current_global_profile = 0x617B_FF9F, "DRS_GetCurrentGlobalProfile", fn(Handle, *mut Handle);
    get_num_profiles = 0x1DAE_4FBC, "DRS_GetNumProfiles", fn(Handle, *mut u32);
    enum_profiles = 0xBC37_1EE0, "DRS_EnumProfiles", fn(Handle, u32, *mut Handle);
    get_profile_info = 0x61CD_6FD6, "DRS_GetProfileInfo", fn(Handle, Handle, *mut Profile);
    find_profile_by_name = 0x7E4A_9A0B, "DRS_FindProfileByName", fn(Handle, *const UnicodeString, *mut Handle);
    create_profile = 0xCC17_6068, "DRS_CreateProfile", fn(Handle, *mut Profile, *mut Handle);
    delete_profile = 0x1709_3206, "DRS_DeleteProfile", fn(Handle, Handle);
    /// Wants the whole list at once: the start index is not a position in the result.
    enum_applications = 0x7FA2_173A, "DRS_EnumApplications", fn(Handle, Handle, u32, *mut u32, *mut Application);
    create_application = 0x4347_A9DE, "DRS_CreateApplication", fn(Handle, Handle, *mut Application);
    delete_application = 0x2C69_4BC6, "DRS_DeleteApplication", fn(Handle, Handle, *const UnicodeString);
    get_setting = 0x73BF_8338, "DRS_GetSetting", fn(Handle, Handle, u32, *mut Setting);
    set_setting = 0x577D_D202, "DRS_SetSetting", fn(Handle, Handle, *mut Setting);
    /// Wants the whole list at once, like the applications: asked for pages, the second began
    /// again in the middle of the first.
    enum_settings = 0xAE30_39DA, "DRS_EnumSettings", fn(Handle, Handle, u32, *mut u32, *mut Setting);
    delete_profile_setting = 0xE4A2_6362, "DRS_DeleteProfileSetting", fn(Handle, Handle, u32);
    restore_profile_default_setting = 0x53F0_381E, "DRS_RestoreProfileDefaultSetting", fn(Handle, Handle, u32);
    enum_available_setting_ids = 0xF020_614A, "DRS_EnumAvailableSettingIds", fn(*mut u32, *mut u32);
    enum_available_setting_values = 0x2EC3_9F90, "DRS_EnumAvailableSettingValues", fn(u32, *mut u32, *mut SettingValues);
    get_setting_name_from_id = 0xD61C_BE6E, "DRS_GetSettingNameFromId", fn(u32, *mut UnicodeString);
}

/// The driver's interface, loaded and initialised once, or why there is none. A failure is
/// remembered too: a PC without an NVIDIA driver does not grow one while the program runs.
pub fn ensure_loaded() -> Result<&'static NvApi, &'static str> {
    static API: OnceLock<Result<NvApi, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(String::as_str)
}

fn load() -> Result<NvApi, String> {
    // System32 only: the DLL ships with the driver and lives nowhere else, and a planted one beside
    // the program would run with its rights, which may be SYSTEM's.
    let library = unsafe { LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|_| "no NVIDIA driver is installed (nvapi64.dll was not found)")?;
    let api = unsafe {
        let query = GetProcAddress(library, s!("nvapi_QueryInterface"))
            .ok_or("nvapi64.dll does not export nvapi_QueryInterface")?;
        NvApi::resolve(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "C" fn(u32) -> *const c_void,
        >(query))?
    };
    match unsafe { (api.initialize)() } {
        OK => Ok(api),
        status => Err(format!(
            "the NVIDIA driver did not initialise ({}); this usually means no NVIDIA GPU is active",
            api.describe(status)
        )),
    }
}

impl NvApi {
    /// NVIDIA's own text for a status, with the number: "NVAPI_SETTING_NOT_FOUND (-160)".
    fn describe(&self, status: i32) -> String {
        let mut buffer = [0u8; 64];
        if unsafe { (self.get_error_message)(status, buffer.as_mut_ptr()) } == OK {
            let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
            let text = String::from_utf8_lossy(&buffer[..end]);
            if !text.trim().is_empty() {
                return format!("{} ({status})", text.trim());
            }
        }
        format!("status {status}")
    }

    /// The error carries the raw status as its code.
    pub fn check(&self, status: i32, what: &str) -> Result<()> {
        if status == OK {
            return Ok(());
        }
        Err(Error::other(format!("{what} failed: {}", self.describe(status))).with_code(status))
    }

    pub fn setting_name(&self, id: u32) -> Option<String> {
        let mut name: UnicodeString = [0; 2048];
        (unsafe { (self.get_setting_name_from_id)(id, &mut name) } == OK).then(|| nostos_sys::from_wide(&name))
    }
}

pub fn write_unicode(to: &mut UnicodeString, text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() >= to.len() {
        return Err(Error::invalid("NVIDIA strings are limited to 2047 characters."));
    }
    to[..units.len()].copy_from_slice(&units);
    to[units.len()] = 0;
    Ok(())
}

pub fn unicode(text: &str) -> Result<UnicodeString> {
    let mut out = [0; 2048];
    write_unicode(&mut out, text)?;
    Ok(out)
}
