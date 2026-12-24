//! Main Win32 window, tray icon, dark titlebar, active-monitor summon, bottom bar,
//! Find/Replace overlay integration, and message dispatch.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use quill_core::hotkey::HotkeySpec;
use quill_core::json_tool::{JsonErrorKind, JsonOp};
use quill_core::sql_tool::SqlOp;
use quill_core::update::{summarize_release_notes, ReleaseInfo};
use quill_core::{
    Command, Editor, JsonActionResult, LanguageMode, Selection, SelectionSet, SqlActionResult,
    ThemePalette,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetDC, GetMonitorInfoW, GetStockObject, InvalidateRect, MonitorFromPoint, ReleaseDC,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, DEFAULT_CHARSET,
    DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_MEDIUM, HFONT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, NULL_PEN, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::{SetScrollInfo, DRAWITEMSTRUCT};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallWindowProcW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GetClientRect, GetCursorPos, GetDlgCtrlID, GetForegroundWindow, GetParent,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible, KillTimer,
    LoadCursorW, LoadIconW, MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TrackPopupMenu, BS_OWNERDRAW, CREATESTRUCTW, ES_AUTOHSCROLL,
    GWLP_USERDATA, GWLP_WNDPROC, HICON, IDC_ARROW, IDNO, IDYES, MB_ICONINFORMATION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MB_YESNOCANCEL, MF_CHECKED, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MINMAXINFO, MSG, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP,
    SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE,
    SIZE_MINIMIZED, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_STYLE, WM_APP, WM_CHAR, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_COPY, WM_CREATE, WM_CUT, WM_DESTROY, WM_DPICHANGED,
    WM_DRAWITEM, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_GETOBJECT, WM_GETTEXT, WM_GETTEXTLENGTH,
    WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NULL, WM_PAINT, WM_PASTE, WM_RBUTTONUP, WM_SETFOCUS, WM_SETTEXT, WM_SETTINGCHANGE, WM_SIZE,
    WM_SYSCHAR, WM_SYSKEYDOWN, WM_TIMER, WM_UNDO, WM_VSCROLL, WNDCLASSW, WNDPROC, WS_BORDER,
    WS_CHILD, WS_CLIPCHILDREN, WS_DISABLED, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    WS_VSCROLL,
};

use crate::accessibility_uia;
use crate::clipboard;
use crate::editor_view::EditorRenderer;
use crate::find_bar::FindBarState;
use crate::hotkey::{reg_get_u32, reg_set_u32, to_wide_nul, HotkeyManager, HOTKEY_ID};
use crate::ime::{handle_imm_composition, update_ime_position};
use crate::updater::{
    self, CheckOutcome, DownloadOutcome, DownloadProgress, UPDATE_CHECK_DONE_MSG,
    UPDATE_DOWNLOAD_DONE_MSG, UPDATE_DOWNLOAD_PROGRESS_MSG,
};

const ID_COPY: isize = 11;
const ID_SHORTCUT: isize = 12;
const ID_LANGUAGE: isize = 13;
const ID_FIND_QUERY: isize = 14;
const ID_FIND_REPLACE: isize = 15;
const ID_FIND_PREV: isize = 16;
const ID_FIND_NEXT: isize = 17;
const ID_FIND_REP_ONE: isize = 18;
const ID_FIND_REP_ALL: isize = 19;
const ID_FIND_CLOSE: isize = 22;
const ID_FIND_CASE: isize = 23;
const ID_FIND_WORD: isize = 24;
const ID_FIND_REGEX: isize = 25;
const ID_TOGGLE: usize = 20;
const ID_QUIT: usize = 21;
const ID_UPDATE_OPEN_AVAILABLE: usize = 26;
const ID_UPDATE_CHECK: usize = 27;
const ID_UPDATE_CANCEL_DOWNLOAD: usize = 28;
const ID_UPDATE_AUTO_TOGGLE: usize = 29;
const ID_CTX_CUT: usize = 30;
const ID_CTX_COPY: usize = 31;
const ID_CTX_PASTE: usize = 32;
const ID_CTX_SELECT_ALL: usize = 33;
const ID_UPDATE_PILL: isize = 34;
const EN_CHANGE_CODE: u32 = 0x0300;
const ID_PREF_BASE: usize = 50;
const ID_JSON_BASE: usize = 100;
const ID_SQL_BASE: usize = 110;
const TRAY_EVENT: u32 = WM_APP + 5;
pub const REOPEN_MSG: u32 = WM_APP + 6;
const ASYNC_HIGHLIGHT_READY_MSG: u32 = WM_APP + 10;
const TIMER_CARET: usize = 1;
const TIMER_DRAFT: usize = 2;
const TIMER_STATUS: usize = 4;
const TIMER_AUTO_UPDATE: usize = 5;

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

fn key_down(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}

fn draft_file_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("QuillDock").join("session.draft"))
}

fn detect_dark_theme() -> bool {
    let mut light: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let key = to_wide_nul("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = to_wide_nul("AppsUseLightTheme");
    let _ = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut _ as *mut _),
            Some(&mut size),
        )
    };
    light == 0
}

fn json_error_text(kind: JsonErrorKind) -> &'static str {
    match kind {
        JsonErrorKind::OutputTooLarge => "输出过大",
        JsonErrorKind::ExpectedDigit => "需要数字",
        JsonErrorKind::LeadingZero => "多余的前导零",
        JsonErrorKind::ExpectedStringKey => "键名需要双引号",
        JsonErrorKind::ControlCharInString => "字符串中有控制字符",
        JsonErrorKind::InvalidUnicodeEscape => "无效的 Unicode 转义",
        JsonErrorKind::InvalidEscape => "无效的转义",
        JsonErrorKind::UnterminatedString => "缺少结束引号",
        JsonErrorKind::MaxDepthExceeded => "嵌套超出 512 层",
        JsonErrorKind::ExpectedColon => "缺少冒号",
        JsonErrorKind::ExpectedCommaOrBrace => "需要逗号或 }",
        JsonErrorKind::ExpectedCommaOrBracket => "需要逗号或 ]",
        JsonErrorKind::TrailingComma => "多余的尾逗号",
        JsonErrorKind::ExpectedValue => "需要 JSON 值",
        JsonErrorKind::InvalidLiteral => "无效的 JSON 值",
        JsonErrorKind::TrailingContent => "值后有多余内容",
        JsonErrorKind::None => "语法错误",
    }
}

pub struct AppState {
    pub frame: HWND,
    pub editor_hwnd: HWND,
    pub copy_btn: HWND,
    pub shortcut_btn: HWND,
    pub language_btn: HWND,
    pub update_btn: HWND,
    pub editor: Editor,
    pub renderer: EditorRenderer,
    pub hotkeys: HotkeyManager,
    pub find_bar: FindBarState,
    pub find_query_edit: HWND,
    pub find_replace_edit: HWND,
    pub find_case_btn: HWND,
    pub find_word_btn: HWND,
    pub find_regex_btn: HWND,
    pub find_prev_btn: HWND,
    pub find_next_btn: HWND,
    pub find_rep_one_btn: HWND,
    pub find_rep_all_btn: HWND,
    pub find_close_btn: HWND,
    pub tray: NOTIFYICONDATAW,
    pub tray_created_msg: u32,
    pub ui_font: HFONT,
    pub dpi: u32,
    pub dark: bool,
    pub status_text: String,
    pub status_is_error: bool,
    pub dragging: bool,
    pub composing: bool,
    pub caret_timer_active: bool,
    pub draft_timer_active: bool,
    pub pending_high_surrogate: Option<u16>,
    pub available_update: Option<ReleaseInfo>,
    pub update_checking: bool,
    pub update_downloading: bool,
    pub update_cancel: Option<Arc<AtomicBool>>,
    pub update_check_slot: Arc<Mutex<Option<(bool, CheckOutcome)>>>,
    pub update_progress_slot: Arc<Mutex<Option<DownloadProgress>>>,
    pub update_done_slot: Arc<Mutex<Option<DownloadOutcome>>>,
}

impl AppState {
    fn unit(&self, px: i32) -> i32 {
        (px * self.dpi as i32 + 48) / 96
    }

