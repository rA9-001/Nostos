//! Reads and writes the per-program graphics settings, one field at a time.
//!
//! Both values are shared strings. One registry value per program holds
//! `GpuPreference=2;SwapEffectUpgradeEnable=1;`, and the compatibility value holds
//! `~ DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE`, where the other flags belong to whatever else
//! set them: the Compatibility tab, an installer, another tool. So every change here reads the
//! string, changes its one field, and writes the rest back as it found it; a value left with
//! nothing in it is removed, which is how Windows itself stores "nothing set". Undo puts back that
//! one field, so undoing one setting never disturbs another.
//!
//! The value name is the program's full path, which is how Settings and the Compatibility tab
//! write it.

use nostos_core::Result;
use nostos_sys::registry::{self, HKCU, Hive, Key, Value};

/// The three per-program graphics settings Windows keeps, and the Games tab changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameSetting {
    /// Settings › System › Display › Graphics, per app: which GPU it runs on. `GpuPreference` in
    /// [`GPU_KEY_PATH`]: 0 let Windows decide, 1 power saving, 2 high performance.
    GpuPreference,
    /// "Optimizations for windowed games", per app (Windows 11 22H2 and later):
    /// `SwapEffectUpgradeEnable` in the same value, 1 on, 0 off.
    WindowedOptimizations,
    /// The exe's Properties › Compatibility › "Disable fullscreen optimizations":
    /// [`FULLSCREEN_FLAG`] in [`LAYERS_KEY_PATH`]. "1" here means the flag is set, so fullscreen
    /// optimizations are off.
    FullscreenOptimizationsOff,
}

pub const GPU_KEY_PATH: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
pub const LAYERS_KEY_PATH: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
pub const FULLSCREEN_FLAG: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

/// Where the settings are kept; the tests have a place of their own.
#[derive(Clone, Debug, PartialEq)]
pub struct GameGraphicsStore {
    hive: Hive,
    gpu_key: String,
    layers_key: String,
}

impl GameGraphicsStore {
    pub fn new(hive: Hive, gpu_key: impl Into<String>, layers_key: impl Into<String>) -> Self {
        Self { hive, gpu_key: gpu_key.into(), layers_key: layers_key.into() }
    }

    /// The signed-in user's own settings, the ones Windows reads.
    pub fn current() -> Self {
        Self::new(HKCU, GPU_KEY_PATH, LAYERS_KEY_PATH)
    }

    /// The field's value, or `None` when it is not set (Windows' default).
    pub fn read(&self, setting: GameSetting, exe: &str) -> Option<String> {
        let (key, field) = self.place(setting);
        let text = registry::read_string(self.hive, key, exe)?;
        match field {
            Some(field) => get_field(&text, field).map(String::from),
            None => has_flag(&text, FULLSCREEN_FLAG).then(|| "1".into()),
        }
    }

    /// Sets the field, or removes it when `value` is `None`.
    pub fn write(&self, setting: GameSetting, exe: &str, value: Option<&str>) -> Result<()> {
        let (key, field) = self.place(setting);
        // What is there and cannot be read must not be written over.
        let current = Key::try_open(self.hive, key)?.map(|k| k.try_get(exe)).transpose()?.flatten();
        let current = current.as_ref().and_then(Value::as_str).unwrap_or("");
        let text = match field {
            Some(field) => set_field(current, field, value),
            None if value == Some("1") => Some(add_flag(current, FULLSCREEN_FLAG)),
            None => remove_flag(current, FULLSCREEN_FLAG),
        };
        match text {
            Some(text) => registry::write(self.hive, key, exe, &Value::String(text)),
            None => registry::delete_value(self.hive, key, exe),
        }
    }

    /// The key, and the field in its value; the fullscreen setting is a flag instead.
    fn place(&self, setting: GameSetting) -> (&str, Option<&'static str>) {
        match setting {
            GameSetting::GpuPreference => (&self.gpu_key, Some("GpuPreference")),
            GameSetting::WindowedOptimizations => (&self.gpu_key, Some("SwapEffectUpgradeEnable")),
            GameSetting::FullscreenOptimizationsOff => (&self.layers_key, None),
        }
    }
}

// ---------------------------------------------------------------- the two string formats

/// The value of one field of "GpuPreference=2;SwapEffectUpgradeEnable=1;".
pub fn get_field<'a>(text: &'a str, field: &str) -> Option<&'a str> {
    fields(text).find(|(name, _)| name.eq_ignore_ascii_case(field)).map(|(_, value)| value)
}

/// The string with one field set, or removed when `value` is `None`. Other fields keep their order
/// and their values. `None` when nothing is left.
pub fn set_field(text: &str, field: &str, value: Option<&str>) -> Option<String> {
    let mut fields: Vec<_> = fields(text).collect();
    let at = fields.iter().position(|(name, _)| name.eq_ignore_ascii_case(field));
    match (at, value) {
        (Some(at), Some(value)) => fields[at].1 = value,
        (Some(at), None) => drop(fields.remove(at)),
        (None, Some(value)) => fields.push((field, value)),
        (None, None) => {}
    }
    (!fields.is_empty()).then(|| fields.iter().map(|(name, value)| format!("{name}={value};")).collect())
}

