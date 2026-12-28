//! Reads, activates and unhides Windows' power plans, through powrprof rather than powercfg.exe.

use nostos_core::{Error, Result};
use nostos_sys::{from_wide, win32_error};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::System::Power::{
    ACCESS_SCHEME, PowerDeleteScheme, PowerDuplicateScheme, PowerEnumerate, PowerGetActiveScheme,
    PowerReadFriendlyName, PowerSetActiveScheme,
};
use windows::core::GUID;

pub const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);

/// High Performance without core parking. Hidden on desktops since 1803, and a straight loss of
/// battery life on a laptop.
pub const ULTIMATE_PERFORMANCE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);

/// `381b4222-f694-41f0-9685-ff5bb260df2e`, as the journal has it.
pub fn text(scheme: GUID) -> String {
    format!("{scheme:?}").to_lowercase()
}

/// The reverse of [`text`]. Braces are fine.
pub fn parse(text: &str) -> Option<GUID> {
    GUID::try_from(text.trim().trim_matches(['{', '}'])).ok()
}

fn check(code: WIN32_ERROR, what: &str) -> Result<()> {
    if code.is_ok() {
        return Ok(());
    }
    let e = win32_error(code.0);
    Err(Error { message: format!("{what} failed. {}", e.message), ..e })
}

/// Takes over a GUID Windows allocated.
unsafe fn take(pointer: *mut GUID) -> GUID {
    unsafe {
        let guid = if pointer.is_null() { GUID::zeroed() } else { *pointer };
        LocalFree(Some(HLOCAL(pointer.cast())));
        guid
    }
}

pub fn get_active() -> Result<GUID> {
    let mut pointer = std::ptr::null_mut();
    unsafe {
        check(PowerGetActiveScheme(None, &mut pointer), "PowerGetActiveScheme")?;
        Ok(take(pointer))
    }
}

pub fn set_active(scheme: GUID) -> Result<()> {
    check(unsafe { PowerSetActiveScheme(None, Some(&scheme)) }, &format!("PowerSetActiveScheme({})", text(scheme)))
}

/// Every plan that can be activated. The only honest answer to "is it there": Windows gives the
/// name of a plan it ships as a template whether or not the PC has it.
pub fn list() -> Vec<GUID> {
    let mut schemes = Vec::new();
    loop {
        let mut scheme = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        let index = schemes.len() as u32;
        let buffer = Some((&raw mut scheme).cast());
        if unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, index, buffer, &mut size) }.is_err() {
            return schemes;
        }
        schemes.push(scheme);
    }
}

pub fn exists(scheme: GUID) -> bool {
    list().contains(&scheme)
}

/// The PC's copies of a plan Windows ships hidden: the template itself where it is there, and what
/// `powercfg -duplicatescheme` made of it, which has a GUID of its own and only shares the name.
pub fn copies_of(template: GUID) -> Vec<GUID> {
    let schemes: Vec<_> = list().into_iter().map(|s| (s, get_friendly_name(s))).collect();
    copies_among(template, friendly_name(template).as_deref(), &schemes)
}

/// Whether [`copies_of`] would have this plan, without asking Windows about all the others.
pub fn is_copy_of(scheme: GUID, template: GUID) -> bool {
    let named = [(scheme, get_friendly_name(scheme))];
    scheme == template || !copies_among(template, friendly_name(template).as_deref(), &named).is_empty()
}

/// [`copies_of`] over given plans. The template comes first.
pub fn copies_among(template: GUID, template_name: Option<&str>, schemes: &[(GUID, String)]) -> Vec<GUID> {
    let name = template_name.filter(|n| !n.is_empty()).map(str::to_lowercase);
    let itself = schemes.iter().filter(|s| s.0 == template);
    let copies = schemes.iter().filter(|s| s.0 != template && name.as_ref().is_some_and(|n| s.1.to_lowercase() == *n));
    itself.chain(copies).map(|s| s.0).collect()
}

