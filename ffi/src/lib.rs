//! C ABI bridge over `quill-core` for the macOS Swift shell.
//! All `extern "C"` functions require valid, properly aligned pointers matching `include/quill.h`
//! and must be called from the main thread unless noted otherwise.
#![allow(clippy::missing_safety_doc)]

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::slice;
use std::sync::Arc;

use quill_core::command::Command;
use quill_core::editor::{Editor, JsonActionResult, SqlActionResult};
use quill_core::hotkey::HotkeySpec;
use quill_core::json_tool::JsonOp;
use quill_core::sql_tool::SqlOp;
use quill_core::search::SearchOptions;
use quill_core::segment::LanguageMode;
use quill_core::selection::{Selection, SelectionSet};
use quill_core::theme::ThemePalette;
use quill_core::update::{
    is_newer_version, is_trusted_download_url, parse_github_release, parse_sha256sums,
    should_auto_check, verify_file_sha256, UpdateTarget,
};
use quill_core::viewport::{CaretOverlay, StyleRun, Utf16Range};

pub type QdAsyncCallback = Option<extern "C" fn(ctx: *mut c_void)>;

struct SendCtx(*mut c_void);
unsafe impl Send for SendCtx {}
unsafe impl Sync for SendCtx {}

#[derive(Default)]
struct OverlayScratch {
    selections: Vec<Utf16Range>,
    raw_matches: Vec<(Utf16Range, bool)>,
    matches: Vec<QdSearchMatch>,
    raw_carets: Vec<CaretOverlay>,
    comp_strings: Vec<String>,
    carets: Vec<QdCaretView>,
}

pub struct QdEditor {
    inner: Editor,
    overlay_scratch: OverlayScratch,
}

#[repr(C)]
pub struct QdSearchMatch {
    pub range: Utf16Range,
    pub is_active: bool,
}

#[repr(C)]
pub struct QdCaretView {
    pub utf16_col: u32,
    pub is_primary: bool,
    pub _pad: [u8; 3],
    pub composition_utf8: *const c_char,
    pub composition_len: u32,
    pub comp_sel_start_u16: u32,
    pub comp_sel_len_u16: u32,
}

#[repr(C)]
pub struct QdLineView {
    pub line_index: usize,
    pub text_utf8: *const c_char,
    pub text_len: usize,
    pub utf16_len: u32,
    pub is_mono_line: bool,
    pub _pad: [u8; 3],
    pub runs: *const StyleRun,
    pub runs_len: usize,
    pub selections: *const Utf16Range,
    pub selections_len: usize,
    pub search_matches: *const QdSearchMatch,
    pub search_matches_len: usize,
    pub carets: *const QdCaretView,
    pub carets_len: usize,
    pub _opaque: *mut c_void,
}

struct OwnedLineData {
    text: String,
    runs: Vec<StyleRun>,
    selections: Vec<Utf16Range>,
    search_matches: Vec<QdSearchMatch>,
    _comp_strings: Vec<String>,
    carets: Vec<QdCaretView>,
}

#[repr(C)]
pub struct QdLineOverlays {
    pub selections: *const Utf16Range,
    pub selections_len: usize,
    pub search_matches: *const QdSearchMatch,
    pub search_matches_len: usize,
    pub carets: *const QdCaretView,
    pub carets_len: usize,
}

#[repr(C)]
pub struct QdCaretPos {
    pub line: usize,
    pub utf16_col: u32,
    pub _pad: u32,
    pub sticky_x: f64,
    pub has_sticky_x: bool,
    pub is_primary: bool,
    pub _pad2: [u8; 6],
}

#[repr(C)]
pub struct QdImeState {
    pub is_composing: bool,
    pub has_marked: bool,
    pub _pad: [u8; 6],
    pub virtual_utf16_len: usize,
    pub sel_start_u16: usize,
    pub sel_len_u16: usize,
    pub marked_start_u16: usize,
    pub marked_len_u16: usize,
}

#[repr(C)]
pub struct QdSearchStats {
    pub count: usize,
    pub active_index: i32,
    pub invalid_regex: bool,
    pub _pad: [u8; 3],
}

#[repr(C)]
pub struct QdJsonResult {
    pub status: u8,
    pub error_kind: u8,
    pub is_selection: bool,
    pub pretty: bool,
    pub _pad: u32,
    pub line: usize,
    pub column: usize,
    pub byte_offset: usize,
    pub dirty: u32,
    pub _pad2: u32,
}

#[repr(C)]
pub struct QdSqlResult {
    pub status: u8,
    pub is_selection: bool,
    pub pretty: bool,
    pub _pad: u8,
    pub dirty: u32,
}

