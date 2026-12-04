//! Windows startup toggle via HKCU\Software\Microsoft\Windows\CurrentVersion\Run.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "AeroPulseWidget";

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn current_exe_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", exe.display()))
}

fn read_run_value() -> Option<String> {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

pub fn is_enabled() -> bool {
    read_run_value().is_some()
}

pub fn set_enabled(enable: bool) -> bool {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    let status = if enable {
        let Some(cmd) = current_exe_command() else {
            return false;
        };
        let data = wide(&cmd);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                REG_SZ.0,
                Some(data.as_ptr() as *const c_void),
                (data.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())) }
    };
    status == ERROR_SUCCESS
}

/// If autostart is enabled and the executable was moved, update the stored path.
pub fn refresh_path() {
    if let (Some(stored), Some(cmd)) = (read_run_value(), current_exe_command()) {
        if !stored.eq_ignore_ascii_case(&cmd) {
            set_enabled(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_roundtrip() {
        let before = is_enabled();
        assert!(set_enabled(true));
        assert!(is_enabled());
        assert!(set_enabled(false));
        assert!(!is_enabled());
        if before {
            set_enabled(true);
        }
    }
}
