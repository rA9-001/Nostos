//! Reads and writes NVIDIA driver profiles.
//!
//! One session stays loaded and is reused while the database on disk is unchanged. Before every
//! call the files' sizes and times are compared with what they were when it was loaded; if anything
//! wrote them (the NVIDIA Control Panel, Profile Inspector, a driver update) the session is thrown
//! away. So a stale copy is never saved over somebody else's change, and a read does not cost the
//! quarter of a second a load takes.
//!
//! Profiles are named, not handled: a handle is only valid inside the session that produced it, and
//! the journal needs something that still means the same profile next month.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::SystemTime;

use nostos_core::{Error, Result};
use nostos_sys::from_wide;

use super::driver_setting_labels as labels;
use super::nv_api::{self as nv, Application, Handle, NvApi, Profile, Setting, SettingValues, Versioned};

/// What the driver calls the profile everything inherits from.
pub const BASE_PROFILE_NAME: &str = "Base Profile";

/// How a driver setting stores its value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriverSettingType {
    #[default]
    Dword,
    Binary,
    String,
    WString,
    Qword,
    Float,
}

impl DriverSettingType {
    fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::Dword,
            2 => Self::String,
            3 => Self::WString,
            4 => Self::Qword,
            5 => Self::Float,
            _ => Self::Binary,
        }
    }
}

/// Where the value a profile reports for a setting lives. The driver resolves one the way a game
/// sees it: the game's own profile, the global one, the base one, then the built-in default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriverSettingSource {
    /// Stored on this profile.
    Profile,
    /// Inherited from the current global profile.
    Global,
    /// Inherited from the base profile.
    Base,
    /// Stored nowhere: the driver's built-in default.
    #[default]
    Default,
}

impl DriverSettingSource {
    fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::Profile,
            1 => Self::Global,
            2 => Self::Base,
            _ => Self::Default,
        }
    }
}

/// One profile in the driver's database.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriverProfile {
    pub name: String,
    /// The profile every other one inherits from.
    pub is_base: bool,
    /// What the NVIDIA Control Panel calls Global Settings, and what a game inherits from when its
    /// own profile is silent. Usually the base profile itself.
    pub is_global: bool,
    /// NVIDIA ships it, rather than somebody having created it.
    pub is_predefined: bool,
    pub setting_count: u32,
    /// The programs attached to it, as the driver matches them.
    pub applications: Vec<String>,
    /// How many of its values are not NVIDIA's; see [`DriverSetting::is_changed`].
    pub changed_count: usize,
}

/// A setting as one profile sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriverSetting {
    pub id: u32,
    pub name: String,
    pub kind: DriverSettingType,
    pub source: DriverSettingSource,
    /// The value in force is NVIDIA's for this profile. Only means something when the source is
    /// the profile.
    pub is_predefined: bool,
    /// NVIDIA's value for this profile, when it has one.
    pub predefined_dword: Option<u32>,
    pub dword: Option<u32>,
    /// The value of a setting that is not a DWORD; a hex dump for a binary one.
    pub text: Option<String>,
    /// This profile stores a value NVIDIA did not put there. The base profile has no predefined
    /// values at all, so there it means one that differs from the driver's default.
    pub is_changed: bool,
}

/// A setting the installed driver knows, whether or not any profile sets it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriverSettingInfo {
    pub id: u32,
    pub name: String,
    pub kind: DriverSettingType,
    pub default_dword: Option<u32>,
    /// The values the driver lists. Empty means any 32-bit value.
    pub values: Vec<u32>,
}

/// Whether an NVIDIA driver is installed, without loading it: that takes tens of megabytes, which
/// only somebody looking at its settings should pay for.
pub fn is_installed() -> bool {
    nostos_sys::paths::system32().join("nvapi64.dll").is_file()
}

/// Why the NVIDIA driver interface is not usable here; `None` when it is.
pub fn unavailable() -> Option<&'static str> {
    nv::ensure_loaded().err()
}

// ---------------------------------------------------------------- reading

/// Every profile: the global one first, the base one next if it is another, then the rest by name.
pub fn list_profiles() -> Result<Vec<DriverProfile>> {
    with_session(false, |s| {
        let mut scratch = Scratch::new();
        let mut profiles =
            s.all_profiles()?.into_iter().map(|handle| s.profile(handle, &mut scratch)).collect::<Result<Vec<_>>>()?;
        profiles.sort_by_cached_key(|p| (!p.is_global, !p.is_base, p.name.to_uppercase()));
        Ok(profiles)
    })
}