#[repr(C)]
pub struct QdHotkeySpec {
    pub modifiers: u32,
    pub key_code: u32,
}

fn alloc_c_string(s: String, out_len: *mut usize) -> *mut c_char {
    let bytes = s.into_bytes();
    let len = bytes.len();
    if !out_len.is_null() {
        unsafe { *out_len = len };
    }
    let mut boxed = bytes.into_boxed_slice();
    let ptr = boxed.as_mut_ptr() as *mut c_char;
    std::mem::forget(boxed);
    ptr
}

unsafe fn utf16_arg<'a>(ptr: *const u16, len: usize) -> &'a [u16] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        slice::from_raw_parts(ptr, len)
    }
}

unsafe fn utf8_arg<'a>(ptr: *const c_char, len: usize) -> &'a str {
    if ptr.is_null() || len == 0 {
        ""
    } else {
        let bytes = slice::from_raw_parts(ptr as *const u8, len);
        std::str::from_utf8(bytes).unwrap_or("")
    }
}

unsafe fn cstr_arg<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        ""
    } else {
        CStr::from_ptr(ptr).to_str().unwrap_or("")
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_new(
    draft_path_utf8: *const c_char,
    on_async_ready: QdAsyncCallback,
    ctx: *mut c_void,
) -> *mut QdEditor {
    let draft_path = if draft_path_utf8.is_null() {
        None
    } else {
        let s = cstr_arg(draft_path_utf8);
        if s.is_empty() {
            None
        } else {
            Some(PathBuf::from(s))
        }
    };
    let cb = on_async_ready.map(|f| {
        let send_ctx = SendCtx(ctx);
        Arc::new(move || {
            let holder = &send_ctx;
            f(holder.0);
        }) as quill_core::AsyncReadyCallback
    });
    Box::into_raw(Box::new(QdEditor {
        inner: Editor::new(draft_path, cb),
        overlay_scratch: OverlayScratch::default(),
    }))
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_free(ed: *mut QdEditor, clean_exit: bool) {
    if ed.is_null() {
        return;
    }
    let mut boxed = Box::from_raw(ed);
    if clean_exit {
        boxed.inner.clean_exit();
    }
    drop(boxed);
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_poll_async(ed: *mut QdEditor) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.poll_async()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_restored_from_crash(ed: *const QdEditor) -> bool {
    if ed.is_null() {
        return false;
    }
    (*ed).inner.restored_from_crash
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_is_draft_dirty(ed: *const QdEditor) -> bool {
    if ed.is_null() {
        return false;
    }
    (*ed).inner.is_draft_dirty()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_tick_draft(ed: *mut QdEditor, debounce_ms: u64) -> bool {
    if ed.is_null() {
        return false;
    }
    (*ed).inner.tick_draft(debounce_ms)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_line_count(ed: *const QdEditor) -> usize {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.line_count()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_is_empty(ed: *const QdEditor) -> bool {
    if ed.is_null() {
        return true;
    }
    (*ed).inner.is_empty()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_font_size(ed: *const QdEditor) -> f32 {
    if ed.is_null() {
        return 16.0;
    }
    (*ed).inner.font_size
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_caret_count(ed: *const QdEditor) -> usize {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.selections.ranges.len()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_has_selection(ed: *const QdEditor) -> bool {
    if ed.is_null() {
        return false;
    }
    (*ed).inner.selections.ranges.iter().any(|s| !s.is_empty())
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_primary_pos(
    ed: *const QdEditor,
    out_line: *mut usize,
    out_utf16_col: *mut u32,
) -> bool {
    if ed.is_null() {
        return false;
    }
    let e = &(*ed).inner;
    let p = e.selections.primary_sel();
    let line = e.buffer.byte_to_line(p.head);
    let ls = e.buffer.line_start_byte(line);
    let col = e.buffer.byte_to_utf16(p.head).saturating_sub(e.buffer.byte_to_utf16(ls)) as u32;
    if !out_line.is_null() {
        *out_line = line;
    }
    if !out_utf16_col.is_null() {
        *out_utf16_col = col;
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_line_utf16_range(
    ed: *const QdEditor,
    line: usize,
    out_start_u16: *mut usize,
    out_len_u16: *mut usize,
) -> bool {
    if ed.is_null() {
        return false;
    }
    let Some((start, len)) = (*ed).inner.buffer.line_utf16_range(line) else {
        return false;
    };
    if !out_start_u16.is_null() {
        *out_start_u16 = start;
    }
    if !out_len_u16.is_null() {
        *out_len_u16 = len;
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_utf16_to_line(ed: *const QdEditor, utf16_offset: usize) -> usize {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.buffer.utf16_to_line(utf16_offset)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_carets_get(
    ed: *const QdEditor,
    out: *mut QdCaretPos,
    capacity: usize,
) -> usize {
    if ed.is_null() {
        return 0;
    }
    let e = &(*ed).inner;
    let total = e.selections.ranges.len();
    if out.is_null() || capacity == 0 {
        return total;
    }
    let n = total.min(capacity);
    for (i, sel) in e.selections.ranges.iter().take(n).enumerate() {
        let line = e.buffer.byte_to_line(sel.head);
        let ls = e.buffer.line_start_byte(line);
        let col = e
            .buffer
            .byte_to_utf16(sel.head)
            .saturating_sub(e.buffer.byte_to_utf16(ls)) as u32;
        *out.add(i) = QdCaretPos {
            line,
            utf16_col: col,
            _pad: 0,
            sticky_x: sel.sticky_x.unwrap_or(0.0) as f64,
            has_sticky_x: sel.sticky_x.is_some(),
            is_primary: i == e.selections.primary,
            _pad2: [0; 6],
        };
    }
    n
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_apply_vertical_targets(
    ed: *mut QdEditor,
    lines: *const usize,
    utf16_cols: *const u32,
    sticky_xs: *const f64,
    count: usize,
    extend: bool,
) -> u32 {
    if ed.is_null() || lines.is_null() || utf16_cols.is_null() || count == 0 {
        return 0;
    }
    let e = &mut (*ed).inner;
    let n = count.min(e.selections.ranges.len());
    let mut next = Vec::with_capacity(n);
    for i in 0..n {
        let line = (*lines.add(i)).min(e.buffer.line_count().saturating_sub(1));
        let col = *utf16_cols.add(i) as usize;
        let sticky = if sticky_xs.is_null() {
            None
        } else {
            Some(*sticky_xs.add(i) as f32)
        };
        let r = e.buffer.line_content_bytes(line);
        let base_u16 = e.buffer.byte_to_utf16(r.start);
        let head = e
            .buffer
            .clamp_to_grapheme(e.buffer.utf16_to_byte(base_u16 + col))
            .clamp(r.start, r.end);
        let prev = e.selections.ranges[i];
        let anchor = if extend { prev.anchor } else { head };
        next.push(Selection::with_sticky(anchor, head, sticky));
    }
    e.selections = SelectionSet::from_ranges(next, e.selections.primary);
    quill_core::DIRTY_SELECTION
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_get_mode(ed: *const QdEditor) -> u8 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.mode() as u8
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_set_mode(ed: *mut QdEditor, mode: u8) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.set_mode(LanguageMode::from_u8(mode))
}

#[no_mangle]
pub extern "C" fn qd_mode_count() -> usize {
    LanguageMode::COUNT
}

#[no_mangle]
pub extern "C" fn qd_mode_name(mode: u8) -> *const c_char {
    // Leak static CString table once per call is avoided via match of static NUL-terminated bytes.
    let bytes: &'static [u8] = match LanguageMode::from_u8(mode) {
        LanguageMode::Auto => b"\xE8\x87\xAA\xE5\x8A\xA8\0",
        LanguageMode::Plain => b"\xE7\xBA\xAF\xE6\x96\x87\xE6\x9C\xAC\0",
        LanguageMode::Web => b"JS / TS\0",
        LanguageMode::Python => b"Python\0",
        LanguageMode::Go => b"Go\0",
        LanguageMode::Rust => b"Rust\0",
        LanguageMode::Swift => b"Swift\0",
        LanguageMode::Cpp => b"C / C++\0",
        LanguageMode::Java => b"Java / C#\0",
        LanguageMode::Shell => b"Shell\0",
        LanguageMode::Sql => b"SQL\0",
        LanguageMode::Json => b"JSON\0",
        LanguageMode::Yaml => b"YAML\0",
        LanguageMode::Html => b"HTML\0",
        LanguageMode::Css => b"CSS\0",
    };
    bytes.as_ptr() as *const c_char
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_insert_utf16(
    ed: *mut QdEditor,
    utf16: *const u16,
    len: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let slice = utf16_arg(utf16, len);
    let text = String::from_utf16_lossy(slice);
    (*ed).inner.insert_text(&text)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_insert_utf8(
    ed: *mut QdEditor,
    utf8: *const c_char,
    len: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.insert_text(utf8_arg(utf8, len))
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_paste_utf8(
    ed: *mut QdEditor,
    utf8: *const c_char,
    len: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.paste(utf8_arg(utf8, len))
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_set_text_utf8(
    ed: *mut QdEditor,
    utf8: *const c_char,
    len: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let e = &mut (*ed).inner;
    let text = utf8_arg(utf8, len);
    let end = e.buffer.len_bytes();
    e.selections = SelectionSet::from_range(0, end);
    if text.is_empty() {
        e.command(Command::Backspace)
    } else {
        e.paste(text)
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_set_selection_utf16(
    ed: *mut QdEditor,
    start_u16: usize,
    len_u16: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let e = &mut (*ed).inner;
    let s = e.buffer.clamp_to_grapheme(e.buffer.utf16_to_byte(start_u16));
    let end = e
        .buffer
        .clamp_to_grapheme(e.buffer.utf16_to_byte(start_u16.saturating_add(len_u16)));
    e.ime.take_clear();
    e.selections = SelectionSet::from_range(s, end);
    quill_core::DIRTY_SELECTION
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_command(ed: *mut QdEditor, cmd: u32) -> u32 {
    if ed.is_null() {
        return 0;
    }
    match Command::from_u32(cmd) {
        Some(c) => (*ed).inner.command(c),
        None => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_set_cursor(
    ed: *mut QdEditor,
    line: usize,
    utf16_col: u32,
    extend: bool,
    add: bool,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed)
        .inner
        .set_cursor_at_line_utf16(line, utf16_col as usize, extend, add)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_select_word_at(
    ed: *mut QdEditor,
    line: usize,
    utf16_col: u32,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed)
        .inner
        .select_word_at_line_utf16(line, utf16_col as usize)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_select_line_at(ed: *mut QdEditor, line: usize) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.select_line_at(line)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_ime_set_marked_utf16(
    ed: *mut QdEditor,
    utf16: *const u16,
    len: usize,
    sel_start: usize,
    sel_len: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let slice = utf16_arg(utf16, len);
    (*ed)
        .inner
        .ime_set_marked_utf16(slice, sel_start, sel_len)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_ime_commit_utf16(
    ed: *mut QdEditor,
    utf16: *const u16,
    len: usize,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let text = String::from_utf16_lossy(utf16_arg(utf16, len));
    (*ed).inner.ime_commit(&text)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_ime_cancel(ed: *mut QdEditor) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.ime_cancel()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_ime_state(ed: *const QdEditor, out: *mut QdImeState) {
    if ed.is_null() || out.is_null() {
        return;
    }
    let e = &(*ed).inner;
    let virt_len = e.ime.virtual_utf16_len(&e.buffer, &e.selections);
    let sel = e.ime.virtual_primary_selection_utf16(&e.buffer, &e.selections);
    let marked = e.ime.virtual_marked_range_utf16(&e.buffer, &e.selections);
    *out = QdImeState {
        is_composing: e.ime.is_composing(),
        has_marked: marked.is_some(),
        _pad: [0; 6],
        virtual_utf16_len: virt_len,
        sel_start_u16: sel.start,
        sel_len_u16: sel.end.saturating_sub(sel.start),
        marked_start_u16: marked.as_ref().map(|r| r.start).unwrap_or(0),
        marked_len_u16: marked
            .as_ref()
            .map(|r| r.end.saturating_sub(r.start))
            .unwrap_or(0),
    };
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_virtual_utf16_slice_utf8(
    ed: *const QdEditor,
    start_u16: usize,
    end_u16: usize,
    out_len: *mut usize,
) -> *mut c_char {
    if ed.is_null() {
        return ptr::null_mut();
    }
    let e = &(*ed).inner;
    let s = e
        .ime
        .virtual_utf16_slice(&e.buffer, &e.selections, start_u16, end_u16);
    alloc_c_string(s, out_len)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_line_version(
    ed: *const QdEditor,
    line_index: usize,
) -> u64 {
    if ed.is_null() {
        return 0;
    }
    let e = &(*ed).inner;
    if line_index >= e.line_count() {
        return 0;
    }
    e.line_version(line_index)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_line_overlays(
    ed: *mut QdEditor,
    line_index: usize,
    out: *mut QdLineOverlays,
) -> bool {
    if ed.is_null() || out.is_null() {
        return false;
    }
    let qd = &mut *ed;
    if line_index >= qd.inner.line_count() {
        *out = QdLineOverlays {
            selections: ptr::null(),
            selections_len: 0,
            search_matches: ptr::null(),
            search_matches_len: 0,
            carets: ptr::null(),
            carets_len: 0,
        };
        return false;
    }
    let sc = &mut qd.overlay_scratch;
    qd.inner.line_overlays(
        line_index,
        &mut sc.selections,
        &mut sc.raw_matches,
        &mut sc.raw_carets,
    );

    sc.matches.clear();
    for &(range, is_active) in &sc.raw_matches {
        sc.matches.push(QdSearchMatch { range, is_active });
    }

    sc.comp_strings.clear();
    sc.carets.clear();
    for c in &sc.raw_carets {
        if let Some(ref text) = c.composition_text {
            sc.comp_strings.push(text.clone());
        }
    }
    let mut comp_idx = 0usize;
    for c in &sc.raw_carets {
        let (ptr_c, len_c) = if c.composition_text.is_some() {
            let s = &sc.comp_strings[comp_idx];
            comp_idx += 1;
            (s.as_ptr() as *const c_char, s.len() as u32)
        } else {
            (ptr::null(), 0)
        };
        sc.carets.push(QdCaretView {
            utf16_col: c.utf16_col,
            is_primary: c.is_primary,
            _pad: [0; 3],
            composition_utf8: ptr_c,
            composition_len: len_c,
            comp_sel_start_u16: c.composition_sel_utf16.start as u32,
            comp_sel_len_u16: c
                .composition_sel_utf16
                .end
                .saturating_sub(c.composition_sel_utf16.start) as u32,
        });
    }

    *out = QdLineOverlays {
        selections: if sc.selections.is_empty() {
            ptr::null()
        } else {
            sc.selections.as_ptr()
        },
        selections_len: sc.selections.len(),
        search_matches: if sc.matches.is_empty() {
            ptr::null()
        } else {
            sc.matches.as_ptr()
        },
        search_matches_len: sc.matches.len(),
        carets: if sc.carets.is_empty() {
            ptr::null()
        } else {
            sc.carets.as_ptr()
        },
        carets_len: sc.carets.len(),
    };
    true
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_line_snapshot(
    ed: *const QdEditor,
    line_index: usize,
    out: *mut QdLineView,
) -> bool {
    if ed.is_null() || out.is_null() {
        return false;
    }
    let e = &(*ed).inner;
    if line_index >= e.line_count() {
        return false;
    }
    let snap = e.line_snapshot(line_index);
    let search_matches: Vec<QdSearchMatch> = snap
        .search_matches
        .into_iter()
        .map(|(range, is_active)| QdSearchMatch { range, is_active })
        .collect();

    let mut comp_strings = Vec::new();
    let mut carets = Vec::with_capacity(snap.carets.len());
    for c in &snap.carets {
        if let Some(ref text) = c.composition_text {
            comp_strings.push(text.clone());
        }
    }
    let mut comp_idx = 0usize;
    for c in snap.carets {
        let (ptr_c, len_c) = if c.composition_text.is_some() {
            let s = &comp_strings[comp_idx];
            comp_idx += 1;
            (s.as_ptr() as *const c_char, s.len() as u32)
        } else {
            (ptr::null(), 0)
        };
        carets.push(QdCaretView {
            utf16_col: c.utf16_col,
            is_primary: c.is_primary,
            _pad: [0; 3],
            composition_utf8: ptr_c,
            composition_len: len_c,
            comp_sel_start_u16: c.composition_sel_utf16.start as u32,
            comp_sel_len_u16: c
                .composition_sel_utf16
                .end
                .saturating_sub(c.composition_sel_utf16.start) as u32,
        });
    }

    let owned = Box::new(OwnedLineData {
        text: snap.text,
        runs: snap.runs,
        selections: snap.selections,
        search_matches,
        _comp_strings: comp_strings,
        carets,
    });

    *out = QdLineView {
        line_index: snap.line_index,
        text_utf8: owned.text.as_ptr() as *const c_char,
        text_len: owned.text.len(),
        utf16_len: snap.utf16_len,
        is_mono_line: snap.is_mono_line,
        _pad: [0; 3],
        runs: owned.runs.as_ptr(),
        runs_len: owned.runs.len(),
        selections: owned.selections.as_ptr(),
        selections_len: owned.selections.len(),
        search_matches: owned.search_matches.as_ptr(),
        search_matches_len: owned.search_matches.len(),
        carets: owned.carets.as_ptr(),
        carets_len: owned.carets.len(),
        _opaque: Box::into_raw(owned) as *mut c_void,
    };
    true
}

#[no_mangle]
pub unsafe extern "C" fn qd_line_view_free(view: *mut QdLineView) {
    if view.is_null() {
        return;
    }
    let opaque = (*view)._opaque as *mut OwnedLineData;
    if !opaque.is_null() {
        drop(Box::from_raw(opaque));
    }
    (*view)._opaque = ptr::null_mut();
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_copy_selection_utf8(
    ed: *const QdEditor,
    out_len: *mut usize,
) -> *mut c_char {
    if ed.is_null() {
        return ptr::null_mut();
    }
    alloc_c_string((*ed).inner.copy_selection_text(), out_len)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_cut_utf8(
    ed: *mut QdEditor,
    out_dirty: *mut u32,
    out_len: *mut usize,
) -> *mut c_char {
    if ed.is_null() {
        return ptr::null_mut();
    }
    let (text, dirty) = (*ed).inner.cut_selection_text();
    if !out_dirty.is_null() {
        *out_dirty = dirty;
    }
    alloc_c_string(text, out_len)
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_export_utf8(
    ed: *const QdEditor,
    crlf: bool,
    out_len: *mut usize,
) -> *mut c_char {
    if ed.is_null() {
        return ptr::null_mut();
    }
    alloc_c_string((*ed).inner.export_all(crlf), out_len)
}

#[no_mangle]
pub unsafe extern "C" fn qd_string_free(ptr: *mut c_char, len: usize) {
    if ptr.is_null() {
        return;
    }
    let slice_ptr = ptr::slice_from_raw_parts_mut(ptr as *mut u8, len);
    drop(Box::from_raw(slice_ptr));
}

fn fill_stats(src: quill_core::SearchStats, out: *mut QdSearchStats) {
    if !out.is_null() {
        unsafe {
            *out = QdSearchStats {
                count: src.count,
                active_index: src.active_index,
                invalid_regex: src.invalid_regex,
                _pad: [0; 3],
            };
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_find(
    ed: *mut QdEditor,
    query_utf8: *const c_char,
    flags: u32,
    out: *mut QdSearchStats,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let opts = SearchOptions {
        case_sensitive: flags & 1 != 0,
        regex: flags & 2 != 0,
        whole_word: flags & 4 != 0,
    };
    let (dirty, stats) = (*ed).inner.find(cstr_arg(query_utf8), opts);
    fill_stats(stats, out);
    dirty
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_find_step(
    ed: *mut QdEditor,
    forward: bool,
    out: *mut QdSearchStats,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let (dirty, stats) = (*ed).inner.find_step(forward);
    fill_stats(stats, out);
    dirty
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_replace_current(
    ed: *mut QdEditor,
    replacement_utf8: *const c_char,
    out: *mut QdSearchStats,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let (dirty, stats) = (*ed).inner.replace_current(cstr_arg(replacement_utf8));
    fill_stats(stats, out);
    dirty
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_replace_all(
    ed: *mut QdEditor,
    replacement_utf8: *const c_char,
    out: *mut QdSearchStats,
) -> u32 {
    if ed.is_null() {
        return 0;
    }
    let (dirty, stats) = (*ed).inner.replace_all(cstr_arg(replacement_utf8));
    fill_stats(stats, out);
    dirty
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_clear_search(ed: *mut QdEditor) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.clear_search()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_run_json(ed: *mut QdEditor, op: u8) -> QdJsonResult {
    let empty = QdJsonResult {
        status: 3,
        error_kind: 0,
        is_selection: false,
        pretty: false,
        _pad: 0,
        line: 1,
        column: 1,
        byte_offset: 0,
        dirty: 0,
        _pad2: 0,
    };
    if ed.is_null() {
        return empty;
    }
    let jop = match op {
        0 => JsonOp::Pretty,
        1 => JsonOp::Compact,
        _ => JsonOp::Validate,
    };
    let (dirty, outcome) = (*ed).inner.run_json(jop);
    match outcome {
        JsonActionResult::Applied {
            is_selection,
            pretty,
        } => QdJsonResult {
            status: 0,
            is_selection,
            pretty,
            dirty,
            ..empty
        },
        JsonActionResult::AlreadyFormatted {
            is_selection,
            pretty,
        } => QdJsonResult {
            status: 1,
            is_selection,
            pretty,
            dirty,
            ..empty
        },
        JsonActionResult::Valid { is_selection } => QdJsonResult {
            status: 2,
            is_selection,
            dirty,
            ..empty
        },
        JsonActionResult::Error {
            is_selection,
            error,
        } => QdJsonResult {
            status: 3,
            error_kind: error.kind as u8,
            is_selection,
            line: error.line,
            column: error.column,
            byte_offset: error.byte_offset,
            dirty,
            ..empty
        },
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_jump_to_json_error(ed: *mut QdEditor) -> u32 {
    if ed.is_null() {
        return 0;
    }
    (*ed).inner.jump_to_json_error()
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_run_sql(ed: *mut QdEditor, op: u8) -> QdSqlResult {
    let empty = QdSqlResult {
        status: 2,
        is_selection: false,
        pretty: op == 0,
        _pad: 0,
        dirty: 0,
    };
    if ed.is_null() {
        return empty;
    }
    let sop = if op == 0 {
        SqlOp::Pretty
    } else {
        SqlOp::Compact
    };
    let (dirty, outcome) = (*ed).inner.run_sql(sop);
    match outcome {
        SqlActionResult::Applied {
            is_selection,
            pretty,
        } => QdSqlResult {
            status: 0,
            is_selection,
            pretty,
            _pad: 0,
            dirty,
        },
        SqlActionResult::AlreadyFormatted {
            is_selection,
            pretty,
        } => QdSqlResult {
            status: 1,
            is_selection,
            pretty,
            _pad: 0,
            dirty,
        },
        SqlActionResult::Empty { is_selection } => QdSqlResult {
            status: 2,
            is_selection,
            pretty: op == 0,
            _pad: 0,
            dirty,
        },
        SqlActionResult::TooLarge { is_selection } => QdSqlResult {
            status: 3,
            is_selection,
            pretty: op == 0,
            _pad: 0,
            dirty,
        },
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_editor_should_format_as_sql(ed: *const QdEditor) -> bool {
    if ed.is_null() {
        return false;
    }
    (*ed).inner.should_format_as_sql()
}

#[no_mangle]
pub extern "C" fn qd_theme_palette(dark: bool) -> ThemePalette {
    ThemePalette::for_mode(dark)
}

#[no_mangle]
pub extern "C" fn qd_hotkey_validate(spec: QdHotkeySpec) -> bool {
    HotkeySpec::new(spec.modifiers, spec.key_code).is_valid()
}

#[no_mangle]
pub unsafe extern "C" fn qd_hotkey_format(
    spec: QdHotkeySpec,
    mac_symbols: bool,
    out_len: *mut usize,
) -> *mut c_char {
    let s = HotkeySpec::new(spec.modifiers, spec.key_code).format(mac_symbols);
    alloc_c_string(s, out_len)
}

#[repr(C)]
pub struct QdUpdateInfo {
    pub status: u8,
    pub is_installer: bool,
    pub _pad: [u8; 6],
    pub asset_size: u64,
    pub latest_version: *const c_char,
    pub release_name: *const c_char,
    pub notes: *const c_char,
    pub html_url: *const c_char,
    pub asset_name: *const c_char,
    pub asset_url: *const c_char,
    pub checksums_url: *const c_char,
    pub error_message: *const c_char,
    pub _opaque: *mut c_void,
}

#[allow(dead_code)]
struct OwnedUpdateInfo {
    latest_version: Option<CString>,
    release_name: Option<CString>,
    notes: Option<CString>,
    html_url: Option<CString>,
    asset_name: Option<CString>,
    asset_url: Option<CString>,
    checksums_url: Option<CString>,
    error_message: Option<CString>,
}

fn opt_cstring(s: Option<&str>) -> Option<CString> {
    s.and_then(|v| CString::new(v.replace('\0', "")).ok())
}

fn cstr_ptr(opt: &Option<CString>) -> *const c_char {
    opt.as_ref().map_or(ptr::null(), |c| c.as_ptr())
}

fn zero_update_info() -> QdUpdateInfo {
    QdUpdateInfo {
        status: 2,
        is_installer: false,
        _pad: [0; 6],
        asset_size: 0,
        latest_version: ptr::null(),
        release_name: ptr::null(),
        notes: ptr::null(),
        html_url: ptr::null(),
        asset_name: ptr::null(),
        asset_url: ptr::null(),
        checksums_url: ptr::null(),
        error_message: ptr::null(),
        _opaque: ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_update_parse_release(
    json_utf8: *const c_char,
    json_len: usize,
    current_version_utf8: *const c_char,
    target: u8,
    out: *mut QdUpdateInfo,
) -> bool {
    if out.is_null() {
        return false;
    }
    *out = zero_update_info();

    let set_err = |msg: &str, out: *mut QdUpdateInfo| {
        let owned = Box::new(OwnedUpdateInfo {
            latest_version: None,
            release_name: None,
            notes: None,
            html_url: None,
            asset_name: None,
            asset_url: None,
            checksums_url: None,
            error_message: opt_cstring(Some(msg)),
        });
        (*out).status = 2;
        (*out).error_message = cstr_ptr(&owned.error_message);
        (*out)._opaque = Box::into_raw(owned) as *mut c_void;
    };

    if json_utf8.is_null() || json_len == 0 || current_version_utf8.is_null() {
        set_err("更新检查参数无效", out);
        return false;
    }
    let Some(update_target) = UpdateTarget::from_u8(target) else {
        set_err("不支持的更新平台标识", out);
        return false;
    };
    let json_bytes = slice::from_raw_parts(json_utf8 as *const u8, json_len);
    let Ok(json_str) = std::str::from_utf8(json_bytes) else {
        set_err("更新响应不是有效的 UTF-8 文本", out);
        return false;
    };
    let Ok(current_version) = CStr::from_ptr(current_version_utf8).to_str() else {
        set_err("当前版本号编码无效", out);
        return false;
    };

    match parse_github_release(json_str, update_target) {
        Ok(info) => {
            let has_update = is_newer_version(current_version, &info.version);
            let owned = Box::new(OwnedUpdateInfo {
                latest_version: opt_cstring(Some(&info.version)),
                release_name: opt_cstring(Some(&info.release_name)),
                notes: opt_cstring(Some(&info.notes)),
                html_url: opt_cstring(Some(&info.html_url)),
                asset_name: opt_cstring(info.asset_name.as_deref()),
                asset_url: opt_cstring(info.asset_url.as_deref()),
                checksums_url: opt_cstring(info.checksums_url.as_deref()),
                error_message: None,
            });
            *out = QdUpdateInfo {
                status: if has_update { 1 } else { 0 },
                is_installer: info.is_installer,
                _pad: [0; 6],
                asset_size: info.asset_size,
                latest_version: cstr_ptr(&owned.latest_version),
                release_name: cstr_ptr(&owned.release_name),
                notes: cstr_ptr(&owned.notes),
                html_url: cstr_ptr(&owned.html_url),
                asset_name: cstr_ptr(&owned.asset_name),
                asset_url: cstr_ptr(&owned.asset_url),
                checksums_url: cstr_ptr(&owned.checksums_url),
                error_message: ptr::null(),
                _opaque: Box::into_raw(owned) as *mut c_void,
            };
            true
        }
        Err(err) => {
            set_err(&err, out);
            false
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_update_info_free(info: *mut QdUpdateInfo) {
    if info.is_null() {
        return;
    }
    if !(*info)._opaque.is_null() {
        let _ = Box::from_raw((*info)._opaque as *mut OwnedUpdateInfo);
    }
    *info = zero_update_info();
}

#[no_mangle]
pub unsafe extern "C" fn qd_update_is_trusted_url(url_utf8: *const c_char) -> bool {
    if url_utf8.is_null() {
        return false;
    }
    CStr::from_ptr(url_utf8)
        .to_str()
        .map(is_trusted_download_url)
        .unwrap_or(false)
}

#[no_mangle]
pub extern "C" fn qd_update_should_auto_check(last_check_epoch: u64, now_epoch: u64) -> bool {
    should_auto_check(last_check_epoch, now_epoch)
}

#[no_mangle]
pub unsafe extern "C" fn qd_update_lookup_sha256(
    sums_utf8: *const c_char,
    sums_len: usize,
    filename_utf8: *const c_char,
    out_len: *mut usize,
) -> *mut c_char {
    if !out_len.is_null() {
        *out_len = 0;
    }
    if sums_utf8.is_null() || sums_len == 0 || filename_utf8.is_null() {
        return ptr::null_mut();
    }
    let bytes = slice::from_raw_parts(sums_utf8 as *const u8, sums_len);
    let Ok(sums) = std::str::from_utf8(bytes) else {
        return ptr::null_mut();
    };
    let Ok(filename) = CStr::from_ptr(filename_utf8).to_str() else {
        return ptr::null_mut();
    };
    match parse_sha256sums(sums, filename) {
        Some(hex) => alloc_c_string(hex, out_len),
        None => ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn qd_update_verify_file_sha256(
    file_path_utf8: *const c_char,
    expected_hex_utf8: *const c_char,
) -> i32 {
    if file_path_utf8.is_null() || expected_hex_utf8.is_null() {
        return -1;
    }
    let Ok(path_str) = CStr::from_ptr(file_path_utf8).to_str() else {
        return -1;
    };
    let Ok(expected) = CStr::from_ptr(expected_hex_utf8).to_str() else {
        return -1;
    };
    match verify_file_sha256(Path::new(path_str), expected) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }
}
