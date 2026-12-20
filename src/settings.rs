//! Persistent widget preferences in HKCU\Software\AeroPulseWidget (zero files on disk).

use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD,
};

const KEY_PATH: &str = r"Software\AeroPulseWidget";
const VAL_LAYER: &str = "LayerMode";
const VAL_EXPANDED: &str = "Expanded";
const VAL_HAS_POS: &str = "HasPos";
const VAL_POS_X: &str = "PosX";
const VAL_POS_Y: &str = "PosY";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerMode {
    /// Pinned above Desktop wallpaper/icons, strictly underneath all open apps.
    Desktop = 0,
    /// Standard non-topmost window.
    Normal = 1,
    /// Always on top of all other apps.
    TopMost = 2,
}

impl LayerMode {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Normal,
            2 => Self::TopMost,
            _ => Self::Desktop,
        }
    }

    pub fn as_u32(self) -> u32 {
        self as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub layer_mode: LayerMode,
    pub expanded: bool,
    pub pos: Option<(i32, i32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layer_mode: LayerMode::Desktop,
            expanded: true,
            pos: None,
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn read_dword(key: &[u16], name: &str) -> Option<u32> {
    let wname = wide(name);
    let mut val = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(wname.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if status == ERROR_SUCCESS {
        Some(val)
    } else {
        None
    }
}

fn write_dword(key: &[u16], name: &str, value: u32) {
    let wname = wide(name);
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(wname.as_ptr()),
            REG_DWORD.0,
            Some(&value as *const u32 as *const c_void),
            size_of::<u32>() as u32,
        );
    }
}

pub fn load() -> Settings {
    let key = wide(KEY_PATH);
    let layer_mode = read_dword(&key, VAL_LAYER)
        .map(LayerMode::from_u32)
        .unwrap_or(LayerMode::Desktop);
    let expanded = read_dword(&key, VAL_EXPANDED).map(|v| v != 0).unwrap_or(true);
    let pos = if read_dword(&key, VAL_HAS_POS) == Some(1) {
        match (read_dword(&key, VAL_POS_X), read_dword(&key, VAL_POS_Y)) {
            (Some(x), Some(y)) => Some((x as i32, y as i32)),
            _ => None,
        }
    } else {
        None
    };

    Settings {
        layer_mode,
        expanded,
        pos,
    }
}

pub fn save(s: &Settings) {
    let key = wide(KEY_PATH);
    write_dword(&key, VAL_LAYER, s.layer_mode.as_u32());
    write_dword(&key, VAL_EXPANDED, if s.expanded { 1 } else { 0 });
    match s.pos {
        Some((x, y)) => {
            write_dword(&key, VAL_HAS_POS, 1);
            write_dword(&key, VAL_POS_X, x as u32);
            write_dword(&key, VAL_POS_Y, y as u32);
        }
        None => {
            write_dword(&key, VAL_HAS_POS, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_mode_roundtrip() {
        assert_eq!(LayerMode::from_u32(LayerMode::Desktop.as_u32()), LayerMode::Desktop);
        assert_eq!(LayerMode::from_u32(LayerMode::Normal.as_u32()), LayerMode::Normal);
        assert_eq!(LayerMode::from_u32(LayerMode::TopMost.as_u32()), LayerMode::TopMost);
        assert_eq!(LayerMode::from_u32(99), LayerMode::Desktop);
    }

    #[test]
    fn settings_registry_roundtrip() {
        let prev = load();
        let sample = Settings {
            layer_mode: LayerMode::Normal,
            expanded: false,
            pos: Some((-120, 48)),
        };
        save(&sample);
        assert_eq!(load(), sample);
        save(&prev);
        assert_eq!(load(), prev);
    }
}