/// One profile, or `None` when the database has none by that name.
pub fn read_profile(profile_name: &str) -> Result<Option<DriverProfile>> {
    with_session(false, |s| s.find(profile_name)?.map(|handle| s.profile(handle, &mut Scratch::new())).transpose())
}

/// The settings stored on one profile. Inherited values are not listed.
pub fn read_profile_settings(profile_name: &str) -> Result<Vec<DriverSetting>> {
    with_session(false, |s| {
        let profile = s.open(profile_name)?;
        let mut info = Profile::zeroed();
        s.info(profile, &mut info)?;
        let mut buffer = Buffer::default();
        let on_base = profile == s.base;
        Ok(s.settings(profile, info.setting_count, &mut buffer)?.map(|raw| s.setting(raw, on_base)).collect())
    })
}

/// One setting as a profile resolves it, inheritance included. `None` when nothing stores it and
/// the driver's built-in default is in force.
pub fn read_setting(profile_name: &str, setting_id: u32) -> Result<Option<DriverSetting>> {
    Ok(read_settings(profile_name, &[setting_id])?.remove(&setting_id).flatten())
}

/// Several settings as one profile resolves them.
pub fn read_settings(profile_name: &str, setting_ids: &[u32]) -> Result<HashMap<u32, Option<DriverSetting>>> {
    with_session(false, |s| {
        let profile = s.open(profile_name)?;
        let mut raw = Setting::zeroed();
        let mut resolved = HashMap::with_capacity(setting_ids.len());
        for &id in setting_ids {
            raw.clear();
            let status = unsafe { (s.api.get_setting)(s.session, profile, id, &mut *raw) };
            let setting = if status == nv::SETTING_NOT_FOUND {
                None
            } else {
                s.api.check(status, "GetSetting")?;
                Some(s.setting(&raw, profile == s.base))
            };
            resolved.insert(id, setting);
        }
        Ok(resolved)
    })
}

/// The profile a program is attached to, matched on the name exactly as the driver stores it,
/// ignoring case. `None` when no profile has it.
pub fn profile_of_application(app_name: &str) -> Result<Option<String>> {
    let app_name = app_name.to_lowercase();
    with_session(false, |s| {
        let mut scratch = Scratch::new();
        for handle in s.all_profiles()? {
            s.info(handle, &mut scratch.info)?;
            let apps = s.applications(handle, scratch.info.app_count, &mut scratch.apps)?;
            if apps.iter().any(|a| a.to_lowercase() == app_name) {
                let name = if handle == s.base { BASE_PROFILE_NAME.into() } else { from_wide(&scratch.info.name) };
                return Ok(Some(name));
            }
        }
        Ok(None)
    })
}

/// Every setting the installed driver knows, with its name and listed values.
pub fn list_known_settings() -> Result<Vec<DriverSettingInfo>> {
    let api = require()?;
    let _one_at_a_time = state();
    let mut ids = vec![0u32; 4096];
    let mut count = ids.len() as u32;
    api.check(unsafe { (api.enum_available_setting_ids)(ids.as_mut_ptr(), &mut count) }, "EnumAvailableSettingIds")?;
    ids.truncate(count as usize);

    let mut buffer = SettingValues::zeroed();
    Ok(ids
        .into_iter()
        .filter_map(|id| {
            let name = api.setting_name(id).filter(|n| !n.trim().is_empty())?;
            let values = available_values(api, id, &mut buffer);
            Some(DriverSettingInfo { id, name, ..values.unwrap_or_default() })
        })
        .collect())
}

// ---------------------------------------------------------------- writing

/// Stores a DWORD value on a profile and saves the database.
pub fn set_dword(profile_name: &str, setting_id: u32, value: u32) -> Result<()> {
    with_session(true, |s| {
        let profile = s.open(profile_name)?;
        let mut setting = Setting::zeroed();
        setting.id = setting_id;
        setting.current[0] = value;
        s.api.check(unsafe { (s.api.set_setting)(s.session, profile, &mut *setting) }, "SetSetting")?;
        s.save()
    })
}

