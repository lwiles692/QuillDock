//! Win32 RegisterHotKey management with custom hotkey recording and Registry persistence.

use quill_core::hotkey::{HotkeySpec, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT as WIN_MOD_ALT,
    MOD_CONTROL as WIN_MOD_CTRL, MOD_NOREPEAT, MOD_SHIFT as WIN_MOD_SHIFT,
    MOD_WIN as WIN_MOD_WIN,
};

pub const HOTKEY_ID: i32 = 0x5144;
pub const PREF_KEY: &str = "Software\\QuillDock";

pub fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn reg_get_string(value_name: &str) -> Option<String> {
    let key = to_wide_nul(PREF_KEY);
    let val = to_wide_nul(value_name);
    let mut size: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.0 != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize / 2) + 1];
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

pub fn reg_set_string(value_name: &str, data: &str) {
    let key = to_wide_nul(PREF_KEY);
    let val = to_wide_nul(value_name);
    let wide = to_wide_nul(data);
    let byte_len = (wide.len() * std::mem::size_of::<u16>()) as u32;
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            REG_SZ.0,
            Some(wide.as_ptr() as *const _),
            byte_len,
        )
    };
}

pub fn reg_get_u32(value_name: &str) -> Option<u32> {
    let s = reg_get_string(value_name)?;
    s.parse().ok()
}

pub fn reg_set_u32(value_name: &str, value: u32) {
    reg_set_string(value_name, &value.to_string());
}

fn to_win_mods(mods: u32) -> HOT_KEY_MODIFIERS {
    let mut out = MOD_NOREPEAT;
    if mods & MOD_CTRL != 0 {
        out |= WIN_MOD_CTRL;
    }
    if mods & MOD_SHIFT != 0 {
        out |= WIN_MOD_SHIFT;
    }
    if mods & MOD_ALT != 0 {
        out |= WIN_MOD_ALT;
    }
    if mods & MOD_META != 0 {
        out |= WIN_MOD_WIN;
    }
    out
}

pub struct HotkeyManager {
    pub current: Option<HotkeySpec>,
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self { current: None }
    }

    pub fn label(&self) -> String {
        self.current
            .map(|s| s.format(false))
            .unwrap_or_else(|| "设置快捷键".to_string())
    }

    pub fn start(&mut self, hwnd: HWND) {
        if let Some(saved) = reg_get_string("Hotkey").and_then(|s| HotkeySpec::from_storage_string(&s)) {
            if self.register(hwnd, saved, false) {
                return;
            }
        }
        // Migrate legacy v1 REG_DWORD `Shortcut` index (A8).
        let mut legacy_idx: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let key = to_wide_nul(PREF_KEY);
        let val = to_wide_nul("Shortcut");
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(val.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut legacy_idx as *mut _ as *mut _),
                Some(&mut size),
            )
        };
        if status.0 == 0 {
            let defaults = HotkeySpec::defaults();
            if let Some(&spec) = defaults.get(legacy_idx as usize) {
                if self.register(hwnd, spec, true) {
                    return;
                }
            }
        }
        for preset in HotkeySpec::defaults() {
            if self.register(hwnd, preset, false) {
                break;
            }
        }
    }

    pub fn register(&mut self, hwnd: HWND, spec: HotkeySpec, persist: bool) -> bool {
        if !spec.is_valid() {
            return false;
        }
        if self.current == Some(spec) {
            return true;
        }
        let had_old = self.current.take();
        if had_old.is_some() {
            let _ = unsafe { UnregisterHotKey(hwnd, HOTKEY_ID) };
        }
        let ok = unsafe { RegisterHotKey(hwnd, HOTKEY_ID, to_win_mods(spec.modifiers), spec.key_code) }
            .is_ok();
        if ok {
            self.current = Some(spec);
            if persist {
                reg_set_string("Hotkey", &spec.to_storage_string());
            }
            true
        } else {
            // Restore previous hotkey if new binding conflicted.
            if let Some(old) = had_old {
                if unsafe { RegisterHotKey(hwnd, HOTKEY_ID, to_win_mods(old.modifiers), old.key_code) }
                    .is_ok()
                {
                    self.current = Some(old);
                }
            }
            false
        }
    }

    pub fn unregister(&mut self, hwnd: HWND) {
        if self.current.take().is_some() {
            let _ = unsafe { UnregisterHotKey(hwnd, HOTKEY_ID) };
        }
    }
}