fn fields(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split(';')
        .filter_map(|part| part.split_once('='))
        .map(|(name, value)| (name.trim(), value.trim()))
        .filter(|(name, _)| !name.is_empty())
}

/// Whether one flag is in "~ DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE".
pub fn has_flag(text: &str, flag: &str) -> bool {
    text.split_whitespace().any(|token| token.eq_ignore_ascii_case(flag))
}

/// The flags with one more. Written with the leading "~" the Compatibility tab writes, which marks
/// the flags as settings rather than an emulated Windows version.
pub fn add_flag(text: &str, flag: &str) -> String {
    if has_flag(text, flag) {
        return text.into();
    }
    let mut tokens: Vec<_> = text.split_whitespace().collect();
    if !tokens.contains(&"~") {
        tokens.insert(0, "~");
    }
    tokens.push(flag);
    tokens.join(" ")
}

/// The flags with one fewer. `None` when nothing but the "~" is left.
pub fn remove_flag(text: &str, flag: &str) -> Option<String> {
    let tokens: Vec<_> = text.split_whitespace().filter(|token| !token.eq_ignore_ascii_case(flag)).collect();
    tokens.iter().any(|&token| token != "~").then(|| tokens.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_field_changes_and_the_others_are_kept() {
        for (before, field, value, after) in [
            ("", "GpuPreference", Some("2"), Some("GpuPreference=2;")),
            ("GpuPreference=1;", "GpuPreference", Some("2"), Some("GpuPreference=2;")),
            ("GpuPreference=2;SwapEffectUpgradeEnable=1;", "GpuPreference", None, Some("SwapEffectUpgradeEnable=1;")),
            (
                "GpuPreference=2;",
                "SwapEffectUpgradeEnable",
                Some("0"),
                Some("GpuPreference=2;SwapEffectUpgradeEnable=0;"),
            ),
            ("GpuPreference=2;", "GpuPreference", None, None),
            (" gpupreference = 1 ; =3; x", "GpuPreference", Some("0"), Some("gpupreference=0;")),
        ] {
            assert_eq!(set_field(before, field, value).as_deref(), after, "{before}");
        }
    }

    #[test]
    fn a_compatibility_flag_is_added_and_removed_without_touching_the_others() {
        const FLAG: &str = FULLSCREEN_FLAG;
        assert_eq!(add_flag("", FLAG), format!("~ {FLAG}"));
        assert_eq!(add_flag("~ HIGHDPIAWARE", FLAG), format!("~ HIGHDPIAWARE {FLAG}"));
        assert_eq!(remove_flag(&format!("~ {FLAG} HIGHDPIAWARE"), FLAG).as_deref(), Some("~ HIGHDPIAWARE"));
        assert_eq!(remove_flag(&format!("~ {FLAG}"), FLAG), None);
        assert!(has_flag(&format!("~ {}", FLAG.to_lowercase()), FLAG));
    }

    #[test]
    fn the_store_writes_one_field_and_removes_the_value_when_nothing_is_left() {
        use GameSetting::*;

        const TESTS: &str = r"Software\NostosTests";
        struct Scratch(String);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = Key::open_write(HKCU, TESTS).and_then(|k| k.delete_tree(&self.0));
            }
        }
        let scratch = Scratch(format!("games-{}", nostos_core::id::new_id()));
        let (gpu, layers) = (format!(r"{TESTS}\{}\Gpu", scratch.0), format!(r"{TESTS}\{}\Layers", scratch.0));
        let store = GameGraphicsStore::new(HKCU, &gpu, &layers);
        let exe = r"C:\Games\My Game\game.exe";
        let read = |setting| store.read(setting, exe);

        assert_eq!(read(GpuPreference), None);
        store.write(GpuPreference, exe, Some("2")).unwrap();
        store.write(WindowedOptimizations, exe, Some("1")).unwrap();
        assert_eq!((read(GpuPreference).as_deref(), read(WindowedOptimizations).as_deref()), (Some("2"), Some("1")));

        store.write(GpuPreference, exe, None).unwrap();
        assert_eq!((read(GpuPreference), read(WindowedOptimizations).as_deref()), (None, Some("1")));
        store.write(WindowedOptimizations, exe, None).unwrap();
        assert_eq!(registry::read(HKCU, &gpu, exe), None);

        store.write(FullscreenOptimizationsOff, exe, Some("1")).unwrap();
        assert_eq!(read(FullscreenOptimizationsOff).as_deref(), Some("1"));
        store.write(FullscreenOptimizationsOff, exe, None).unwrap();
        assert_eq!(registry::read(HKCU, &layers, exe), None);
    }
}
