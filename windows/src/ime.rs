//! IMM32 composition & candidate-window cursor tracking for Windows IMEs (including emoji).

use quill_core::Editor;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow,
    ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR,
};

/// Positions both the IME composition box and candidate window right below the primary caret.
pub fn update_ime_position(hwnd: HWND, caret_x: i32, caret_y: i32, line_height: i32) {
    let himc = unsafe { ImmGetContext(hwnd) };
    if himc.0.is_null() {
        return;
    }
    let comp = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT {
            x: caret_x.max(0),
            y: caret_y.max(0),
        },
        rcArea: RECT::default(),
    };
    let cand = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: POINT {
            x: caret_x.max(0),
            y: (caret_y + line_height).max(0),
        },
        rcArea: RECT {
            left: caret_x.max(0),
            top: caret_y.max(0),
            right: (caret_x + 2).max(2),
            bottom: (caret_y + line_height).max(line_height),
        },
    };
    unsafe {
        let _ = ImmSetCompositionWindow(himc, &comp);
        let _ = ImmSetCandidateWindow(himc, &cand);
        let _ = ImmReleaseContext(hwnd, himc);
    }
}

/// Handles `WM_IME_COMPOSITION` using `quill-core`'s multi-cursor IME overlay.
pub fn handle_imm_composition(hwnd: HWND, lparam: isize, editor: &mut Editor) -> bool {
    let flags = lparam as u32;
    let himc = unsafe { ImmGetContext(hwnd) };
    if himc.0.is_null() {
        return false;
    }
    let mut handled = false;
    if flags & GCS_RESULTSTR.0 != 0 {
        let byte_len = unsafe { ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0) };
        if byte_len > 0 {
            let mut buf = vec![0u16; (byte_len as usize / 2) + 1];
            unsafe {
                ImmGetCompositionStringW(
                    himc,
                    GCS_RESULTSTR,
                    Some(buf.as_mut_ptr() as *mut _),
                    byte_len as u32,
                );
            }
            let text = String::from_utf16_lossy(&buf[..(byte_len as usize / 2)]);
            editor.ime_commit(&text);
            handled = true;
        }
    } else if flags & (GCS_COMPSTR.0 | GCS_CURSORPOS.0) != 0 {
        let byte_len = unsafe { ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0) };
        if byte_len >= 0 {
            let mut buf = vec![0u16; (byte_len as usize / 2) + 1];
            if byte_len > 0 {
                unsafe {
                    ImmGetCompositionStringW(
                        himc,
                        GCS_COMPSTR,
                        Some(buf.as_mut_ptr() as *mut _),
                        byte_len as u32,
                    );
                }
            }
            let slice = &buf[..(byte_len as usize / 2)];
            let cursor_pos = {
                let raw = unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0) };
                if raw >= 0 {
                    (raw as usize).min(slice.len())
                } else {
                    slice.len()
                }
            };
            editor.ime_set_marked_utf16(slice, cursor_pos, 0);
            handled = true;
        }
    }
    unsafe {
        let _ = ImmReleaseContext(hwnd, himc);
    }
    handled
}
