use std::ops::Range;

use crate::buffer::TextBuffer;
use crate::highlight::HighlightSnapshot;
use crate::ime::ImeState;
use crate::search::SearchState;
use crate::selection::SelectionSet;
use crate::theme::{FontClass, StyleId, RUN_FLAG_ERROR_SQUIGGLE};

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyleRun {
    pub start_utf16: u32,
    pub len_utf16: u32,
    pub style_id: StyleId,
    pub font_class: FontClass,
    pub flags: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utf16Range {
    pub start: u32,
    pub len: u32,
}

#[derive(Debug, Clone)]
pub struct CaretOverlay {
    pub utf16_col: u32,
    pub is_primary: bool,
    pub composition_text: Option<String>,
    pub composition_sel_utf16: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct LineSnapshot {
    pub line_index: usize,
    pub text: String,
    pub utf16_len: u32,
    pub is_mono_line: bool,
    pub runs: Vec<StyleRun>,
    pub selections: Vec<Utf16Range>,
    pub search_matches: Vec<(Utf16Range, bool)>,
    pub carets: Vec<CaretOverlay>,
}

/// Builds a renderable snapshot for a single logical line without copying the full document.
#[allow(clippy::too_many_arguments)]
pub fn build_line_snapshot(
    buf: &TextBuffer,
    sels: &SelectionSet,
    ime: &ImeState,
    highlight: &HighlightSnapshot,
    search: &SearchState,
    error_range: Option<&Range<usize>>,
    line_index: usize,
    default_mono: bool,
) -> LineSnapshot {
    let line_bytes = buf.line_content_bytes(line_index);
    let line_full = buf.line_full_bytes(line_index);
    let text = buf.rope().byte_slice(line_bytes.clone()).to_string();
    let utf16_len = text.encode_utf16().count() as u32;
    let line_start_u16 = buf.byte_to_utf16(line_bytes.start);

    // Helper: byte offset inside this line -> local UTF-16 column.
    let to_col = |byte: usize| -> u32 {
        let clamped = byte.clamp(line_bytes.start, line_bytes.end);
        let u16_pos = buf.byte_to_utf16(clamped);
        u16_pos.saturating_sub(line_start_u16) as u32
    };

    // Style runs
    let mut runs = Vec::new();
    let is_mono_line = default_mono
        || highlight.blocks.iter().any(|b| {
            !matches!(b.kind, crate::segment::BlockKind::Prose)
                && b.range.start <= line_bytes.start
                && line_bytes.end <= b.range.end
        });
    for sp in highlight.spans_in_range(line_bytes.clone()) {
        let s = to_col(sp.start);
        let e = to_col(sp.end);
        if e <= s {
            continue;
        }
        runs.push(StyleRun {
            start_utf16: s,
            len_utf16: e - s,
            style_id: sp.style,
            font_class: sp.font,
            flags: sp.flags,
        });
    }

    // Apply JSON error squiggle overlay if it intersects this line.
    if let Some(err) = error_range {
        if err.start < line_full.end && err.end > line_bytes.start {
            let es = to_col(err.start);
            let mut ee = to_col(err.end);
            if ee == es && es < utf16_len {
                ee = es + 1;
            }
            if ee > es {
                runs.push(StyleRun {
                    start_utf16: es,
                    len_utf16: ee - es,
                    style_id: StyleId::Error,
                    font_class: if default_mono {
                        FontClass::Mono
                    } else {
                        FontClass::Prose
                    },
                    flags: RUN_FLAG_ERROR_SQUIGGLE,
                });
            }
        }
    }

    // Selections intersecting this line (include trailing newline highlight if spanned).
    let mut selections = Vec::new();
    for sel in &sels.ranges {
        if sel.is_empty() {
            continue;
        }
        let s = sel.start();
        let e = sel.end();
        if e <= line_bytes.start || s >= line_full.end {
            continue;
        }
        let col_s = to_col(s);
        let col_e = if e > line_bytes.end {
            utf16_len
        } else {
            to_col(e)
        };
        if col_e > col_s {
            selections.push(Utf16Range {
                start: col_s,
                len: col_e - col_s,
            });
        }
    }

    // Search matches intersecting this line.
    let mut search_matches = Vec::new();
    for (mr, is_active) in search.matches_in_range(line_bytes.clone()) {
        let col_s = to_col(mr.start);
        let col_e = to_col(mr.end);
        if col_e > col_s {
            search_matches.push((
                Utf16Range {
                    start: col_s,
                    len: col_e - col_s,
                },
                is_active,
            ));
        }
    }

    // Carets on this line (plus mirrored IME composition preview!).
    let mut carets = Vec::new();
    for (idx, sel) in sels.ranges.iter().enumerate() {
        let head = sel.head;
        let on_line = head >= line_bytes.start && head <= line_bytes.end;
        if !on_line {
            continue;
        }
        let is_primary = idx == sels.primary;
        let (comp_text, comp_sel) = if let Some(ref comp) = ime.composition {
            (Some(comp.text.clone()), comp.selected_utf16())
        } else {
            (None, 0..0)
        };
        carets.push(CaretOverlay {
            utf16_col: to_col(head),
            is_primary,
            composition_text: comp_text,
            composition_sel_utf16: comp_sel,
        });
    }

    LineSnapshot {
        line_index,
        text,
        utf16_len,
        is_mono_line,
        runs,
        selections,
        search_matches,
        carets,
    }
}