/// Whether this Windows has the template to copy from. Some editions do not.
pub fn has_template(template: GUID) -> bool {
    friendly_name(template).is_some()
}

/// The plan's name, or its GUID where it has none.
pub fn get_friendly_name(scheme: GUID) -> String {
    friendly_name(scheme).unwrap_or_else(|| text(scheme))
}

fn friendly_name(scheme: GUID) -> Option<String> {
    let mut size = 0;
    unsafe { PowerReadFriendlyName(None, Some(&scheme), None, None, None, &mut size) }.ok().ok()?;
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; size.div_ceil(2) as usize];
    let target = Some(buffer.as_mut_ptr().cast());
    unsafe { PowerReadFriendlyName(None, Some(&scheme), None, None, target, &mut size) }.ok().ok()?;
    Some(from_wide(&buffer))
}

/// Removes a plan that was unhidden, so a revert leaves nothing extra in the power menu. Windows
/// refuses for the active one.
pub fn delete(scheme: GUID) -> Result<()> {
    match unsafe { PowerDeleteScheme(None, &scheme) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        code => check(code, &format!("PowerDeleteScheme({})", text(scheme))),
    }
}

/// Makes a hidden plan selectable unless the PC already has a copy. Returns the GUID it ended up
/// with, which is not always the template's: journal that one.
pub fn ensure_available(template: GUID) -> Result<GUID> {
    if let Some(existing) = copies_of(template).first() {
        return Ok(*existing);
    }
    let mut pointer = std::ptr::null_mut();
    unsafe {
        let code = PowerDuplicateScheme(None, &template, &mut pointer);
        check(code, &format!("PowerDuplicateScheme({})", text(template)))?;
        Ok(take(pointer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COPY: GUID = GUID::from_u128(0x63e15678_e0fd_4e41_b577_fba3b403b9c8);
    const NAME: &str = "Ultimate Performance";

    fn schemes(of: &[(GUID, &str)]) -> Vec<(GUID, String)> {
        of.iter().map(|(g, n)| (*g, n.to_string())).collect()
    }

    #[test]
    fn a_copy_under_another_id_is_found_by_the_templates_name() {
        let have =
            schemes(&[(BALANCED, "Balanced"), (COPY, NAME), (GUID::zeroed(), "ChrisTitus - Ultimate Power Plan")]);
        assert_eq!(copies_among(ULTIMATE_PERFORMANCE, Some(NAME), &have), [COPY]);
    }

    #[test]
    fn the_template_itself_comes_first_where_the_pc_has_it() {
        let have = schemes(&[(COPY, NAME), (ULTIMATE_PERFORMANCE, NAME)]);
        assert_eq!(copies_among(ULTIMATE_PERFORMANCE, Some(NAME), &have), [ULTIMATE_PERFORMANCE, COPY]);
    }

    #[test]
    fn nothing_is_found_where_there_is_none_or_the_name_is_unknown() {
        assert!(copies_among(ULTIMATE_PERFORMANCE, Some(NAME), &schemes(&[(BALANCED, "Balanced")])).is_empty());
        assert!(copies_among(ULTIMATE_PERFORMANCE, None, &schemes(&[(COPY, ""), (BALANCED, "Balanced")])).is_empty());
    }

    #[test]
    fn the_active_plan_is_one_of_those_listed_and_has_a_name() {
        let active = get_active().unwrap();
        assert!(exists(active));
        assert!(!get_friendly_name(active).is_empty());
    }

    #[test]
    fn a_guid_is_written_the_way_the_journal_has_it() {
        assert_eq!(text(BALANCED), "381b4222-f694-41f0-9685-ff5bb260df2e");
        assert_eq!(parse("{381B4222-F694-41F0-9685-FF5BB260DF2E}"), Some(BALANCED));
        assert_eq!(parse("nonsense"), None);
    }
}