/// Removes a value somebody stored on a profile, so it inherits again. Fine when none is stored.
pub fn delete_setting(profile_name: &str, setting_id: u32) -> Result<()> {
    with_session(true, |s| {
        let profile = s.open(profile_name)?;
        let status = unsafe { (s.api.delete_profile_setting)(s.session, profile, setting_id) };
        s.check_unless(nv::SETTING_NOT_FOUND, status, "DeleteProfileSetting")?;
        s.save()
    })
}

/// Puts a setting back to the value NVIDIA predefined for this profile.
pub fn restore_predefined(profile_name: &str, setting_id: u32) -> Result<()> {
    with_session(true, |s| {
        let profile = s.open(profile_name)?;
        let status = unsafe { (s.api.restore_profile_default_setting)(s.session, profile, setting_id) };
        s.check_unless(nv::SETTING_NOT_FOUND, status, "RestoreProfileDefaultSetting")?;
        s.save()
    })
}

/// Attaches a program to a profile, creating the profile first when asked to. One save covers
/// both, so the profile never exists without the program. Fails when the profile to create exists,
/// the one to use does not, or the program already belongs to one: it can only be in one.
pub fn attach_application(profile_name: &str, app_name: &str, create_profile: bool) -> Result<()> {
    with_session(true, |s| {
        let existing = s.find(profile_name)?;
        let taken = || Error::other(format!("a profile called '{profile_name}' already exists"));
        let profile = if create_profile {
            if existing.is_some() {
                return Err(taken());
            }
            let mut info = Profile::zeroed();
            nv::write_unicode(&mut info.name, profile_name)?;
            let mut created = Handle::default();
            match unsafe { (s.api.create_profile)(s.session, &mut *info, &mut created) } {
                nv::PROFILE_NAME_IN_USE => return Err(taken()),
                status => s.api.check(status, "CreateProfile")?,
            }
            created
        } else {
            existing.ok_or_else(|| Error::other(format!("the driver has no profile called '{profile_name}'")))?
        };

        let mut app = Application::zeroed();
        nv::write_unicode(&mut app.name, app_name)?;
        match unsafe { (s.api.create_application)(s.session, profile, &mut *app) } {
            nv::EXECUTABLE_ALREADY_IN_USE => {
                return Err(Error::other(format!("'{app_name}' already belongs to another profile")));
            }
            status => s.api.check(status, "CreateApplication")?,
        }
        s.save()
    })
}

/// Takes a program off a profile, and the profile too once nothing is attached to it any more when
/// `delete_profile_if_empty`: that is how a profile this program created is undone. A profile or
/// program already gone is the state being asked for.
pub fn detach_application(profile_name: &str, app_name: &str, delete_profile_if_empty: bool) -> Result<()> {
    with_session(true, |s| {
        let Some(profile) = s.find(profile_name)? else { return Ok(()) };
        let status = unsafe { (s.api.delete_application)(s.session, profile, &nv::unicode(app_name)?) };
        s.check_unless(nv::EXECUTABLE_NOT_FOUND, status, "DeleteApplication")?;

        // Never the base profile, whatever the caller thinks it created.
        if delete_profile_if_empty && profile != s.base {
            let mut info = Profile::zeroed();
            s.info(profile, &mut info)?;
            if info.app_count == 0 {
                s.api.check(unsafe { (s.api.delete_profile)(s.session, profile) }, "DeleteProfile")?;
            }
        }
        s.save()
    })
}

// ---------------------------------------------------------------- the session

struct Session {
    api: &'static NvApi,
    handle: Handle,
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { (self.api.destroy_session)(self.handle) };
    }
}

struct Loaded {
    session: Session,
    stamp: Option<DriverDatabaseStamp>,
    /// Every profile in the driver's order, once something asked for them.
    profiles: Vec<Handle>,
}

#[derive(Default)]
struct State {
    loaded: Option<Loaded>,
    /// The profiles' names as last seen; see [`Open::all_profiles`].
    names: Vec<String>,
    /// The driver's default per setting, asked once.
    defaults: HashMap<u32, Option<u32>>,
}

// The session is only used under the lock; NvAPI does not mind which thread that is.
unsafe impl Send for State {}

/// One caller at a time: NvAPI is documented as not thread-safe.
fn state() -> MutexGuard<'static, State> {
    static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn require() -> Result<&'static NvApi> {
    nv::ensure_loaded().map_err(|reason| Error::other(format!("NVIDIA driver profiles are unavailable: {reason}.")))
}

