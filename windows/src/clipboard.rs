//! Pure-text CF_UNICODETEXT clipboard helpers with OpenClipboard retry backoff
//! and RAII CloseClipboard guard so early returns never leak the clipboard lock (B5).

use std::ptr;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

const CF_UNICODETEXT: u32 = 13;
const RETRY_ATTEMPTS: usize = 10;
const RETRY_DELAY_MS: u64 = 10;

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn open_clipboard_retry(hwnd: HWND) -> Option<ClipboardGuard> {
    for attempt in 0..RETRY_ATTEMPTS {
        if unsafe { OpenClipboard(hwnd) }.is_ok() {
            return Some(ClipboardGuard);
        }
        if attempt + 1 < RETRY_ATTEMPTS {
            thread::sleep(Duration::from_millis(RETRY_DELAY_MS));
        }
    }
    None
}

pub fn set_text(hwnd: HWND, text: &str) -> bool {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let byte_len = units.len() * std::mem::size_of::<u16>();

    let hmem: HGLOBAL = match unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) } {
        Ok(h) => h,
        Err(_) => return false,
    };
    let locked = unsafe { GlobalLock(hmem) } as *mut u16;
    if locked.is_null() {
        let _ = unsafe { GlobalFree(hmem) };
        return false;
    }
    unsafe {
        ptr::copy_nonoverlapping(units.as_ptr(), locked, units.len());
        let _ = GlobalUnlock(hmem);
    }

    let Some(_guard) = open_clipboard_retry(hwnd) else {
        let _ = unsafe { GlobalFree(hmem) };
        return false;
    };

    let ok = unsafe {
        if EmptyClipboard().is_ok() {
            SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_ok()
        } else {
            false
        }
    };
    if !ok {
        let _ = unsafe { GlobalFree(hmem) };
    }
    ok
}

pub fn get_text(hwnd: HWND) -> Option<String> {
    let _guard = open_clipboard_retry(hwnd)?;
    unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let hmem = HGLOBAL(handle.0);
        let max_bytes = GlobalSize(hmem);
        let max_units = max_bytes / std::mem::size_of::<u16>();
        let ptr = GlobalLock(hmem) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while len < max_units && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        let _ = GlobalUnlock(hmem);
        Some(text)
    }
}