    fn update_theme(&mut self) {
        self.dark = detect_dark_theme();
        self.renderer.dark = self.dark;
        self.renderer.invalidate_theme_or_fonts(self.editor.line_count());
        let dark_flag = self.dark as i32;
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.frame,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_flag as *const _ as *const _,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = InvalidateRect(self.frame, None, true);
            let _ = InvalidateRect(self.editor_hwnd, None, false);
        }
    }

    fn rebuild_ui_font(&mut self) {
        unsafe {
            if !self.ui_font.0.is_null() {
                let _ = DeleteObject(self.ui_font);
            }
            let face = to_wide_nul("Microsoft YaHei UI");
            self.ui_font = CreateFontW(
                -self.unit(13),
                0,
                0,
                0,
                FW_MEDIUM.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                0,
                0,
                CLEARTYPE_QUALITY.0 as u32,
                0,
                PCWSTR(face.as_ptr()),
            );
        }
    }

    fn layout(&self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.frame, &mut r);
            if r.right <= 0 || r.bottom <= 0 {
                return;
            }
            let bar_h = self.unit(54);
            let find_h = if self.find_bar.open {
                if self.find_bar.show_replace { self.unit(68) } else { self.unit(36) }
            } else {
                0
            };
            let _ = MoveWindow(self.editor_hwnd, 0, find_h, r.right, (r.bottom - bar_h - find_h).max(1), true);
            let vis = if self.find_bar.open { SW_SHOW } else { SW_HIDE };
            let rep_vis = if self.find_bar.open && self.find_bar.show_replace { SW_SHOW } else { SW_HIDE };
            let _ = ShowWindow(self.find_query_edit, vis);
            let _ = ShowWindow(self.find_case_btn, vis);
            let _ = ShowWindow(self.find_word_btn, vis);
            let _ = ShowWindow(self.find_regex_btn, vis);
            let _ = ShowWindow(self.find_prev_btn, vis);
            let _ = ShowWindow(self.find_next_btn, vis);
            let _ = ShowWindow(self.find_close_btn, vis);
            let _ = ShowWindow(self.find_replace_edit, rep_vis);
            let _ = ShowWindow(self.find_rep_one_btn, rep_vis);
            let _ = ShowWindow(self.find_rep_all_btn, rep_vis);
            if self.find_bar.open {
                let pad = self.unit(8);
                let opt_w = self.unit(32);
                let word_w = self.unit(38);
                let btn_w = self.unit(28);
                let close_w = self.unit(28);
                let fixed_w = opt_w * 2 + word_w + btn_w * 2 + close_w + self.unit(22);
                let q_w = (r.right - pad * 2 - fixed_w).max(self.unit(100));
                let _ = MoveWindow(self.find_query_edit, pad, self.unit(6), q_w, self.unit(24), true);
                let mut x = pad + q_w + self.unit(4);
                let _ = MoveWindow(self.find_case_btn, x, self.unit(6), opt_w, self.unit(24), true);
                x += opt_w + self.unit(2);
                let _ = MoveWindow(self.find_word_btn, x, self.unit(6), word_w, self.unit(24), true);
                x += word_w + self.unit(2);
                let _ = MoveWindow(self.find_regex_btn, x, self.unit(6), opt_w, self.unit(24), true);
                x += opt_w + self.unit(6);
                let _ = MoveWindow(self.find_prev_btn, x, self.unit(6), btn_w, self.unit(24), true);
                x += btn_w + self.unit(2);
                let _ = MoveWindow(self.find_next_btn, x, self.unit(6), btn_w, self.unit(24), true);
                x += btn_w + self.unit(4);
                let _ = MoveWindow(self.find_close_btn, x, self.unit(6), close_w, self.unit(24), true);
                if self.find_bar.show_replace {
                    let rw = (r.right - pad * 2 - self.unit(104)).max(self.unit(120));
                    let _ = MoveWindow(self.find_replace_edit, pad, self.unit(36), rw, self.unit(24), true);
                    let _ = MoveWindow(self.find_rep_one_btn, pad + rw + self.unit(4), self.unit(36), self.unit(48), self.unit(24), true);
                    let _ = MoveWindow(self.find_rep_all_btn, pad + rw + self.unit(56), self.unit(36), self.unit(48), self.unit(24), true);
                }
            }
            let compact = r.right < self.unit(520);
            let copy_w = if compact { self.unit(108) } else { self.unit(188) };
            let copy_x = r.right - self.unit(14) - copy_w;
            let btn_y = r.bottom - self.unit(43);
            let btn_h = self.unit(32);
            let _ = MoveWindow(
                self.copy_btn,
                copy_x,
                btn_y,
                copy_w,
                btn_h,
                true,
            );
            let _ = MoveWindow(self.shortcut_btn, self.unit(14), btn_y, self.unit(168), btn_h, true);
            let lang_x = self.unit(188);
            let lang_w = if compact { self.unit(88) } else { self.unit(120) };
            let _ = MoveWindow(
                self.language_btn,
                lang_x,
                btn_y,
                lang_w,
                btn_h,
                true,
            );
            let pill_x = lang_x + lang_w + self.unit(8);
            let pill_max_w = copy_x - self.unit(8) - pill_x;
            if let Some(ref rel) = self.available_update {
                if !self.update_downloading && pill_max_w >= self.unit(108) {
                    let label = if pill_max_w >= self.unit(148) {
                        format!("发现新版本 v{}", rel.version)
                    } else {
                        format!("新版本 v{}", rel.version)
                    };
                    let lbl = to_wide_nul(&label);
                    let _ = SetWindowTextW(self.update_btn, PCWSTR(lbl.as_ptr()));
                    let _ = MoveWindow(self.update_btn, pill_x, btn_y, pill_max_w, btn_h, true);
                    let _ = ShowWindow(self.update_btn, SW_SHOW);
                    let _ = InvalidateRect(self.update_btn, None, true);
                } else {
                    let _ = ShowWindow(self.update_btn, SW_HIDE);
                }
            } else {
                let _ = ShowWindow(self.update_btn, SW_HIDE);
            }
            let _ = InvalidateRect(self.frame, None, true);
        }
        // R4: refresh scrollbar range/page immediately after resize or find-bar toggle.
        self.sync_scrollbar();
    }

    fn sync_scrollbar(&self) {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetClientRect(self.editor_hwnd, &mut rect);
            let page = (rect.bottom - rect.top).max(1);
            let total = (self.renderer.total_height() + self.renderer.inset_y * 2.0).ceil() as i32;
            let si = SCROLLINFO {
                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                nMin: 0,
                nMax: total.max(page),
                nPage: page as u32,
                nPos: self.renderer.scroll_y.round().max(0.0) as i32,
                nTrackPos: 0,
            };
            SetScrollInfo(self.editor_hwnd, SB_VERT, &si, true);
        }
    }

    fn primary_line_col_u16(&self) -> (usize, u32) {
        let p = self.editor.selections.primary_sel();
        let line = self.editor.buffer.byte_to_line(p.head);
        let ls = self.editor.buffer.line_start_byte(line);
        let col_u16 = self
            .editor
            .buffer
            .byte_to_utf16(p.head)
            .saturating_sub(self.editor.buffer.byte_to_utf16(ls)) as u32;
        (line, col_u16)
    }

    fn sync_ime_anchor(&self) {
        let (line, col_u16) = self.primary_line_col_u16();
        let (cx, cy) = self.renderer.caret_pos_in_line(line, col_u16);
        let x = (self.renderer.inset_x + cx).round() as i32;
        let y = (self.renderer.line_top_y(line) + cy).round() as i32;
        update_ime_position(self.editor_hwnd, x, y, self.renderer.line_height.round() as i32);
    }

    fn rerun_find(&mut self, include_query: bool) {
        let q = self.find_bar.query.clone();
        if q.is_empty() {
            self.editor.clear_search();
            self.find_bar.count = 0;
            self.find_bar.active_index = 0;
            self.find_bar.invalid_regex = false;
            self.show_status(String::new(), false, false);
            self.sync_ui_state();
            return;
        }
        let opts = self.find_bar.options();
        let (_, stats) = self.editor.find(&q, opts);
        self.find_bar.count = stats.count;
        self.find_bar.active_index = stats.active_index;
        self.find_bar.invalid_regex = stats.invalid_regex;
        let summary = self.find_bar.summary();
        let msg = if include_query {
            format!("查找「{q}」 {summary}")
        } else {
            format!("查找 {summary}")
        };
        self.show_status(msg, stats.invalid_regex, false);
        self.sync_ui_state();
    }

    fn set_caret_timer_active(&mut self, active: bool) {
        if active {
            if !self.caret_timer_active {
                unsafe { SetTimer(self.frame, TIMER_CARET, 530, None) };
                self.caret_timer_active = true;
            }
        } else if self.caret_timer_active {
            unsafe {
                let _ = KillTimer(self.frame, TIMER_CARET);
            }
            self.caret_timer_active = false;
        }
    }

    fn arm_draft_timer_if_needed(&mut self) {
        if self.editor.is_draft_dirty() && !self.draft_timer_active {
            unsafe { SetTimer(self.frame, TIMER_DRAFT, 850, None) };
            self.draft_timer_active = true;
        }
    }

    fn sync_ui_state(&mut self) {
        self.arm_draft_timer_if_needed();
        unsafe {
            let mut rect = RECT::default();
            let _ = GetClientRect(self.editor_hwnd, &mut rect);
            let view_h = (rect.bottom - rect.top).max(1) as f32;
            let (line, col_u16) = self.primary_line_col_u16();
            self.renderer.ensure_caret_visible(line, col_u16, view_h);
            self.sync_scrollbar();
            let enabled = !self.editor.is_empty();
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(self.copy_btn, enabled);
            let _ = InvalidateRect(self.copy_btn, None, false);
            let _ = InvalidateRect(self.editor_hwnd, None, false);
        }
    }

    fn show_context_menu(&mut self, pt: POINT) {
        unsafe {
            let menu = CreatePopupMenu().unwrap();
            let cut = to_wide_nul("剪切\tCtrl+X");
            let copy = to_wide_nul("复制\tCtrl+C");
            let paste = to_wide_nul("粘贴\tCtrl+V");
            let sel_all = to_wide_nul("全选\tCtrl+A");
            let has_sel = self.editor.selections.ranges.iter().any(|s| !s.is_empty());
            let _ = AppendMenuW(menu, MF_STRING | if has_sel { Default::default() } else { MF_GRAYED }, ID_CTX_CUT, PCWSTR(cut.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING | if has_sel { Default::default() } else { MF_GRAYED }, ID_CTX_COPY, PCWSTR(copy.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, ID_CTX_PASTE, PCWSTR(paste.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, ID_CTX_SELECT_ALL, PCWSTR(sel_all.as_ptr()));
            let cmd = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, 0, self.editor_hwnd, None).0 as usize;
            let _ = DestroyMenu(menu);
            match cmd {
                ID_CTX_CUT => {
                    let (sel, _) = self.editor.cut_selection_text();
                    if !sel.is_empty() { clipboard::set_text(self.frame, &sel); }
                    self.renderer.invalidate_lines(self.editor.line_count());
                    self.sync_ui_state();
                }
                ID_CTX_COPY => {
                    let sel = self.editor.copy_selection_text();
                    if !sel.is_empty() { clipboard::set_text(self.frame, &sel); }
                }
                ID_CTX_PASTE => {
                    if let Some(clip) = clipboard::get_text(self.frame) {
                        self.editor.paste(&clip);
                        self.renderer.invalidate_lines(self.editor.line_count());
                        self.sync_ui_state();
                    }
                }
                ID_CTX_SELECT_ALL => {
                    self.editor.command(Command::SelectAll);
                    self.sync_ui_state();
                }
                _ => {}
            }
        }
    }

    fn show_status(&mut self, msg: String, is_error: bool, auto_hide: bool) {
        self.status_text = msg;
        self.status_is_error = is_error;
        let title = if self.status_text.is_empty() {
            "轻写".to_string()
        } else {
            format!("轻写 · {}", self.status_text)
        };
        let wide = to_wide_nul(&title);
        unsafe {
            let _ = SetWindowTextW(self.frame, PCWSTR(wide.as_ptr()));
            let _ = KillTimer(self.frame, TIMER_STATUS);
            if auto_hide {
                SetTimer(self.frame, TIMER_STATUS, 3000, None);
            }
        }
    }

    fn show_on_active_monitor(&mut self) {
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let work = info.rcWork;
                let mut cur = RECT::default();
                let _ = GetWindowRect(self.frame, &mut cur);
                let w = (cur.right - cur.left).min(work.right - work.left - self.unit(24));
                let h = (cur.bottom - cur.top).min(work.bottom - work.top - self.unit(24));
                let x = work.left + (work.right - work.left - w) / 2;
                let y = work.top + (work.bottom - work.top - h) / 2;
                let _ = SetWindowPos(self.frame, None, x, y, w, h, SWP_NOZORDER);
            }
            let _ = ShowWindow(self.frame, if IsIconic(self.frame).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(self.frame);
            let _ = SetFocus(self.editor_hwnd);
        }
        self.renderer.caret_visible = true;
        self.set_caret_timer_active(true);
    }

    fn hide(&mut self) {
        self.composing = false;
        self.pending_high_surrogate = None;
        self.editor.ime_cancel();
        self.set_caret_timer_active(false);
        if self.draft_timer_active {
            unsafe {
                let _ = KillTimer(self.frame, TIMER_DRAFT);
            }
            self.draft_timer_active = false;
        }
        if self.editor.is_draft_dirty() {
            self.editor.tick_draft(0);
        }
        let mut cur = RECT::default();
        unsafe {
            if GetWindowRect(self.frame, &mut cur).is_ok() {
                reg_set_u32("WindowW", (cur.right - cur.left).max(420) as u32);
                reg_set_u32("WindowH", (cur.bottom - cur.top).max(240) as u32);
            }
            let _ = ShowWindow(self.frame, SW_HIDE);
        }
    }

    fn toggle(&mut self) {
        unsafe {
            if IsWindowVisible(self.frame).as_bool() && GetForegroundWindow() == self.frame {
                self.hide();
            } else {
                self.show_on_active_monitor();
            }
        }
    }

    fn copy_all_and_hide(&mut self) {
        if self.composing || self.editor.is_empty() {
            return;
        }
        let text = self.editor.export_all(true);
        if clipboard::set_text(self.frame, &text) {
            self.hide();
        } else {
            let msg = to_wide_nul("未能完整复制，请稍后重试。");
            let cap = to_wide_nul("轻写");
            unsafe {
                MessageBoxW(self.frame, PCWSTR(msg.as_ptr()), PCWSTR(cap.as_ptr()), MB_OK | MB_ICONINFORMATION);
            }
        }
    }

    fn run_json(&mut self, op: JsonOp) {
        let (_, outcome) = self.editor.run_json(op);
        self.renderer.invalidate_lines(self.editor.line_count());
        self.sync_ui_state();
        match outcome {
            JsonActionResult::Valid { is_selection } => {
                let scope = if is_selection { "选区" } else { "全文" };
                self.show_status(format!("{scope} JSON 校验通过"), false, true);
            }
            JsonActionResult::AlreadyFormatted { is_selection, pretty }
            | JsonActionResult::Applied { is_selection, pretty } => {
                let scope = if is_selection { "选区" } else { "全文" };
                let act = if pretty { "格式化" } else { "压缩" };
                self.show_status(format!("{scope} JSON 已{act}"), false, true);
            }
            JsonActionResult::Error { is_selection, error } => {
                let scope = if is_selection { "选区" } else { "全文" };
                self.show_status(
                    format!("{scope}第 {} 行，第 {} 列 · {}", error.line, error.column, json_error_text(error.kind)),
                    true,
                    false,
                );
            }
        }
    }

    fn run_sql(&mut self, op: SqlOp) {
        let (_, outcome) = self.editor.run_sql(op);
        self.renderer.invalidate_lines(self.editor.line_count());
        self.sync_ui_state();
        match outcome {
            SqlActionResult::Applied { is_selection, pretty }
            | SqlActionResult::AlreadyFormatted { is_selection, pretty } => {
                let scope = if is_selection { "选区" } else { "全文" };
                let act = if pretty { "格式化" } else { "压缩" };
                self.show_status(format!("{scope} SQL 已{act}"), false, true);
            }
            SqlActionResult::TooLarge { .. } => {
                self.show_status("SQL 输出过大".to_string(), true, false);
            }
            SqlActionResult::Empty { .. } => {
                self.show_status("无 SQL 内容可格式化".to_string(), false, true);
            }
        }
    }

    fn run_smart_format(&mut self, pretty: bool) {
        if self.editor.should_format_as_sql() {
            self.run_sql(if pretty { SqlOp::Pretty } else { SqlOp::Compact });
        } else {
            self.run_json(if pretty { JsonOp::Pretty } else { JsonOp::Compact });
        }
    }

    fn init_tray(&mut self) {
        let mut tip = [0u16; 128];
        for (dst, src) in tip.iter_mut().zip("轻写".encode_utf16()) {
            *dst = src;
        }
        self.tray = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.frame,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_EVENT,
            hIcon: unsafe { LoadIconW(GetModuleHandleW(None).unwrap_or_default(), PCWSTR(std::ptr::without_provenance::<u16>(1))).unwrap_or(HICON::default()) },
            szTip: tip,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.tray);
        }
        self.update_tray_tooltip();
    }

    fn update_tray_tooltip(&mut self) {
        let text = if self.update_downloading {
            "轻写 · 正在下载更新…".to_string()
        } else if let Some(ref rel) = self.available_update {
            format!("轻写 · 发现新版本 v{}", rel.version)
        } else {
            "轻写".to_string()
        };
        let mut tip = [0u16; 128];
        for (dst, src) in tip.iter_mut().take(127).zip(text.encode_utf16()) {
            *dst = src;
        }
        self.tray.uFlags = NIF_TIP;
        self.tray.szTip = tip;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.tray);
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        if self.update_downloading || self.update_checking {
            if manual && self.update_checking {
                self.show_status("正在检查更新…".to_string(), false, true);
            }
            return;
        }
        self.update_checking = true;
        if manual {
            self.show_status("正在检查更新…".to_string(), false, false);
        }
        updater::spawn_check(
            self.frame.0 as isize,
            manual,
            Arc::clone(&self.update_check_slot),
        );
    }

    fn prompt_update_dialog(&mut self, release: &ReleaseInfo) {
        let summary = summarize_release_notes(&release.notes, 480);
        let body = if summary.is_empty() {
            "（此版本未填写更新说明）".to_string()
        } else {
            summary
        };
        let size_note = if release.asset_size > 0 {
            format!("（约 {:.1} MB）", release.asset_size as f64 / (1024.0 * 1024.0))
        } else {
            String::new()
        };
        let can_download = release.asset_url.is_some() && release.checksums_url.is_some();
        let hint = if can_download {
            "点击「是」在应用内下载并校验 SHA-256；\n点击「否」打开 GitHub 发布页；\n点击「取消」稍后再说。"
        } else {
            "当前版本缺少安装包或校验文件。\n点击「是」或「否」打开 GitHub 发布页；\n点击「取消」稍后再说。"
        };
        let text = format!(
            "发现轻写新版本 v{}{size_note}\n当前版本：v{}\n\n更新内容：\n{body}\n\n{hint}",
            release.version,
            updater::CURRENT_VERSION
        );
        let msg = to_wide_nul(&text);
        let cap = to_wide_nul("软件更新");
        let choice = unsafe {
            let _ = SetForegroundWindow(self.frame);
            MessageBoxW(
                self.frame,
                PCWSTR(msg.as_ptr()),
                PCWSTR(cap.as_ptr()),
                MB_YESNOCANCEL | MB_ICONINFORMATION,
            )
        };
        if choice == IDYES {
            if can_download {
                self.start_update_download(release.clone());
            } else {
                updater::open_url(&release.html_url);
            }
        } else if choice == IDNO {
            updater::open_url(&release.html_url);
        }
    }

    fn start_update_download(&mut self, release: ReleaseInfo) {
        if self.update_downloading {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(Arc::clone(&cancel));
        self.update_downloading = true;
        self.update_tray_tooltip();
        self.layout();
        self.show_status(format!("正在准备下载 v{}…", release.version), false, false);
        updater::spawn_download_and_verify(
            self.frame.0 as isize,
            release,
            cancel,
            Arc::clone(&self.update_progress_slot),
            Arc::clone(&self.update_done_slot),
        );
    }

    fn handle_update_check_done(&mut self) {
        self.update_checking = false;
        let payload = self
            .update_check_slot
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some((manual, outcome)) = payload else {
            return;
        };
        match outcome {
            CheckOutcome::Available(release) => {
                self.available_update = Some(release.clone());
                self.update_tray_tooltip();
                self.layout();
                if manual {
                    self.show_status(String::new(), false, false);
                    self.prompt_update_dialog(&release);
                }
            }
            CheckOutcome::UpToDate => {
                self.available_update = None;
                self.update_tray_tooltip();
                self.layout();
                if manual {
                    self.show_status(String::new(), false, false);
                    let msg = to_wide_nul(&format!(
                        "轻写 v{} 已是最新正式版本。",
                        updater::CURRENT_VERSION
                    ));
                    let cap = to_wide_nul("检查更新");
                    unsafe {
                        MessageBoxW(
                            self.frame,
                            PCWSTR(msg.as_ptr()),
                            PCWSTR(cap.as_ptr()),
                            MB_OK | MB_ICONINFORMATION,
                        );
                    }
                }
            }
            CheckOutcome::Error(err) => {
                if manual {
                    self.show_status(String::new(), false, false);
                    let msg = to_wide_nul(&format!("{err}\n\n是否打开 GitHub 发布页手动查看？"));
                    let cap = to_wide_nul("检查更新失败");
                    let choice = unsafe {
                        MessageBoxW(
                            self.frame,
                            PCWSTR(msg.as_ptr()),
                            PCWSTR(cap.as_ptr()),
                            MB_YESNO | MB_ICONWARNING,
                        )
                    };
                    if choice == IDYES {
                        updater::open_url(updater::releases_page_url());
                    }
                }
            }
        }
    }

    fn handle_update_download_progress(&mut self) {
        let progress = self
            .update_progress_slot
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some(progress) = progress else {
            return;
        };
        let ver = self
            .available_update
            .as_ref()
            .map(|r| r.version.as_str())
            .unwrap_or("");
        if progress.verifying {
            self.show_status("正在校验安装包 SHA-256…".to_string(), false, false);
        } else if let Some(total) = progress.total.filter(|&t| t > 0) {
            let pct = ((progress.downloaded as f64 / total as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u32;
            self.show_status(format!("正在下载 v{ver}（{pct}%）…"), false, false);
        } else {
            let mb = progress.downloaded as f64 / (1024.0 * 1024.0);
            self.show_status(format!("正在下载 v{ver}（{mb:.1} MB）…"), false, false);
        }
    }

    fn handle_update_download_done(&mut self) {
        self.update_downloading = false;
        self.update_cancel = None;
        self.update_tray_tooltip();
        let outcome = self
            .update_done_slot
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some(outcome) = outcome else {
            self.layout();
            return;
        };
        match outcome {
            DownloadOutcome::Cancelled => {
                self.layout();
                self.show_status("已取消下载更新".to_string(), false, true);
            }
            DownloadOutcome::Error {
                message,
                release_url,
            } => {
                self.layout();
                self.show_status(String::new(), false, false);
                let msg = to_wide_nul(&format!("{message}\n\n是否打开 GitHub 发布页手动下载？"));
                let cap = to_wide_nul("更新下载失败");
                let choice = unsafe {
                    MessageBoxW(
                        self.frame,
                        PCWSTR(msg.as_ptr()),
                        PCWSTR(cap.as_ptr()),
                        MB_YESNO | MB_ICONWARNING,
                    )
                };
                if choice == IDYES {
                    updater::open_url(&release_url);
                }
            }
            DownloadOutcome::Verified {
                path,
                version,
                is_installer,
            } => {
                self.available_update = None;
                self.update_tray_tooltip();
                self.layout();
                self.show_status(String::new(), false, false);
                if is_installer {
                    let draft_warn = if !self.editor.is_empty() {
                        "\n\n注意：当前窗口中仍有未复制的文本，退出后将被清空，请确认已备份。"
                    } else {
                        ""
                    };
                    let text = format!(
                        "轻写 v{version} 安装包已下载并通过 SHA-256 校验。\n是否现在启动安装程序并退出当前轻写？{draft_warn}"
                    );
                    let msg = to_wide_nul(&text);
                    let cap = to_wide_nul("安装更新");
                    let choice = unsafe {
                        MessageBoxW(
                            self.frame,
                            PCWSTR(msg.as_ptr()),
                            PCWSTR(cap.as_ptr()),
                            MB_YESNO | MB_ICONINFORMATION,
                        )
                    };
                    if choice == IDYES {
                        if updater::launch_installer(&path) {
                            self.editor.clean_exit();
                            unsafe {
                                let _ = DestroyWindow(self.frame);
                            }
                        } else {
                            updater::reveal_in_explorer(&path);
                        }
                    } else {
                        updater::reveal_in_explorer(&path);
                    }
                } else {
                    updater::reveal_in_explorer(&path);
                    let msg = to_wide_nul(&format!(
                        "轻写 v{version} 便携版已下载并通过 SHA-256 校验，已在资源管理器中定位文件。退出当前版本后替换即可使用。"
                    ));
                    let cap = to_wide_nul("下载完成");
                    unsafe {
                        MessageBoxW(
                            self.frame,
                            PCWSTR(msg.as_ptr()),
                            PCWSTR(cap.as_ptr()),
                            MB_OK | MB_ICONINFORMATION,
                        );
                    }
                }
            }
        }
    }

    fn show_shortcut_menu(&mut self, from_tray: bool) {
        unsafe {
            let menu = CreatePopupMenu().unwrap();
            if from_tray {
                let t = to_wide_nul("打开轻写");
                let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE, PCWSTR(t.as_ptr()));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let hdr = to_wide_nul("全局呼出快捷键");
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(hdr.as_ptr()));
            for (i, spec) in HotkeySpec::defaults().iter().enumerate() {
                let name = to_wide_nul(&spec.format(false));
                let flags = MF_STRING | if self.hotkeys.current == Some(*spec) { MF_CHECKED } else { Default::default() };
                let _ = AppendMenuW(menu, flags, ID_PREF_BASE + i, PCWSTR(name.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            if let Some(ref rel) = self.available_update {
                let avail = to_wide_nul(&format!("发现新版本 v{}…", rel.version));
                let _ = AppendMenuW(menu, MF_STRING, ID_UPDATE_OPEN_AVAILABLE, PCWSTR(avail.as_ptr()));
            }
            if self.update_downloading {
                let cancel = to_wide_nul("取消下载更新");
                let _ = AppendMenuW(menu, MF_STRING, ID_UPDATE_CANCEL_DOWNLOAD, PCWSTR(cancel.as_ptr()));
            } else if self.update_checking {
                let checking = to_wide_nul("正在检查更新…");
                let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, ID_UPDATE_CHECK, PCWSTR(checking.as_ptr()));
            } else {
                let check = to_wide_nul("检查更新…");
                let _ = AppendMenuW(menu, MF_STRING, ID_UPDATE_CHECK, PCWSTR(check.as_ptr()));
            }
            let auto_lbl = to_wide_nul("启动时自动检查更新");
            let auto_flags = MF_STRING | if updater::auto_check_enabled() { MF_CHECKED } else { Default::default() };
            let _ = AppendMenuW(menu, auto_flags, ID_UPDATE_AUTO_TOGGLE, PCWSTR(auto_lbl.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let quit = to_wide_nul("退出轻写");
            let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, PCWSTR(quit.as_ptr()));

            let mut pt = POINT::default();
            if from_tray {
                let _ = GetCursorPos(&mut pt);
            } else {
                let mut r = RECT::default();
                let _ = GetWindowRect(self.shortcut_btn, &mut r);
                pt.x = r.left;
                pt.y = r.top;
            }
            let _ = SetForegroundWindow(self.frame);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.frame,
                None,
            )
            .0 as usize;
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(self.frame, WM_NULL, WPARAM(0), LPARAM(0));

            if cmd == ID_QUIT {
                self.editor.clean_exit();
                let _ = DestroyWindow(self.frame);
                return;
            }
            if cmd == ID_UPDATE_OPEN_AVAILABLE {
                if let Some(rel) = self.available_update.clone() {
                    self.prompt_update_dialog(&rel);
                }
                return;
            }
            if cmd == ID_UPDATE_CHECK {
                self.start_update_check(true);
                return;
            }
            if cmd == ID_UPDATE_CANCEL_DOWNLOAD {
                if let Some(flag) = &self.update_cancel {
                    flag.store(true, Ordering::Relaxed);
                }
                return;
            }
            if cmd == ID_UPDATE_AUTO_TOGGLE {
                let next = !updater::auto_check_enabled();
                updater::set_auto_check_enabled(next);
                return;
            }
            if cmd == ID_TOGGLE {
                self.show_on_active_monitor();
            }
            if (ID_PREF_BASE..ID_PREF_BASE + 4).contains(&cmd) {
                let spec = HotkeySpec::defaults()[cmd - ID_PREF_BASE];
                if self.hotkeys.register(self.frame, spec, true) {
                    let lbl = to_wide_nul(&self.hotkeys.label());
                    let _ = SetWindowTextW(self.shortcut_btn, PCWSTR(lbl.as_ptr()));
                    let _ = InvalidateRect(self.shortcut_btn, None, true);
                } else {
                    let msg = to_wide_nul("该快捷键不可用，请换一个组合。");
                    let cap = to_wide_nul("轻写");
                    MessageBoxW(self.frame, PCWSTR(msg.as_ptr()), PCWSTR(cap.as_ptr()), MB_OK | MB_ICONINFORMATION);
                }
            }
        }
    }

    fn show_language_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu().unwrap();
            let cur = self.editor.mode() as usize;
            for i in 0..LanguageMode::COUNT {
                if i == LanguageMode::Web as usize {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                let mode = LanguageMode::from_u8(i as u8);
                let label = to_wide_nul(mode.display_name());
                let flags = MF_STRING | if i == cur { MF_CHECKED } else { Default::default() };
                let _ = AppendMenuW(menu, flags, i + 1, PCWSTR(label.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let j1 = to_wide_nul("格式化 JSON\tShift+Alt+F");
            let j2 = to_wide_nul("压缩 JSON\tCtrl+Shift+M");
            let j3 = to_wide_nul("校验 JSON\tCtrl+Shift+K");
            let _ = AppendMenuW(menu, MF_STRING, ID_JSON_BASE, PCWSTR(j1.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, ID_JSON_BASE + 1, PCWSTR(j2.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, ID_JSON_BASE + 2, PCWSTR(j3.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let s1 = to_wide_nul("格式化 SQL");
            let s2 = to_wide_nul("压缩 SQL");
            let _ = AppendMenuW(menu, MF_STRING, ID_SQL_BASE, PCWSTR(s1.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, ID_SQL_BASE + 1, PCWSTR(s2.as_ptr()));

            let mut r = RECT::default();
            let _ = GetWindowRect(self.language_btn, &mut r);
            let cmd = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD, r.left, r.top, 0, self.frame, None).0 as usize;
            let _ = DestroyMenu(menu);

            if (1..=LanguageMode::COUNT).contains(&cmd) {
                let m = LanguageMode::from_u8((cmd - 1) as u8);
                self.editor.set_mode(m);
                let lbl = to_wide_nul(m.display_name());
                let _ = SetWindowTextW(self.language_btn, PCWSTR(lbl.as_ptr()));
                let _ = InvalidateRect(self.language_btn, None, true);
                self.renderer.invalidate_lines(self.editor.line_count());
                self.sync_ui_state();
            } else if cmd == ID_JSON_BASE {
                self.run_json(JsonOp::Pretty);
            } else if cmd == ID_JSON_BASE + 1 {
                self.run_json(JsonOp::Compact);
            } else if cmd == ID_JSON_BASE + 2 {
                self.run_json(JsonOp::Validate);
            } else if cmd == ID_SQL_BASE {
                self.run_sql(SqlOp::Pretty);
            } else if cmd == ID_SQL_BASE + 1 {
                self.run_sql(SqlOp::Compact);
            }
            let _ = SetFocus(self.editor_hwnd);
        }
    }

    fn move_vertical(&mut self, delta: i32, extend: bool) {
        let count = self.editor.selections.ranges.len();
        let total_lines = self.editor.line_count();
        let mut next = Vec::with_capacity(count);
        for sel in &self.editor.selections.ranges {
            let line = self.editor.buffer.byte_to_line(sel.head);
            let ls = self.editor.buffer.line_start_byte(line);
            let col_u16 = self.editor.buffer.byte_to_utf16(sel.head).saturating_sub(self.editor.buffer.byte_to_utf16(ls)) as u32;
            let (cur_x, _) = self.renderer.caret_pos_in_line(line, col_u16);
            let sticky = sel.sticky_x.unwrap_or(cur_x);
            let target_line = (line as i32 + delta).clamp(0, (total_lines.saturating_sub(1)) as i32) as usize;
            let target_col = self.renderer.hit_test_line(target_line, sticky, 1.0);
            let tr = self.editor.buffer.line_content_bytes(target_line);
            let base_u16 = self.editor.buffer.byte_to_utf16(tr.start);
            let head = self
                .editor
                .buffer
                .clamp_to_grapheme(self.editor.buffer.utf16_to_byte(base_u16 + target_col as usize))
                .clamp(tr.start, tr.end);
            let anchor = if extend { sel.anchor } else { head };
            next.push(Selection::with_sticky(anchor, head, Some(sticky)));
        }
        self.editor.selections = SelectionSet::from_ranges(next, self.editor.selections.primary);
        self.sync_ui_state();
    }

    fn paint_button(&self, di: &DRAWITEMSTRUCT) {
        unsafe {
            let dc = di.hDC;
            let mut r = di.rcItem;
            let palette = ThemePalette::for_mode(self.dark);
            let bg_brush = CreateSolidBrush(colorref(palette.background));
            FillRect(dc, &r, bg_brush);
            let _ = DeleteObject(bg_brush);

            let old_font = SelectObject(dc, self.ui_font);
            SetBkMode(dc, TRANSPARENT);
            let is_primary = di.CtlID == ID_COPY as u32;
            let is_toggle_active = match di.CtlID as isize {
                ID_FIND_CASE => self.find_bar.case_sensitive,
                ID_FIND_WORD => self.find_bar.whole_word,
                ID_FIND_REGEX => self.find_bar.use_regex,
                _ => false,
            };
            let disabled = (di.itemState.0 & 4) != 0; // ODS_DISABLED
            if is_primary || is_toggle_active {
                let fill_rgb = if disabled {
                    if self.dark { 0x36363E } else { 0xEEEFF5 }
                } else {
                    palette.accent
                };
                let b = CreateSolidBrush(colorref(fill_rgb));
                let ob = SelectObject(dc, b);
                let op = SelectObject(dc, GetStockObject(NULL_PEN));
                let rad = if is_primary { self.unit(14) } else { self.unit(8) };
                let _ = RoundRect(dc, 0, 0, r.right, r.bottom, rad, rad);
                SelectObject(dc, op);
                SelectObject(dc, ob);
                let _ = DeleteObject(b);
                SetTextColor(dc, colorref(if disabled { palette.secondary } else { 0xFFFFFF }));
            } else if di.CtlID == ID_UPDATE_PILL as u32 {
                SetTextColor(dc, colorref(palette.accent));
            } else {
                SetTextColor(dc, colorref(palette.secondary));
            }
            let mut buf = [0u16; 96];
            let len = GetWindowTextW(di.hwndItem, &mut buf);
            let slice = &mut buf[..len as usize];
            let _ = DrawTextW(dc, slice, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dc, old_font);
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<AppState>>>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    STATE.with(|slot| {
        let rc = slot.borrow().clone()?;
        let mut guard = rc.borrow_mut();
        Some(f(&mut guard))
    })
}

pub fn uia_get_text() -> String {
    with_state(|st| st.editor.export_all(true)).unwrap_or_default()
}

pub fn uia_set_text(text: &str) {
    with_state(|st| {
        st.editor.command(Command::SelectAll);
        if text.is_empty() {
            st.editor.command(Command::Backspace);
        } else {
            st.editor.paste(text);
        }
        st.renderer.invalidate_lines(st.editor.line_count());
        st.sync_ui_state();
    });
}

static ORIG_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn find_edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            let parent = GetParent(hwnd).unwrap_or_default();
            if vk == 0x1B {
                // Esc closes the find bar immediately from inside either find EDIT box (R1).
                let _ = PostMessageW(parent, WM_COMMAND, WPARAM(ID_FIND_CLOSE as usize), LPARAM(0));
                return LRESULT(0);
            }
            if vk == 0x0D {
                let id = GetDlgCtrlID(hwnd) as isize;
                let cmd = if id == ID_FIND_REPLACE {
                    ID_FIND_REP_ONE
                } else if key_down(VK_SHIFT.0 as i32) {
                    ID_FIND_PREV
                } else {
                    ID_FIND_NEXT
                };
                let _ = PostMessageW(parent, WM_COMMAND, WPARAM(cmd as usize), LPARAM(0));
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            let ch = wparam.0 as u32;
            if ch == 0x0D || ch == 0x1B {
                return LRESULT(0);
            }
        }
        _ => {}
    }
    let orig = ORIG_EDIT_PROC.load(Ordering::Relaxed);
    if orig != 0 {
        let proc: WNDPROC = std::mem::transmute::<isize, WNDPROC>(orig);
        CallWindowProcW(proc, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn read_hwnd_text(hwnd: HWND) -> String {
    unsafe {
        let len = windows::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

unsafe extern "system" fn editor_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_GETOBJECT {
        if let Some(res) = accessibility_uia::handle_wm_getobject(hwnd, wparam, lparam.0) {
            return res;
        }
    }
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            with_state(|st| {
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let focused = GetForegroundWindow() == st.frame;
                st.renderer.paint(hwnd, rect, focused, &st.editor);
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_IME_STARTCOMPOSITION => {
            with_state(|st| {
                st.composing = true;
                st.sync_ime_anchor();
            });
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            with_state(|st| {
                if handle_imm_composition(hwnd, lparam.0, &mut st.editor) {
                    st.renderer.invalidate_lines(st.editor.line_count());
                    st.sync_ui_state();
                }
                st.sync_ime_anchor();
            });
            LRESULT(0)
        }
        WM_IME_ENDCOMPOSITION => {
            with_state(|st| {
                st.composing = false;
                st.pending_high_surrogate = None;
                st.editor.ime_cancel();
                st.sync_ui_state();
            });
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            // Audit A7: never leave `composing` stuck after losing focus or hotkey hide.
            with_state(|st| {
                st.composing = false;
                st.pending_high_surrogate = None;
                st.editor.ime_cancel();
                st.set_caret_timer_active(false);
                let _ = InvalidateRect(hwnd, None, false);
            });
            LRESULT(0)
        }
        WM_VSCROLL => {
            let code = (wparam.0 & 0xFFFF) as i32;
            let track_pos = ((wparam.0 >> 16) & 0xFFFF) as i32;
            with_state(|st| {
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let page = (rect.bottom - rect.top).max(1) as f32;
                let max_scroll = (st.renderer.total_height() + st.renderer.inset_y * 2.0 - page).max(0.0);
                match code {
                    x if x == SB_LINEUP.0 => st.renderer.scroll_y -= st.renderer.line_height,
                    x if x == SB_LINEDOWN.0 => st.renderer.scroll_y += st.renderer.line_height,
                    x if x == SB_PAGEUP.0 => st.renderer.scroll_y -= page,
                    x if x == SB_PAGEDOWN.0 => st.renderer.scroll_y += page,
                    x if x == SB_TOP.0 => st.renderer.scroll_y = 0.0,
                    x if x == SB_BOTTOM.0 => st.renderer.scroll_y = max_scroll,
                    x if x == SB_THUMBTRACK.0 || x == SB_THUMBPOSITION.0 => st.renderer.scroll_y = track_pos as f32,
                    _ => {}
                }
                st.renderer.scroll_y = st.renderer.scroll_y.clamp(0.0, max_scroll);
                st.sync_scrollbar();
                let _ = InvalidateRect(hwnd, None, false);
            });
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            // R14: keyboard triggers (Shift+F10 / Menu key) pass lparam == -1; anchor at caret.
            let pt = if lparam.0 == -1 {
                let mut caret_pt = with_state(|st| {
                    let (line, col_u16) = st.primary_line_col_u16();
                    let (cx, cy) = st.renderer.caret_pos_in_line(line, col_u16);
                    POINT {
                        x: (st.renderer.inset_x + cx).round() as i32,
                        y: (st.renderer.line_top_y(line) + cy + st.renderer.line_height).round() as i32,
                    }
                })
                .unwrap_or_default();
                let _ = ClientToScreen(hwnd, &mut caret_pt);
                caret_pt
            } else {
                POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                }
            };
            with_state(|st| st.show_context_menu(pt));
            LRESULT(0)
        }
        WM_COPY => {
            with_state(|st| {
                let sel = st.editor.copy_selection_text();
                if !sel.is_empty() { clipboard::set_text(st.frame, &sel); }
            });
            LRESULT(0)
        }
        WM_CUT => {
            with_state(|st| {
                let (sel, _) = st.editor.cut_selection_text();
                if !sel.is_empty() { clipboard::set_text(st.frame, &sel); }
                st.renderer.invalidate_lines(st.editor.line_count());
                st.sync_ui_state();
            });
            LRESULT(0)
        }
        WM_PASTE => {
            with_state(|st| {
                if let Some(clip) = clipboard::get_text(st.frame) {
                    st.editor.paste(&clip);
                    st.renderer.invalidate_lines(st.editor.line_count());
                    st.sync_ui_state();
                }
            });
            LRESULT(0)
        }
        WM_UNDO => {
            with_state(|st| {
                st.editor.command(Command::Undo);
                st.renderer.invalidate_lines(st.editor.line_count());
                st.sync_ui_state();
            });
            LRESULT(0)
        }
        WM_GETTEXTLENGTH => {
            let len = with_state(|st| st.editor.export_all(true).encode_utf16().count()).unwrap_or(0);
            LRESULT(len as isize)
        }
        WM_GETTEXT => {
            let cap = wparam.0;
            if cap == 0 || lparam.0 == 0 {
                return LRESULT(0);
            }
            let text = with_state(|st| st.editor.export_all(true)).unwrap_or_default();
            let units: Vec<u16> = text.encode_utf16().collect();
            let n = units.len().min(cap - 1);
            let dst = lparam.0 as *mut u16;
            std::ptr::copy_nonoverlapping(units.as_ptr(), dst, n);
            *dst.add(n) = 0;
            LRESULT(n as isize)
        }
        WM_SETTEXT => {
            if lparam.0 != 0 {
                let p = lparam.0 as *const u16;
                let mut len = 0usize;
                while *p.add(len) != 0 { len += 1; }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                uia_set_text(&s);
            }
            LRESULT(1)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            with_state(|st| {
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let page = (rect.bottom - rect.top).max(1) as f32;
                let max_scroll = (st.renderer.total_height() + st.renderer.inset_y * 2.0 - page).max(0.0);
                st.renderer.scroll_y = (st.renderer.scroll_y - delta * 0.5).clamp(0.0, max_scroll);
                st.sync_scrollbar();
                let _ = InvalidateRect(hwnd, None, false);
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_state(|st| {
                let _ = SetFocus(hwnd);
                let line = st.renderer.line_at_view_y(y);
                let col = st.renderer.hit_test_line(line, x - st.renderer.inset_x, y - st.renderer.line_top_y(line));
                if msg == WM_LBUTTONDBLCLK {
                    st.editor.select_word_at_line_utf16(line, col as usize);
                } else {
                    st.editor.set_cursor_at_line_utf16(line, col as usize, key_down(VK_SHIFT.0 as i32), key_down(VK_MENU.0 as i32));
                    st.dragging = true;
                }
                st.sync_ui_state();
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_state(|st| {
                if st.dragging {
                    let line = st.renderer.line_at_view_y(y);
                    let col = st.renderer.hit_test_line(line, x - st.renderer.inset_x, y - st.renderer.line_top_y(line));
                    st.editor.set_cursor_at_line_utf16(line, col as usize, true, false);
                    st.sync_ui_state();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_state(|st| st.dragging = false);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            let ctrl = key_down(VK_CONTROL.0 as i32);
            let shift = key_down(VK_SHIFT.0 as i32);
            let alt = key_down(VK_MENU.0 as i32);
            with_state(|st| {
                if st.composing {
                    return;
                }
                match vk {
                    0x1B => {
                        if st.find_bar.open {
                            st.find_bar.open = false;
                            st.editor.clear_search();
                            st.layout();
                            st.sync_ui_state();
                        } else if st.editor.selections.is_multi() {
                            st.editor.command(Command::CollapseCursors);
                            st.sync_ui_state();
                        } else {
                            st.hide();
                        }
                    }
                    0x21 | 0x22 => {
                        // A3: PageUp / PageDown
                        let mut rect = RECT::default();
                        let _ = GetClientRect(hwnd, &mut rect);
                        let view_h = (rect.bottom - rect.top).max(1) as f32;
                        let rows = ((view_h / st.renderer.line_height.max(1.0)).floor() as i32 - 1).max(1);
                        let delta = if vk == 0x21 { -rows } else { rows };
                        st.move_vertical(delta, shift);
                    }
                    0x0D if ctrl => st.copy_all_and_hide(),
                    0x0D => {
                        st.editor.command(Command::Newline);
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    0x09 => {
                        st.editor.command(if shift { Command::Outdent } else { Command::Indent });
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    0x08 => {
                        st.editor.command(if ctrl { Command::DeleteWordBackward } else { Command::Backspace });
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    0x2E => {
                        st.editor.command(if ctrl { Command::DeleteWordForward } else { Command::DeleteForward });
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    0x25 => {
                        st.editor.command(match (ctrl, shift) {
                            (true, true) => Command::MoveWordLeftExtend,
                            (true, false) => Command::MoveWordLeft,
                            (false, true) => Command::MoveLeftExtend,
                            (false, false) => Command::MoveLeft,
                        });
                        st.sync_ui_state();
                    }
                    0x27 => {
                        st.editor.command(match (ctrl, shift) {
                            (true, true) => Command::MoveWordRightExtend,
                            (true, false) => Command::MoveWordRight,
                            (false, true) => Command::MoveRightExtend,
                            (false, false) => Command::MoveRight,
                        });
                        st.sync_ui_state();
                    }
                    0x26 => st.move_vertical(-1, shift),
                    0x28 => st.move_vertical(1, shift),
                    0x24 => {
                        st.editor.command(if ctrl {
                            if shift { Command::MoveDocStartExtend } else { Command::MoveDocStart }
                        } else if shift { Command::MoveLineHomeExtend } else { Command::MoveLineHome });
                        st.sync_ui_state();
                    }
                    0x23 => {
                        st.editor.command(if ctrl {
                            if shift { Command::MoveDocEndExtend } else { Command::MoveDocEnd }
                        } else if shift { Command::MoveLineEndExtend } else { Command::MoveLineEnd });
                        st.sync_ui_state();
                    }
                    b if ctrl && shift && b == 'M' as u32 => st.run_smart_format(false),
                    b if ctrl && shift && b == 'K' as u32 => st.run_json(JsonOp::Validate),
                    b if ctrl && shift && b == 'L' as u32 => st.show_language_menu(),
                    b if ctrl && shift && b == 'Z' as u32 => {
                        st.editor.command(Command::Redo);
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    b if ctrl && !shift && !alt && b == 'W' as u32 => st.hide(),
                    b if ctrl && !shift && !alt && b == 'F' as u32 => {
                        let sel = st.editor.copy_selection_text();
                        st.find_bar.open = true;
                        st.find_bar.show_replace = false;
                        if !sel.is_empty() && !sel.contains('\n') {
                            st.find_bar.query = sel.clone();
                            let w = to_wide_nul(&sel);
                            let _ = SetWindowTextW(st.find_query_edit, PCWSTR(w.as_ptr()));
                        }
                        st.layout();
                        let _ = SetFocus(st.find_query_edit);
                        if !st.find_bar.query.is_empty() {
                            st.rerun_find(true);
                        }
                    }
                    b if ctrl && !shift && !alt && b == 'H' as u32 => {
                        st.find_bar.open = true;
                        st.find_bar.show_replace = true;
                        st.layout();
                        let _ = SetFocus(st.find_query_edit);
                    }
                    0x72 => {
                        // F3 / Shift+F3: step find match
                        if st.find_bar.open && !st.find_bar.query.is_empty() {
                            let (_, stats) = st.editor.find_step(!shift);
                            st.find_bar.count = stats.count;
                            st.find_bar.active_index = stats.active_index;
                            let summary = st.find_bar.summary();
                            st.show_status(format!("查找 {summary}"), false, false);
                            st.sync_ui_state();
                        }
                    }
                    b if ctrl && !shift && !alt && b == 'A' as u32 => {
                        st.editor.command(Command::SelectAll);
                        st.sync_ui_state();
                    }
                    b if ctrl && !shift && !alt && b == 'D' as u32 => {
                        st.editor.command(Command::AddNextOccurrence);
                        st.sync_ui_state();
                    }
                    b if ctrl && !shift && !alt && b == 'Z' as u32 => {
                        st.editor.command(Command::Undo);
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    b if ctrl && !shift && !alt && b == 'Y' as u32 => {
                        st.editor.command(Command::Redo);
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    b if ctrl && !shift && !alt && b == 'C' as u32 => {
                        let sel = st.editor.copy_selection_text();
                        if !sel.is_empty() {
                            clipboard::set_text(st.frame, &sel);
                        }
                    }
                    b if ctrl && !shift && !alt && b == 'X' as u32 => {
                        let (sel, _) = st.editor.cut_selection_text();
                        if !sel.is_empty() {
                            clipboard::set_text(st.frame, &sel);
                        }
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    b if ctrl && !shift && !alt && b == 'V' as u32 => {
                        if let Some(clip) = clipboard::get_text(st.frame) {
                            st.editor.paste(&clip);
                            st.renderer.invalidate_lines(st.editor.line_count());
                            st.sync_ui_state();
                        }
                    }
                    0xBB | 0x6B if ctrl => {
                        st.editor.command(Command::ZoomIn);
                        st.renderer.font_size = st.editor.font_size;
                        st.renderer.rebuild_formats();
                        st.renderer.invalidate_theme_or_fonts(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    0xBD | 0x6D if ctrl => {
                        st.editor.command(Command::ZoomOut);
                        st.renderer.font_size = st.editor.font_size;
                        st.renderer.rebuild_formats();
                        st.renderer.invalidate_theme_or_fonts(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    b if ctrl && b == '0' as u32 => {
                        st.editor.command(Command::ZoomReset);
                        st.renderer.font_size = st.editor.font_size;
                        st.renderer.rebuild_formats();
                        st.renderer.invalidate_theme_or_fonts(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    _ => {}
                }
            });
            LRESULT(0)
        }
        WM_SYSKEYDOWN => {
            if key_down(VK_SHIFT.0 as i32) && key_down(VK_MENU.0 as i32) && !key_down(VK_CONTROL.0 as i32) {
                if wparam.0 == 'I' as usize {
                    with_state(|st| {
                        let dirty = st.editor.command(Command::AddLineCursors);
                        if dirty == 0 {
                            let _ = MessageBeep(Default::default());
                        } else {
                            st.sync_ui_state();
                        }
                    });
                    return LRESULT(0);
                }
                if wparam.0 == 'F' as usize {
                    with_state(|st| {
                        if !st.composing {
                            st.run_smart_format(true);
                        }
                    });
                    return LRESULT(0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SYSCHAR => {
            let ch = (wparam.0 as u32) as u8;
            if key_down(VK_SHIFT.0 as i32) && matches!(ch, b'f' | b'F' | b'i' | b'I') {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CHAR => {
            // Audit B6: assemble UTF-16 surrogate pairs so emoji / non-BMP chars are preserved.
            let code = wparam.0 as u32;
            with_state(|st| {
                if st.composing {
                    return;
                }
                if (0xD800..=0xDBFF).contains(&code) {
                    st.pending_high_surrogate = Some(code as u16);
                    return;
                }
                if (0xDC00..=0xDFFF).contains(&code) {
                    if let Some(hi) = st.pending_high_surrogate.take() {
                        let s = String::from_utf16_lossy(&[hi, code as u16]);
                        st.editor.insert_text(&s);
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                    return;
                }
                st.pending_high_surrogate = None;
                if code >= 0x20 && code != 0x7F {
                    if let Some(ch) = char::from_u32(code) {
                        let mut buf = [0u8; 4];
                        let s = ch.encode_utf8(&mut buf);
                        st.editor.insert_text(s);
                        st.renderer.invalidate_lines(st.editor.line_count());
                        st.sync_ui_state();
                    }
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn frame_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            let instance = GetModuleHandleW(None).unwrap_or_default();
            let dpi = GetDpiForWindow(hwnd).max(96);

            let editor_hwnd = CreateWindowExW(
                Default::default(),
                w!("QuillDock.Canvas.1"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_VSCROLL,
                0,
                0,
                1,
                1,
                hwnd,
                None,
                instance,
                None,
            )
            .unwrap();
            let mk_find_edit = |id: isize| -> HWND {
                CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    w!(""),
                    WS_CHILD | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                    0, 0, 1, 1, hwnd,
                    windows::Win32::UI::WindowsAndMessaging::HMENU(id as *mut _),
                    instance, None,
                ).unwrap()
            };
            let mk_find_btn = |id: isize, text: PCWSTR| -> HWND {
                CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    text,
                    WS_CHILD,
                    0, 0, 1, 1, hwnd,
                    windows::Win32::UI::WindowsAndMessaging::HMENU(id as *mut _),
                    instance, None,
                ).unwrap()
            };
            let mk_find_toggle = |id: isize, text: PCWSTR| -> HWND {
                CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    text,
                    WS_CHILD | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    0, 0, 1, 1, hwnd,
                    windows::Win32::UI::WindowsAndMessaging::HMENU(id as *mut _),
                    instance, None,
                ).unwrap()
            };
            let find_query_edit = mk_find_edit(ID_FIND_QUERY);
            let find_replace_edit = mk_find_edit(ID_FIND_REPLACE);
            let orig_q = SetWindowLongPtrW(find_query_edit, GWLP_WNDPROC, find_edit_proc as *const () as usize as isize);
            ORIG_EDIT_PROC.store(orig_q, Ordering::Relaxed);
            let _ = SetWindowLongPtrW(find_replace_edit, GWLP_WNDPROC, find_edit_proc as *const () as usize as isize);
            let find_case_btn = mk_find_toggle(ID_FIND_CASE, w!("Aa"));
            let find_word_btn = mk_find_toggle(ID_FIND_WORD, w!("全词"));
            let find_regex_btn = mk_find_toggle(ID_FIND_REGEX, w!(".*"));
            let find_prev_btn = mk_find_btn(ID_FIND_PREV, w!("↑"));
            let find_next_btn = mk_find_btn(ID_FIND_NEXT, w!("↓"));
            let find_rep_one_btn = mk_find_btn(ID_FIND_REP_ONE, w!("替换"));
            let find_rep_all_btn = mk_find_btn(ID_FIND_REP_ALL, w!("全部"));
            let find_close_btn = mk_find_btn(ID_FIND_CLOSE, w!("×"));
            let copy_btn = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("复制并收起  Ctrl+Enter"),
                WS_CHILD | WS_VISIBLE | WS_DISABLED | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                1,
                1,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(ID_COPY as *mut _),
                instance,
                None,
            )
            .unwrap();
            let shortcut_btn = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("设置快捷键"),
                WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                1,
                1,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(ID_SHORTCUT as *mut _),
                instance,
                None,
            )
            .unwrap();
            let language_btn = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!("自动"),
                WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                1,
                1,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(ID_LANGUAGE as *mut _),
                instance,
                None,
            )
            .unwrap();
            let update_btn = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                w!(""),
                WS_CHILD | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                1,
                1,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(ID_UPDATE_PILL as *mut _),
                instance,
                None,
            )
            .unwrap();

            let hwnd_raw = hwnd.0 as isize;
            let on_async_ready: quill_core::AsyncReadyCallback = Arc::new(move || unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    ASYNC_HIGHLIGHT_READY_MSG,
                    WPARAM(0),
                    LPARAM(0),
                );
            });
            let editor = Editor::new(draft_file_path(), Some(on_async_ready));
            let mut renderer = EditorRenderer::new().expect("Direct2D/DirectWrite init failed");
            renderer.dpi = dpi;
            renderer.rebuild_formats();

            let mut state = AppState {
                frame: hwnd,
                editor_hwnd,
                copy_btn,
                shortcut_btn,
                language_btn,
                update_btn,
                editor,
                renderer,
                hotkeys: HotkeyManager::new(),
                find_bar: FindBarState::default(),
                find_query_edit,
                find_replace_edit,
                find_case_btn,
                find_word_btn,
                find_regex_btn,
                find_prev_btn,
                find_next_btn,
                find_rep_one_btn,
                find_rep_all_btn,
                find_close_btn,
                tray: NOTIFYICONDATAW::default(),
                tray_created_msg: RegisterWindowMessageW(w!("TaskbarCreated")),
                ui_font: HFONT::default(),
                dpi,
                dark: false,
                status_text: String::new(),
                status_is_error: false,
                dragging: false,
                composing: false,
                caret_timer_active: false,
                draft_timer_active: false,
                pending_high_surrogate: None,
                available_update: None,
                update_checking: false,
                update_downloading: false,
                update_cancel: None,
                update_check_slot: Arc::new(Mutex::new(None)),
                update_progress_slot: Arc::new(Mutex::new(None)),
                update_done_slot: Arc::new(Mutex::new(None)),
            };
            state.rebuild_ui_font();
            state.update_theme();
            state.hotkeys.start(hwnd);
            let hk_lbl = to_wide_nul(&state.hotkeys.label());
            let _ = SetWindowTextW(shortcut_btn, PCWSTR(hk_lbl.as_ptr()));
            state.init_tray();
            state.layout();
            if state.editor.restored_from_crash {
                state.show_status("已恢复上次异常中断前的草稿".to_string(), false, true);
            }
            state.set_caret_timer_active(true);
            if updater::should_run_startup_check() {
                SetTimer(hwnd, TIMER_AUTO_UPDATE, 3000, None);
            }

            let rc = Rc::new(RefCell::new(state));
            STATE.with(|slot| *slot.borrow_mut() = Some(rc));
            LRESULT(0)
        }
        WM_TIMER => {
            with_state(|st| match wparam.0 {
                TIMER_CARET => {
                    if !IsWindowVisible(st.frame).as_bool() || GetForegroundWindow() != st.frame {
                        return;
                    }
                    st.renderer.caret_visible = !st.renderer.caret_visible;
                    if !st.composing && !st.editor.is_empty() && st.editor.selections.ranges.len() <= 1 {
                        let (line, col_u16) = st.primary_line_col_u16();
                        let caret_rect = st.renderer.caret_dirty_rect(line, col_u16);
                        let _ = InvalidateRect(st.editor_hwnd, Some(&caret_rect), false);
                    } else {
                        let _ = InvalidateRect(st.editor_hwnd, None, false);
                    }
                }
                TIMER_DRAFT => {
                    st.editor.tick_draft(800);
                    if !st.editor.is_draft_dirty() {
                        let _ = KillTimer(hwnd, TIMER_DRAFT);
                        st.draft_timer_active = false;
                    }
                }
                TIMER_STATUS => {
                    let _ = KillTimer(hwnd, TIMER_STATUS);
                    st.show_status(String::new(), false, false);
                }
                TIMER_AUTO_UPDATE => {
                    let _ = KillTimer(hwnd, TIMER_AUTO_UPDATE);
                    st.start_update_check(false);
                }
                _ => {}
            });
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            let notify = ((wparam.0 >> 16) & 0xFFFF) as u32;
            with_state(|st| match id {
                ID_COPY => st.copy_all_and_hide(),
                ID_SHORTCUT => st.show_shortcut_menu(false),
                ID_LANGUAGE => st.show_language_menu(),
                ID_UPDATE_PILL => {
                    if let Some(rel) = st.available_update.clone() {
                        st.prompt_update_dialog(&rel);
                        let _ = SetFocus(st.editor_hwnd);
                    }
                }
                ID_FIND_QUERY if notify == EN_CHANGE_CODE => {
                    st.find_bar.query = read_hwnd_text(st.find_query_edit);
                    st.rerun_find(false);
                }
                ID_FIND_CASE => {
                    st.find_bar.case_sensitive = !st.find_bar.case_sensitive;
                    let _ = InvalidateRect(st.find_case_btn, None, false);
                    st.rerun_find(false);
                }
                ID_FIND_WORD => {
                    st.find_bar.whole_word = !st.find_bar.whole_word;
                    let _ = InvalidateRect(st.find_word_btn, None, false);
                    st.rerun_find(false);
                }
                ID_FIND_REGEX => {
                    st.find_bar.use_regex = !st.find_bar.use_regex;
                    let _ = InvalidateRect(st.find_regex_btn, None, false);
                    st.rerun_find(false);
                }
                ID_FIND_PREV => {
                    let (_, stats) = st.editor.find_step(false);
                    st.find_bar.count = stats.count;
                    st.find_bar.active_index = stats.active_index;
                    let summary = st.find_bar.summary();
                    st.show_status(format!("查找 {summary}"), false, false);
                    st.sync_ui_state();
                }
                ID_FIND_NEXT => {
                    let (_, stats) = st.editor.find_step(true);
                    st.find_bar.count = stats.count;
                    st.find_bar.active_index = stats.active_index;
                    let summary = st.find_bar.summary();
                    st.show_status(format!("查找 {summary}"), false, false);
                    st.sync_ui_state();
                }
                ID_FIND_REP_ONE => {
                    let repl = read_hwnd_text(st.find_replace_edit);
                    st.find_bar.replacement = repl.clone();
                    let (_, stats) = st.editor.replace_current(&repl);
                    st.find_bar.count = stats.count;
                    st.find_bar.active_index = stats.active_index;
                    let summary = st.find_bar.summary();
                    st.show_status(format!("替换 {summary}"), false, true);
                    st.renderer.invalidate_lines(st.editor.line_count());
                    st.sync_ui_state();
                }
                ID_FIND_REP_ALL => {
                    let repl = read_hwnd_text(st.find_replace_edit);
                    st.find_bar.replacement = repl.clone();
                    let (_, stats) = st.editor.replace_all(&repl);
                    st.find_bar.count = stats.count;
                    st.find_bar.active_index = stats.active_index;
                    let summary = st.find_bar.summary();
                    st.show_status(format!("已全部替换 {summary}"), false, true);
                    st.renderer.invalidate_lines(st.editor.line_count());
                    st.sync_ui_state();
                }
                ID_FIND_CLOSE => {
                    st.find_bar.open = false;
                    st.editor.clear_search();
                    st.layout();
                    st.sync_ui_state();
                    let _ = SetFocus(st.editor_hwnd);
                }
                _ => {}
            });
            LRESULT(0)
        }
        TRAY_EVENT => {
            let evt = lparam.0 as u32;
            with_state(|st| {
                if evt == WM_LBUTTONUP {
                    st.toggle();
                } else if evt == WM_RBUTTONUP {
                    st.show_shortcut_menu(true);
                }
            });
            LRESULT(0)
        }
        ASYNC_HIGHLIGHT_READY_MSG => {
            with_state(|st| {
                if st.editor.poll_async() != 0 {
                    st.renderer.invalidate_lines(st.editor.line_count());
                    let _ = InvalidateRect(st.editor_hwnd, None, false);
                }
            });
            LRESULT(0)
        }
        REOPEN_MSG => {
            with_state(|st| st.show_on_active_monitor());
            LRESULT(0)
        }
        UPDATE_CHECK_DONE_MSG => {
            with_state(|st| st.handle_update_check_done());
            LRESULT(0)
        }
        UPDATE_DOWNLOAD_PROGRESS_MSG => {
            with_state(|st| st.handle_update_download_progress());
            LRESULT(0)
        }
        UPDATE_DOWNLOAD_DONE_MSG => {
            with_state(|st| st.handle_update_download_done());
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID {
                with_state(|st| st.toggle());
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            with_state(|st| {
                st.set_caret_timer_active(true);
                st.renderer.caret_visible = true;
                let _ = SetFocus(st.editor_hwnd);
            });
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let di = &*(lparam.0 as *const DRAWITEMSTRUCT);
            with_state(|st| st.paint_button(di));
            LRESULT(1)
        }
        WM_SETTINGCHANGE => {
            with_state(|st| st.update_theme());
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            with_state(|st| {
                let palette = ThemePalette::for_mode(st.dark);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let bg = CreateSolidBrush(colorref(palette.background));
                FillRect(dc, &r, bg);
                let _ = DeleteObject(bg);
                r.top = r.bottom - st.unit(54);
                r.bottom = r.top + 1;
                let line = CreateSolidBrush(colorref(palette.border));
                FillRect(dc, &r, line);
                let _ = DeleteObject(line);
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                with_state(|st| st.hide());
            } else {
                with_state(|st| st.layout());
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            with_state(|st| {
                info.ptMinTrackSize.x = st.unit(420);
                info.ptMinTrackSize.y = st.unit(240);
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let suggested = &*(lparam.0 as *const RECT);
            with_state(|st| {
                st.dpi = new_dpi.max(96);
                st.renderer.dpi = st.dpi;
                st.renderer.rebuild_formats();
                st.rebuild_ui_font();
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                st.layout();
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            with_state(|st| st.hide());
            LRESULT(0)
        }
        WM_DESTROY => {
            with_state(|st| {
                st.hotkeys.unregister(hwnd);
                let _ = Shell_NotifyIconW(NIM_DELETE, &st.tray);
                if !st.ui_font.0.is_null() {
                    let _ = DeleteObject(st.ui_font);
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        other => {
            let is_taskbar_reset = with_state(|st| st.tray_created_msg != 0 && other == st.tray_created_msg).unwrap_or(false);
            if is_taskbar_reset {
                with_state(|st| st.init_tray());
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

pub fn run(instance: HINSTANCE) -> i32 {
    unsafe {
        let frame_cls = WNDCLASSW {
            hInstance: instance,
            lpszClassName: w!("QuillDock.Editor.1"),
            lpfnWndProc: Some(frame_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(instance, PCWSTR(std::ptr::without_provenance::<u16>(1))).unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassW(&frame_cls) == 0 {
            return 1;
        }
        let canvas_cls = WNDCLASSW {
            hInstance: instance,
            lpszClassName: w!("QuillDock.Canvas.1"),
            lpfnWndProc: Some(editor_proc),
            hCursor: LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM).unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassW(&canvas_cls) == 0 {
            return 1;
        }

        let dpi = GetDpiForSystem().max(96) as i32;
        let w = reg_get_u32("WindowW").map(|v| v as i32).unwrap_or(684 * dpi / 96).max(420);
        let h = reg_get_u32("WindowH").map(|v| v as i32).unwrap_or(448 * dpi / 96).max(240);
        let _dc = GetDC(None);
        let _ = ReleaseDC(None, _dc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("QuillDock.Editor.1"),
            w!("轻写"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            200,
            160,
            w,
            h,
            None,
            None,
            instance,
            None,
        )
        .unwrap();

        with_state(|st| st.show_on_active_monitor());

        let mut msg = MSG::default();
        while windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
            windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
        }
        let _ = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        0
    }
}