/// Runs `work` on a session that matches the disk. A call that writes or fails throws the session
/// away afterwards: a failed write may have left edits in it that were never saved, and after a
/// good one, reading the stamp now could miss somebody else's save that landed in between.
fn with_session<T>(writes: bool, work: impl FnOnce(&mut Open) -> Result<T>) -> Result<T> {
    let api = require()?;
    let mut state = state();
    let State { loaded, names, defaults } = &mut *state;

    // Read before loading, never after: a save landing between the two then costs an extra load
    // instead of making a stale session look current.
    let stamp = DriverDatabaseStamp::read(None);
    let mut current = match loaded.take() {
        Some(l) if stamp.is_some() && stamp == l.stamp => l,
        _ => Loaded { session: load(api)?, stamp, profiles: Vec::new() },
    };
    let result = Open::new(&mut current, names, defaults).and_then(|mut open| work(&mut open));
    if !writes && result.is_ok() {
        *loaded = Some(current);
    }
    result
}

fn load(api: &'static NvApi) -> Result<Session> {
    let mut handle = Handle::default();
    api.check(unsafe { (api.create_session)(&mut handle) }, "CreateSession")?;
    let session = Session { api, handle };
    api.check(unsafe { (api.load_settings)(handle) }, "LoadSettings")?;
    Ok(session)
}

/// A session in use, with the two profiles the rest inherit from.
struct Open<'a> {
    api: &'static NvApi,
    session: Handle,
    base: Handle,
    global: Handle,
    profiles: &'a mut Vec<Handle>,
    names: &'a mut Vec<String>,
    defaults: &'a mut HashMap<u32, Option<u32>>,
    values: Option<Box<SettingValues>>,
}

/// Buffers used again for each profile: the driver fills 12 KB per setting and 16 KB per program,
/// and fresh memory for thousands of those costs more than the driver's own work.
struct Scratch {
    info: Box<Profile>,
    settings: Buffer<Setting>,
    apps: Buffer<Application>,
}

impl Scratch {
    fn new() -> Self {
        Self { info: Profile::zeroed(), settings: Buffer::default(), apps: Buffer::default() }
    }
}

impl<'a> Open<'a> {
    fn new(
        loaded: &'a mut Loaded,
        names: &'a mut Vec<String>,
        defaults: &'a mut HashMap<u32, Option<u32>>,
    ) -> Result<Self> {
        let Session { api, handle: session } = loaded.session;
        let (mut base, mut global) = (Handle::default(), Handle::default());
        api.check(unsafe { (api.get_base_profile)(session, &mut base) }, "GetBaseProfile")?;
        let status = unsafe { (api.get_current_global_profile)(session, &mut global) };
        if status != nv::OK || global.is_null() {
            global = base;
        }
        Ok(Self { api, session, base, global, profiles: &mut loaded.profiles, names, defaults, values: None })
    }

    fn save(&self) -> Result<()> {
        self.api.check(unsafe { (self.api.save_settings)(self.session) }, "SaveSettings")
    }

    fn check_unless(&self, fine: i32, status: i32, what: &str) -> Result<()> {
        if status == fine { Ok(()) } else { self.api.check(status, what) }
    }

    fn find(&self, profile_name: &str) -> Result<Option<Handle>> {
        if profile_name.eq_ignore_ascii_case(BASE_PROFILE_NAME) {
            return Ok(Some(self.base));
        }
        self.lookup(profile_name)
    }

    fn lookup(&self, profile_name: &str) -> Result<Option<Handle>> {
        let mut handle = Handle::default();
        let name = nv::unicode(profile_name)?;
        let status = unsafe { (self.api.find_profile_by_name)(self.session, &name, &mut handle) };
        self.check_unless(nv::PROFILE_NOT_FOUND, status, "FindProfileByName")?;
        Ok((status == nv::OK).then_some(handle))
    }

    fn open(&self, profile_name: &str) -> Result<Handle> {
        self.find(profile_name)?
            .ok_or_else(|| Error::not_found(format!("the driver has no profile called '{profile_name}'")))
    }

    fn profile_count(&self) -> Result<u32> {
        let mut count = 0;
        self.api.check(unsafe { (self.api.get_num_profiles)(self.session, &mut count) }, "GetNumProfiles")?;
        Ok(count)
    }

