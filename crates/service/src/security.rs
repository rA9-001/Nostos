//! Accounts, and who may touch what this service creates.

use nostos_core::Result;
use nostos_sys::{Handle, WinResult, from_pwstr, from_wide, wide};
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use windows::Win32::Foundation::{HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW,
    SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, LookupAccountSidW, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SID_NAME_USE, TOKEN_QUERY,
    TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::{Owned, PCWSTR, PWSTR};

/// Whether this runs as LocalSystem, whose HKCU is not the user's: what is written there appears
/// to work, and changes nothing the user would ever see.
pub fn is_system() -> bool {
    ServiceConfiguration::current_user_sid().is_ok_and(|sid| sid == "S-1-5-18")
}

/// Access rules in Windows' text form, ready to create something with.
pub struct SecurityDescriptor(Owned<HLOCAL>);

// Only ever read.
unsafe impl Send for SecurityDescriptor {}
unsafe impl Sync for SecurityDescriptor {}

impl SecurityDescriptor {
    pub fn parse(sddl: &str) -> Result<Self> {
        let sddl = wide(sddl);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            let sddl = PCWSTR(sddl.as_ptr());
            ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &mut descriptor, None).win()?;
            Ok(Self(Owned::new(HLOCAL(descriptor.0))))
        }
    }

    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}

/// The SID as Windows writes it, or `None` when the text is not one. Text from a file goes
/// through here before it becomes part of an access rule.
pub fn normal_sid(text: &str) -> Option<String> {
    let text = wide(text);
    let mut sid = PSID::default();
    unsafe {
        ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &mut sid).ok()?;
        let sid = Owned::new(HLOCAL(sid.0));
        let mut normal = PWSTR::null();
        ConvertSidToStringSidW(PSID(sid.0), &mut normal).ok()?;
        let normal = Owned::new(HLOCAL(normal.0.cast()));
        Some(from_pwstr(PWSTR(normal.0.cast())))
    }
}

/// "NT AUTHORITY\SYSTEM".
pub fn current_account() -> String {
    unsafe { account_of(GetCurrentProcess()) }.unwrap_or_else(|| "unknown".into())
}

pub fn account_of_process(id: u32) -> Option<String> {
    unsafe { account_of(Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?).get()) }
}

unsafe fn account_of(process: HANDLE) -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        // The structure is followed by the SID it points at. u64 keeps it aligned.
        let mut user = [0u64; 32];
        let (mut size, bytes) = (0, size_of_val(&user) as u32);
        GetTokenInformation(token.get(), TokenUser, Some(user.as_mut_ptr().cast()), bytes, &mut size).ok()?;
        let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;

        let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
        let (mut name_size, mut domain_size) = (name.len() as u32, domain.len() as u32);
        LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_size,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_size,
            &mut SID_NAME_USE::default(),
        )
        .ok()?;
        Some(format!(r"{}\{}", from_wide(&domain), from_wide(&name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sid_gets_into_an_access_rule() {
        assert_eq!(normal_sid("S-1-5-21-1-2-3-1001").as_deref(), Some("S-1-5-21-1-2-3-1001"));
        for bad in ["", "S-1", "somebody", "S-1-5-18)(A;;FA;;;WD", "S-1-5-21-1-2-3-1001;"] {
            assert_eq!(normal_sid(bad), None, "{bad}");
        }
        assert!(SecurityDescriptor::parse("D:(nonsense").is_err());
    }

    #[test]
    fn accounts_have_names() {
        let own = current_account();
        assert!(own.contains('\\'), "{own}");
        assert_eq!(account_of_process(std::process::id()), Some(own));
        assert_eq!(account_of_process(3), None);
    }
}
