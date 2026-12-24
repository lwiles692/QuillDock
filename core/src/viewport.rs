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

#[inline]
fn is_line_mono(highlight: &HighlightSnapshot, line_bytes: &Range<usize>, default_mono: bool) -> bool {
    if default_mono {
        return true;
    }
    let idx = highlight
        .blocks
        .partition_point(|b| b.range.end <= line_bytes.start);
    highlight.blocks.get(idx).is_some_and(|b| {
        !matches!(b.kind, crate::segment::BlockKind::Prose)
            && b.range.start <= line_bytes.start
            && line_bytes.end <= b.range.end
    })
}

/// Computes a fast, zero-allocation 64-bit fingerprint of a line's text, base font class,
/// syntax highlight spans, and JSON error underline range so UI renderers can skip FFI string
/// copies and CoreText/DirectWrite typesetting whenever a cached line layout is still valid.
pub fn compute_line_version(
    buf: &TextBuffer,
    highlight: &HighlightSnapshot,
    error_range: Option<&Range<usize>>,
    line_index: usize,
    default_mono: bool,
) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    #[inline]
    fn mix_u64(mut h: u64, v: u64) -> u64 {
        h ^= v;
        h.wrapping_mul(FNV_PRIME)
    }

    let (line_bytes, line_full) = buf.line_byte_ranges(line_index);
    let mono = is_line_mono(highlight, &line_bytes, default_mono);
    let mut h = mix_u64(FNV_OFFSET, (line_bytes.end - line_bytes.start) as u64);
    h = mix_u64(h, u64::from(mono));

    let slice = buf.rope().byte_slice(line_bytes.clone());
    for chunk in slice.chunks() {
        let bytes = chunk.as_bytes();
        let mut i = 0usize;
        while i + 8 <= bytes.len() {
            let word = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
            h = mix_u64(h, word);
            i += 8;
        }
        while i < bytes.len() {
            h ^= bytes[i] as u64;
            h = h.wrapping_mul(FNV_PRIME);
            i += 1;
        }
    }

    for sp in highlight.spans_in_range(line_bytes.clone()) {
        let s = sp.start.clamp(line_bytes.start, line_bytes.end) - line_bytes.start;
        let e = sp.end.clamp(line_bytes.start, line_bytes.end) - line_bytes.start;
        if e > s {
            let packed = ((s as u64) << 32)
                | ((e as u64) << 16)
                | ((sp.style as u64) << 8)
                | ((sp.font as u64) << 4)
                | (sp.flags as u64);
            h = mix_u64(h, packed);
        }
    }

    if let Some(err) = error_range {
        if err.start < line_full.end && err.end > line_bytes.start {
            let es = err.start.clamp(line_bytes.start, line_bytes.end) - line_bytes.start;
            let ee = err.end.clamp(line_bytes.start, line_bytes.end) - line_bytes.start;
            h = mix_u64(h, 0xE220_0000_0000_0000 | ((es as u64) << 24) | (ee as u64));
        }
    }

    // Reserve 0 as "uninitialized / invalid".
    if h == 0 { 1 } else { h }
}