    /// Every profile in the driver's order.
    ///
    /// The driver walks its list from the start for each index, so listing its 8000 profiles costs
    /// it 32 million steps: 300 ms, against 12 for everything else asked about them. So the handles
    /// are kept with the session, and after a reload they are looked up by the names seen last
    /// time, which takes 3 ms. As many profiles as names, and each found, means nothing is missing.
    fn all_profiles(&mut self) -> Result<Vec<Handle>> {
        if !self.profiles.is_empty() {
            return Ok(self.profiles.clone());
        }
        let count = self.profile_count()?;
        let mut profiles = Vec::with_capacity(count as usize);
        if self.names.len() == count as usize {
            for name in &*self.names {
                match self.lookup(name)? {
                    Some(handle) => profiles.push(handle),
                    None => break,
                }
            }
            if profiles.len() == profiles.iter().collect::<HashSet<_>>().len() && profiles.len() == self.names.len() {
                self.profiles.clone_from(&profiles);
                return Ok(profiles);
            }
            profiles.clear();
        }

        self.names.clear();
        let mut info = Profile::zeroed();
        for i in 0..count {
            let mut handle = Handle::default();
            let status = unsafe { (self.api.enum_profiles)(self.session, i, &mut handle) };
            if status == nv::END_ENUMERATION {
                break;
            }
            self.api.check(status, "EnumProfiles")?;
            self.info(handle, &mut info)?;
            self.names.push(from_wide(&info.name));
            profiles.push(handle);
        }
        self.profiles.clone_from(&profiles);
        Ok(profiles)
    }

    fn info(&self, profile: Handle, info: &mut Profile) -> Result<()> {
        info.clear();
        self.api.check(unsafe { (self.api.get_profile_info)(self.session, profile, info) }, "GetProfileInfo")
    }

    fn profile(&mut self, handle: Handle, scratch: &mut Scratch) -> Result<DriverProfile> {
        let is_base = handle == self.base;
        self.info(handle, &mut scratch.info)?;
        let info = &scratch.info;
        let mut changed_count = 0;
        for setting in self.settings(handle, info.setting_count, &mut scratch.settings)? {
            changed_count += usize::from(self.is_changed(setting, is_base));
        }
        Ok(DriverProfile {
            name: if is_base { BASE_PROFILE_NAME.into() } else { from_wide(&info.name) },
            is_base,
            is_global: handle == self.global,
            is_predefined: info.is_predefined != 0,
            setting_count: info.setting_count,
            applications: self.applications(handle, info.app_count, &mut scratch.apps)?,
            changed_count,
        })
    }

