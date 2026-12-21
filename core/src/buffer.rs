use std::borrow::Cow;
use std::ops::Range;

use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

/// Normalizes `\r\n` and lone `\r` to `\n`, returning normalized text and
/// whether CRLF was observed.
pub fn normalize_line_endings(input: &str) -> (Cow<'_, str>, bool) {
    if !input.contains('\r') {
        return (Cow::Borrowed(input), false);
    }
    let mut out = String::with_capacity(input.len());
    let mut saw_crlf = false;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                saw_crlf = true;
                i += 1;
            }
            out.push('\n');
        } else {
            // Preserve valid UTF-8 sequence starting at i.
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        i += 1;
    }
    (Cow::Owned(out), saw_crlf)
}

#[derive(Debug, Clone, Default)]
pub struct TextBuffer {
    rope: Rope,
    pub preferred_eol: LineEnding,
}

impl TextBuffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            preferred_eol: LineEnding::Lf,
        }
    }

    pub fn from_text(text: &str) -> Self {
        let (norm, saw_crlf) = normalize_line_endings(text);
        Self {
            rope: Rope::from_str(&norm),
            preferred_eol: if saw_crlf {
                LineEnding::CrLf
            } else {
                LineEnding::Lf
            },
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn rope_mut(&mut self) -> &mut Rope {
        &mut self.rope
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    /// Replaces `byte_range` with normalized UTF-8 text and returns the removed text.
    pub fn replace_bytes(&mut self, byte_range: Range<usize>, insert: &str) -> String {
        let start_b = byte_range.start.min(self.len_bytes());
        let end_b = byte_range.end.min(self.len_bytes()).max(start_b);
        let start_c = self.rope.byte_to_char(start_b);
        let end_c = self.rope.byte_to_char(end_b);
        let removed = self.rope.slice(start_c..end_c).to_string();
        if start_c < end_c {
            self.rope.remove(start_c..end_c);
        }
        if !insert.is_empty() {
            let (norm, _) = normalize_line_endings(insert);
            self.rope.insert(start_c, &norm);
        }
        removed
    }

    pub fn slice_bytes(&self, range: Range<usize>) -> String {
        let start_b = self.clamp_to_char_boundary(range.start);
        let end_b = self.clamp_to_char_boundary(range.end).max(start_b);
        self.rope.byte_slice(start_b..end_b).to_string()
    }

    pub fn export_all(&self, crlf: bool) -> String {
        if !crlf {
            return self.rope.to_string();
        }
        let mut out = String::with_capacity(self.rope.len_bytes() + self.rope.len_lines());
        for chunk in self.rope.chunks() {
            for ch in chunk.chars() {
                if ch == '\n' {
                    out.push('\r');
                }
                out.push(ch);
            }
        }
        out
    }

    pub fn clamp_to_char_boundary(&self, byte: usize) -> usize {
        let clamped = byte.min(self.len_bytes());
        let ch = self.rope.byte_to_char(clamped);
        let b = self.rope.char_to_byte(ch);
        b.min(self.len_bytes())
    }

    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        let ch = self.rope.byte_to_char(b);
        self.rope.char_to_utf16_cu(ch)
    }

    pub fn utf16_to_byte(&self, utf16: usize) -> usize {
        let cu = utf16.min(self.len_utf16());
        let ch = self.rope.utf16_cu_to_char(cu);
        self.rope.char_to_byte(ch)
    }

    pub fn byte_to_line(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        self.rope.byte_to_line(b).min(self.line_count() - 1)
    }

    /// Returns `(line_index, col_chars)` (both 0-based).
    pub fn byte_to_line_col(&self, byte: usize) -> (usize, usize) {
        let b = self.clamp_to_char_boundary(byte);
        let line = self.rope.byte_to_line(b).min(self.line_count() - 1);
        let line_start_char = self.rope.line_to_char(line);
        let ch = self.rope.byte_to_char(b);
        (line, ch.saturating_sub(line_start_char))
    }

    /// Returns byte range of `line` EXCLUDING trailing `\n`.
    pub fn line_content_bytes(&self, line: usize) -> Range<usize> {
        let line = line.min(self.line_count() - 1);
        let start = self.rope.line_to_byte(line);
        let mut end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_byte(line + 1)
        } else {
            self.rope.len_bytes()
        };
        if end > start && self.rope.byte(end - 1) == b'\n' {
            end -= 1;
        }
        start..end
    }

    /// Returns byte range of `line` INCLUDING trailing `\n` if present.
    pub fn line_full_bytes(&self, line: usize) -> Range<usize> {
        let line = line.min(self.line_count() - 1);
        let start = self.rope.line_to_byte(line);
        let end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_byte(line + 1)
        } else {
            self.rope.len_bytes()
        };
        start..end
    }

    pub fn line_content_string(&self, line: usize) -> String {
        let r = self.line_content_bytes(line);
        self.rope.byte_slice(r).to_string()
    }

    pub fn line_utf16_len(&self, line: usize) -> usize {
        let r = self.line_content_bytes(line);
        let start_ch = self.rope.byte_to_char(r.start);
        let end_ch = self.rope.byte_to_char(r.end);
        self.rope.char_to_utf16_cu(end_ch) - self.rope.char_to_utf16_cu(start_ch)
    }

    /// Returns `(start_utf16, len_utf16)` (excluding trailing `\n`) for `line` in O(log N).
    pub fn line_utf16_range(&self, line: usize) -> Option<(usize, usize)> {
        if line >= self.line_count() {
            return None;
        }
        let start_ch = self.rope.line_to_char(line);
        let start_u16 = self.rope.char_to_utf16_cu(start_ch);
        let len_u16 = self.line_utf16_len(line);
        Some((start_u16, len_u16))
    }

    /// Maps a UTF-16 code unit offset to its 0-based line index in O(log N).
    pub fn utf16_to_line(&self, utf16: usize) -> usize {
        let cu = utf16.min(self.len_utf16());
        let ch = self.rope.utf16_cu_to_char(cu);
        self.rope.char_to_line(ch).min(self.line_count() - 1)
    }

    pub fn line_start_byte(&self, line: usize) -> usize {
        self.rope.line_to_byte(line.min(self.line_count() - 1))
    }

    pub fn line_end_byte(&self, line: usize) -> usize {
        self.line_content_bytes(line).end
    }

    pub fn prev_grapheme(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        if b == 0 {
            return 0;
        }
        // Scan within a safe window covering long ZWJ/combining sequences.
        let win_start = self.clamp_to_char_boundary(b.saturating_sub(256));
        let line = self.byte_to_line(b);
        let ls = self.line_start_byte(line);
        if b == ls {
            return b - 1; // step over '\n'
        }
        let start = win_start.max(ls);
        let slice = self.rope.byte_slice(start..b).to_string();
        if let Some((offset, _)) = slice.grapheme_indices(true).next_back() {
            start + offset
        } else {
            b
        }
    }

    pub fn next_grapheme(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        let total = self.len_bytes();
        if b >= total {
            return total;
        }
        if self.rope.byte(b) == b'\n' {
            return b + 1;
        }
        let line = self.byte_to_line(b);
        let le = self.line_end_byte(line);
        let end = self.clamp_to_char_boundary((b + 256).min(le));
        if b >= end {
            return (b + 1).min(total);
        }
        let slice = self.rope.byte_slice(b..end).to_string();
        if let Some((_, g)) = slice.grapheme_indices(true).next() {
            b + g.len()
        } else {
            total
        }
    }

    pub fn clamp_to_grapheme(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        if b == 0 || b == self.len_bytes() {
            return b;
        }
        let prev = self.prev_grapheme(b);
        let next_from_prev = self.next_grapheme(prev);
        if next_from_prev == b {
            b
        } else {
            // b sits inside a grapheme cluster starting at `prev`.
            prev
        }
    }

    pub fn prev_word(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        if b == 0 {
            return 0;
        }
        let start = self.clamp_to_char_boundary(b.saturating_sub(512));
        let slice = self.rope.byte_slice(start..b).to_string();
        let trimmed_len = slice.trim_end_matches(|c: char| c.is_whitespace()).len();
        if trimmed_len == 0 {
            return start;
        }
        let head = &slice[..trimmed_len];
        if let Some((idx, _)) = head.split_word_bound_indices().next_back() {
            start + idx
        } else {
            start
        }
    }

    pub fn next_word(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        let total = self.len_bytes();
        if b >= total {
            return total;
        }
        let end = self.clamp_to_char_boundary((b + 512).min(total));
        let slice = self.rope.byte_slice(b..end).to_string();
        let iter = slice.split_word_bound_indices();
        for (idx, seg) in iter {
            if !seg.chars().all(|c| c.is_whitespace()) {
                return b + idx + seg.len();
            }
        }
        end
    }

    pub fn word_at(&self, byte: usize) -> Range<usize> {
        let b = self.clamp_to_char_boundary(byte);
        let line = self.byte_to_line(b);
        let r = self.line_content_bytes(line);
        if r.is_empty() {
            return b..b;
        }
        let line_str = self.rope.byte_slice(r.clone()).to_string();
        let rel = b.saturating_sub(r.start).min(line_str.len());
        for (idx, seg) in line_str.split_word_bound_indices() {
            let end = idx + seg.len();
            if rel >= idx && rel < end {
                return (r.start + idx)..(r.start + end);
            }
        }
        // If at end of line, pick previous word bound if touching it.
        if let Some((idx, seg)) = line_str.split_word_bound_indices().next_back() {
            if rel == idx + seg.len() {
                return (r.start + idx)..(r.start + idx + seg.len());
            }
        }
        b..b
    }

    pub fn byte_to_point(&self, byte: usize) -> (usize, usize) {
        let b = self.clamp_to_char_boundary(byte);
        let line = self.rope.byte_to_line(b).min(self.line_count() - 1);
        let ls = self.rope.line_to_byte(line);
        (line, b.saturating_sub(ls))
    }

    /// Leading whitespace byte count (up to `width` spaces or 1 tab) on `line`.
    pub fn leading_outdent_bytes(&self, line: usize, width: usize) -> usize {
        let s = self.line_content_string(line);
        let bytes = s.as_bytes();
        if bytes.is_empty() {
            return 0;
        }
        if bytes[0] == b'\t' {
            return 1;
        }
        let mut n = 0;
        while n < width && n < bytes.len() && bytes[n] == b' ' {
            n += 1;
        }
        n
    }

    /// Converts a UTF-16 slice across `[start_u16, end_u16)` into a `String`.
    pub fn slice_utf16(&self, start_u16: usize, end_u16: usize) -> String {
        let total = self.len_utf16();
        let a = start_u16.min(total);
        let b = end_u16.min(total).max(a);
        let sa = self.rope.utf16_cu_to_char(a);
        let sb = self.rope.utf16_cu_to_char(b);
        self.rope.slice(sa..sb).to_string()
    }
}