/// Builds a renderable snapshot for a single logical line without copying the full document
/// and with zero Rope UTF-16 B-tree walks (`O(log B + log C + log M + spans_on_line)`).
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
    let (line_bytes, line_full) = buf.line_byte_ranges(line_index);
    let text = buf.with_byte_slice(line_bytes.clone(), |s| s.to_string());
    let is_ascii = text.is_ascii();
    let utf16_len = if is_ascii {
        text.len() as u32
    } else {
        text.encode_utf16().count() as u32
    };

    // Fast local byte offset -> local UTF-16 column using `text` directly (zero Rope B-tree traversals!).
    let to_col = |byte: usize| -> u32 {
        let rel = byte.clamp(line_bytes.start, line_bytes.end) - line_bytes.start;
        if is_ascii || rel == 0 {
            rel as u32
        } else if rel >= text.len() {
            utf16_len
        } else {
            let mut b = rel;
            while b > 0 && !text.is_char_boundary(b) {
                b -= 1;
            }
            text[..b].encode_utf16().count() as u32
        }
    };

    let is_mono_line = is_line_mono(highlight, &line_bytes, default_mono);
    let raw_spans = highlight.spans_in_range(line_bytes.clone());
    let mut runs = Vec::with_capacity(raw_spans.len());
    for sp in raw_spans {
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

    // Binary search selections & carets intersecting this line in O(log C)!
    let mut selections = Vec::new();
    let mut carets = Vec::new();
    let first_sel = sels.ranges.partition_point(|s| s.end() < line_bytes.start);
    let comp_info = ime
        .composition
        .as_ref()
        .map(|c| (c.text.clone(), c.selected_utf16()));

    for (rel_idx, sel) in sels.ranges[first_sel..].iter().enumerate() {
        let s = sel.start();
        let e = sel.end();
        if s > line_full.end {
            break;
        }
        if !sel.is_empty() && e > line_bytes.start && s < line_full.end {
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
        let head = sel.head;
        if head >= line_bytes.start && head <= line_bytes.end {
            let idx = first_sel + rel_idx;
            let (comp_text, comp_sel) = match &comp_info {
                Some((t, r)) => (Some(t.clone()), r.clone()),
                None => (None, 0..0),
            };
            carets.push(CaretOverlay {
                utf16_col: to_col(head),
                is_primary: idx == sels.primary,
                composition_text: comp_text,
                composition_sel_utf16: comp_sel,
            });
        }
    }

    // Zero-allocation search match lookup via binary-searched slice!
    let (match_slice, match_base) = search.matches_in_range_slice(line_bytes.clone());
    let mut search_matches = Vec::with_capacity(match_slice.len());
    for (i, mr) in match_slice.iter().enumerate() {
        let col_s = to_col(mr.start);
        let col_e = to_col(mr.end);
        if col_e > col_s {
            search_matches.push((
                Utf16Range {
                    start: col_s,
                    len: col_e - col_s,
                },
                search.active == Some(match_base + i),
            ));
        }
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

/// Populates dynamic per-line overlays (`selections`, `search_matches`, `carets`) without allocating
/// line `text` or `StyleRun`s — used when the UI's text layout cache already holds `line_index`.
#[allow(clippy::too_many_arguments)]
pub fn build_line_overlays(
    buf: &TextBuffer,
    sels: &SelectionSet,
    ime: &ImeState,
    search: &SearchState,
    line_index: usize,
    selections_out: &mut Vec<Utf16Range>,
    matches_out: &mut Vec<(Utf16Range, bool)>,
    carets_out: &mut Vec<CaretOverlay>,
) {
    selections_out.clear();
    matches_out.clear();
    carets_out.clear();

    let (line_bytes, line_full) = buf.line_byte_ranges(line_index);
    let first_sel = sels.ranges.partition_point(|s| s.end() < line_bytes.start);
    let has_sel_or_caret = sels
        .ranges
        .get(first_sel)
        .is_some_and(|s| s.start() <= line_full.end);
    let (match_slice, match_base) = search.matches_in_range_slice(line_bytes.clone());

    if !has_sel_or_caret && match_slice.is_empty() {
        return;
    }

    buf.with_byte_slice(line_bytes.clone(), |text| {
        let is_ascii = text.is_ascii();
        let utf16_len = if is_ascii {
            text.len() as u32
        } else {
            text.encode_utf16().count() as u32
        };
        let to_col = |byte: usize| -> u32 {
            let rel = byte.clamp(line_bytes.start, line_bytes.end) - line_bytes.start;
            if is_ascii || rel == 0 {
                rel as u32
            } else if rel >= text.len() {
                utf16_len
            } else {
                let mut b = rel;
                while b > 0 && !text.is_char_boundary(b) {
                    b -= 1;
                }
                text[..b].encode_utf16().count() as u32
            }
        };

        if has_sel_or_caret {
            let comp_info = ime
                .composition
                .as_ref()
                .map(|c| (c.text.clone(), c.selected_utf16()));
            for (rel_idx, sel) in sels.ranges[first_sel..].iter().enumerate() {
                let s = sel.start();
                let e = sel.end();
                if s > line_full.end {
                    break;
                }
                if !sel.is_empty() && e > line_bytes.start && s < line_full.end {
                    let col_s = to_col(s);
                    let col_e = if e > line_bytes.end {
                        utf16_len
                    } else {
                        to_col(e)
                    };
                    if col_e > col_s {
                        selections_out.push(Utf16Range {
                            start: col_s,
                            len: col_e - col_s,
                        });
                    }
                }
                let head = sel.head;
                if head >= line_bytes.start && head <= line_bytes.end {
                    let idx = first_sel + rel_idx;
                    let (comp_text, comp_sel) = match &comp_info {
                        Some((t, r)) => (Some(t.clone()), r.clone()),
                        None => (None, 0..0),
                    };
                    carets_out.push(CaretOverlay {
                        utf16_col: to_col(head),
                        is_primary: idx == sels.primary,
                        composition_text: comp_text,
                        composition_sel_utf16: comp_sel,
                    });
                }
            }
        }

        for (i, mr) in match_slice.iter().enumerate() {
            let col_s = to_col(mr.start);
            let col_e = to_col(mr.end);
            if col_e > col_s {
                matches_out.push((
                    Utf16Range {
                        start: col_s,
                        len: col_e - col_s,
                    },
                    search.active == Some(match_base + i),
                ));
            }
        }
    });
}