    fn applications(&self, profile: Handle, count: u32, buffer: &mut Buffer<Application>) -> Result<Vec<String>> {
        let mut names: Vec<String> = Vec::with_capacity(count as usize);
        let slots = buffer.slots(count);
        let filled = self.list(self.api.enum_applications, profile, slots, "EnumApplications")?;
        for app in &slots[..filled] {
            let name = from_wide(&app.name);
            if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                names.push(name);
            }
        }
        Ok(names)
    }

    /// The settings a profile stores, without repeats and without the empty slots (an id of 0 or
    /// 0xFFFFFFFF) the driver leaves when it returns fewer than the profile's count promised.
    fn settings<'b>(
        &self,
        profile: Handle,
        count: u32,
        buffer: &'b mut Buffer<Setting>,
    ) -> Result<impl Iterator<Item = &'b Setting> + use<'b>> {
        let slots = buffer.slots(count);
        let filled = self.list(self.api.enum_settings, profile, slots, "EnumSettings")?;
        let mut seen = HashSet::with_capacity(filled);
        Ok(slots[..filled].iter().filter(move |s| s.id != 0 && s.id != u32::MAX && seen.insert(s.id)))
    }

    /// Asks for a profile's whole list in one call; how many slots were filled.
    fn list<T>(
        &self,
        enumerate: unsafe extern "C" fn(Handle, Handle, u32, *mut u32, *mut T) -> i32,
        profile: Handle,
        slots: &mut [T],
        what: &str,
    ) -> Result<usize> {
        if slots.is_empty() {
            return Ok(0);
        }
        let mut got = slots.len() as u32;
        let status = unsafe { enumerate(self.session, profile, 0, &mut got, slots.as_mut_ptr()) };
        self.check_unless(nv::END_ENUMERATION, status, what)?;
        Ok(if status == nv::OK { slots.len().min(got as usize) } else { 0 })
    }

    fn setting(&mut self, raw: &Setting, on_base: bool) -> DriverSetting {
        let kind = DriverSettingType::from_raw(raw.kind);
        let name = from_wide(&raw.name);
        let bytes = |from: usize, len: usize| raw.current[from..].iter().flat_map(|w| w.to_le_bytes()).take(len);
        DriverSetting {
            id: raw.id,
            name: if name.trim().is_empty() {
                let known = self.api.setting_name(raw.id).or_else(|| labels::name_of(raw.id).map(String::from));
                known.unwrap_or_else(|| format!("0x{:08X}", raw.id))
            } else {
                name
            },
            kind,
            source: DriverSettingSource::from_raw(raw.location),
            is_predefined: raw.is_current_predefined != 0,
            predefined_dword: (kind == DriverSettingType::Dword && raw.is_predefined_valid != 0)
                .then_some(raw.predefined[0]),
            dword: (kind == DriverSettingType::Dword).then_some(raw.current[0]),
            text: match kind {
                DriverSettingType::Dword => None,
                DriverSettingType::String | DriverSettingType::WString => {
                    let units: Vec<u16> =
                        raw.current.iter().flat_map(|w| [*w as u16, (w >> 16) as u16]).take(2048).collect();
                    Some(from_wide(&units))
                }
                DriverSettingType::Qword => Some(format!("0x{:08X}{:08X}", raw.current[1], raw.current[0])),
                DriverSettingType::Float => Some(f32::from_bits(raw.current[0]).to_string()),
                DriverSettingType::Binary => {
                    Some(bytes(1, raw.current[0].min(4096) as usize).map(|b| format!("{b:02X}")).collect())
                }
            },
            is_changed: self.is_changed(raw, on_base),
        }
    }

    fn is_changed(&mut self, raw: &Setting, on_base: bool) -> bool {
        raw.location == 0
            && raw.is_current_predefined == 0
            && (!on_base || (raw.kind == 0 && self.default_of(raw.id).is_some_and(|d| d != raw.current[0])))
    }

    fn default_of(&mut self, setting_id: u32) -> Option<u32> {
        *self.defaults.entry(setting_id).or_insert_with(|| {
            let buffer = self.values.get_or_insert_with(SettingValues::zeroed);
            available_values(self.api, setting_id, buffer)
                .and_then(|v| v.default_dword)
                .or_else(|| labels::default_of(setting_id))
        })
    }
}

fn available_values(api: &NvApi, setting_id: u32, buffer: &mut SettingValues) -> Option<DriverSettingInfo> {
    buffer.clear();
    let mut max = buffer.values.len() as u32;
    if unsafe { (api.enum_available_setting_values)(setting_id, &mut max, buffer) } != nv::OK {
        return None;
    }
    let mut info =
        DriverSettingInfo { id: setting_id, kind: DriverSettingType::from_raw(buffer.kind), ..Default::default() };
    if info.kind == DriverSettingType::Dword {
        info.default_dword = Some(buffer.default[0]);
        // The driver lists the enum's MIN and MAX aliases too, so some values come twice.
        for value in buffer.values.iter().take(buffer.count as usize) {
            if !info.values.contains(&value[0]) {
                info.values.push(value[0]);
            }
        }
    }
    Some(info)
}

/// Room for a list NvAPI fills, kept between profiles.
struct Buffer<T>(Vec<T>);

impl<T> Default for Buffer<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Versioned> Buffer<T> {
    /// `count` slots ready to be filled.
    fn slots(&mut self, count: u32) -> &mut [T] {
        let count = count as usize;
        if self.0.len() < count {
            self.0.reserve_exact(count - self.0.len());
            // Plain integers, for which zero is a value.
            unsafe {
                let spare = self.0.spare_capacity_mut();
                std::ptr::write_bytes(spare.as_mut_ptr(), 0, spare.len());
                self.0.set_len(self.0.capacity());
            }
        }
        self.0[..count].iter_mut().for_each(T::clear);
        &mut self.0[..count]
    }
}

/// The size and last-write time of each file the driver keeps its settings database in. Everything
/// that saves settings writes these files, so equal stamps mean a loaded session is still true.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverDatabaseStamp([Option<(u64, SystemTime)>; 3]);

