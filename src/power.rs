use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID},
    Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    },
    System::{
        Shutdown::{
            EWX_POWEROFF, EWX_SHUTDOWN, ExitWindowsEx, SHTDN_REASON_FLAG_PLANNED,
            SHTDN_REASON_MAJOR_APPLICATION, SHTDN_REASON_MINOR_OTHER,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

struct TokenHandle(HANDLE);

impl Drop for TokenHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn lookup_shutdown_luid() -> Result<LUID, String> {
    let mut luid = LUID::default();
    if unsafe { LookupPrivilegeValueW(null(), SE_SHUTDOWN_NAME, &mut luid) } == 0 {
        return Err(format!(
            "查询系统关机权限失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(luid)
}

fn privilege_error(code: u32) -> String {
    if code == ERROR_NOT_ALL_ASSIGNED {
        "当前账户没有系统关机权限，请检查 Windows 组策略或手动关机。".to_owned()
    } else {
        format!(
            "启用系统关机权限失败：{}",
            std::io::Error::from_raw_os_error(code as i32)
        )
    }
}

fn enable_shutdown_privilege() -> Result<(), String> {
    let mut raw_token: HANDLE = null_mut();
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut raw_token,
        )
    } == 0
    {
        return Err(format!(
            "打开进程令牌失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let token = TokenHandle(raw_token);
    let luid = lookup_shutdown_luid()?;
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    if unsafe {
        AdjustTokenPrivileges(
            token.0,
            0,
            &privileges,
            0,
            null_mut(),
            null_mut(),
        )
    } == 0
    {
        return Err(format!(
            "启用系统关机权限失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let last_error = unsafe { GetLastError() };
    if last_error != 0 {
        return Err(privilege_error(last_error));
    }
    Ok(())
}

/// Initiates a graceful full Windows shutdown (power off, not sleep/hibernate/fast-startup).
pub fn shutdown_now() -> Result<(), String> {
    enable_shutdown_privilege()?;
    // Omit EWX_HYBRID_SHUTDOWN for a full power-off and omit EWX_FORCE so apps with unsaved work
    // can still prompt the user through Windows's standard shutdown flow.
    let flags = EWX_SHUTDOWN | EWX_POWEROFF;
    let reason =
        SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    if unsafe { ExitWindowsEx(flags, reason) } == 0 {
        return Err(format!(
            "发起系统关机失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_privilege_luid_resolves_and_error_messages_are_clear() {
        let luid = lookup_shutdown_luid().expect("SeShutdownPrivilege LUID should resolve");
        assert!(luid.LowPart != 0 || luid.HighPart != 0);
        let denied = privilege_error(ERROR_NOT_ALL_ASSIGNED);
        assert!(denied.contains("没有系统关机权限"));
        let other = privilege_error(5);
        assert!(other.contains("启用系统关机权限失败"));
    }
}
