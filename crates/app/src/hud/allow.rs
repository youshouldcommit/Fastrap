//! Lets this Windows account count the frames of other programs.
//!
//! Windows allows that to administrators and to one group, "Performance Log Users". The
//! player's account is added to that group, once, by this program running as administrator.

use fastrap_core::{Result, log};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_MEMBER_IN_ALIAS, GetLastError};
use windows_sys::Win32::NetworkManagement::NetManagement::{LOCALGROUP_MEMBERS_INFO_3, NetLocalGroupAddMembers};
use windows_sys::Win32::Security::{CreateWellKnownSid, LookupAccountSidW, SECURITY_MAX_SID_SIZE, WinBuiltinPerfLoggingUsersSid};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_sys::w;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The group's name, which is different in every language of Windows.
fn group() -> Option<Vec<u16>> {
    let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut length = SECURITY_MAX_SID_SIZE;
    let (mut name, mut name_length) = ([0u16; 256], 256);
    let (mut domain, mut domain_length) = ([0u16; 256], 256);
    let mut kind = 0;
    // SAFETY: every buffer is passed with its own length.
    let found = unsafe {
        CreateWellKnownSid(WinBuiltinPerfLoggingUsersSid, null_mut(), sid.as_mut_ptr().cast(), &mut length) != 0
            && LookupAccountSidW(null(), sid.as_mut_ptr().cast(), name.as_mut_ptr(), &mut name_length, domain.as_mut_ptr(), &mut domain_length, &mut kind) != 0
    };
    found.then(|| name.iter().copied().take_while(|c| *c != 0).chain([0]).collect())
}

/// Runs as administrator, for the account that asked.
pub fn join(account: Option<&str>) -> Result<()> {
    let account = account.filter(|a| !a.is_empty()).ok_or("No Windows account was named")?;
    let group = group().ok_or("Windows has no group for counting frames")?;
    let mut name = wide(account);
    let member = LOCALGROUP_MEMBERS_INFO_3 { lgrmi3_domainandname: name.as_mut_ptr() };
    // SAFETY: one entry of the kind level 3 stands for; both names end in a zero.
    let code = unsafe { NetLocalGroupAddMembers(null(), group.as_ptr(), 3, (&raw const member).cast(), 1) };
    match code {
        0 | ERROR_MEMBER_IN_ALIAS => {
            log::line("This account may count frames from its next sign-in to Windows");
            Ok(())
        }
        code => Err(fastrap_core::Error(format!("Windows did not allow it (error {code})"))),
    }
}

/// Asks for an administrator and waits for the answer. False when the player said no.
pub fn ask() -> Result<bool> {
    let part = |name: &str| std::env::var(name).unwrap_or_default();
    let (domain, user) = (part("USERDOMAIN"), part("USERNAME"));
    if user.is_empty() || format!("{domain}{user}").contains('"') {
        return Err("Windows did not say which account this is".into());
    }
    let exe = wide(&std::env::current_exe()?.to_string_lossy());
    let args = wide(&format!("--allow-frames \"{domain}\\{user}\""));
    // SAFETY: the texts outlive the call, and the process handle is closed once.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = w!("runas");
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return match GetLastError() {
                ERROR_CANCELLED => Ok(false),
                code => Err(fastrap_core::Error(format!("Windows did not start Fastrap as administrator (error {code})"))),
            };
        }
        let mut code = 1;
        if !info.hProcess.is_null() {
            WaitForSingleObject(info.hProcess, INFINITE);
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
        }
        if code == 0 { Ok(true) } else { Err("It did not work. The log in Fastrap's folder says why".into()) }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_knows_the_group() {
        assert!(super::group().is_some_and(|name| name.len() > 1));
    }

    #[test]
    fn an_account_is_needed() {
        assert!(super::join(None).is_err() && super::join(Some("")).is_err());
    }
}