impl DriverDatabaseStamp {
    /// The files a save writes. nvAppTimestamps is left out: it changes when a game starts.
    pub const FILES: [&str; 3] = ["nvdrsdb0.bin", "nvdrsdb1.bin", "nvdrssel.bin"];

    /// `None` when there is nothing to read; the session is then loaded every time, which is slow
    /// and always right. The driver's own folder unless told otherwise.
    pub fn read(directory: Option<&Path>) -> Option<Self> {
        let directory = match directory {
            Some(directory) => directory.to_path_buf(),
            None => nostos_sys::paths::program_data().join("NVIDIA Corporation").join("Drs"),
        };
        let files = Self::FILES.map(|name| {
            let file = std::fs::metadata(directory.join(name)).ok().filter(|m| m.is_file())?;
            Some((file.len(), file.modified().ok()?))
        });
        files.iter().any(Option::is_some).then_some(Self(files))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("nostos-tests-stamp-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            for file in DriverDatabaseStamp::FILES {
                std::fs::write(path.join(file), [1, 2, 3]).unwrap();
            }
            Self(path)
        }

        fn stamp(&self) -> Option<DriverDatabaseStamp> {
            DriverDatabaseStamp::read(Some(&self.0))
        }

        fn touch(&self, file: &str, time: SystemTime) {
            std::fs::File::options().write(true).open(self.0.join(file)).unwrap().set_modified(time).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_stamp_changes_with_every_save_and_only_then() {
        let folder = Folder::new("saves");
        let first = folder.stamp();
        assert!(first.is_some());
        assert_eq!(folder.stamp(), first);

        // The selector file counts like the two databases.
        for file in DriverDatabaseStamp::FILES {
            let before = folder.stamp();
            folder.touch(file, SystemTime::now() + Duration::from_secs(5));
            assert_ne!(folder.stamp(), before, "{file}");
        }
    }

    #[test]
    fn a_save_that_changes_only_the_size_changes_the_stamp() {
        let folder = Folder::new("size");
        let file = DriverDatabaseStamp::FILES[0];
        let when = std::fs::metadata(folder.0.join(file)).unwrap().modified().unwrap();
        let before = folder.stamp();
        std::fs::write(folder.0.join(file), [1, 2, 3, 4]).unwrap();
        folder.touch(file, when);
        assert_ne!(folder.stamp(), before);
    }

    #[test]
    fn a_folder_without_the_database_gives_no_stamp_so_nothing_is_reused() {
        let folder = Folder::new("empty");
        let empty = folder.0.join("empty");
        std::fs::create_dir(&empty).unwrap();
        assert_eq!(DriverDatabaseStamp::read(Some(&empty)), None);
        assert_eq!(DriverDatabaseStamp::read(Some(&folder.0.join("does-not-exist"))), None);
        // Changes whenever a game starts; counting it would reload the database for no reason.
        assert!(!DriverDatabaseStamp::FILES.contains(&"nvAppTimestamps"));
    }

    /// Only reads. On a PC without an NVIDIA driver every call says why and nothing panics.
    #[test]
    fn reading_the_drivers_profiles_agrees_with_itself() {
        if unavailable().is_some() {
            assert!(list_profiles().is_err());
            return;
        }
        let profiles = list_profiles().unwrap();
        assert!(profiles[0].is_global);
        let base = read_profile("base profile").unwrap().unwrap();
        assert!(base.is_base && profiles.contains(&base));
        assert_eq!(
            read_profile_settings(BASE_PROFILE_NAME).unwrap().iter().filter(|s| s.is_changed).count(),
            base.changed_count
        );
        // A new session finds the profiles by their names, and the same ones.
        state().loaded = None;
        assert!(list_profiles().unwrap() == profiles);
        // Asked together, in one buffer, and one by one, in a buffer each.
        let ids: Vec<u32> = list_known_settings().unwrap().iter().map(|s| s.id).collect();
        for (id, setting) in read_settings(BASE_PROFILE_NAME, &ids).unwrap() {
            assert!(setting.as_ref().is_none_or(|s| s.id == id), "{id} was answered with {setting:?}");
            assert_eq!(read_setting(BASE_PROFILE_NAME, id).unwrap(), setting);
        }
        assert_eq!(read_profile("no such profile, surely").unwrap(), None);
        assert_eq!(
            read_profile_settings("no such profile, surely").unwrap_err().kind,
            nostos_core::ErrorKind::NotFound
        );
    }
}
