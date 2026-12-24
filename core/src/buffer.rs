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
/// whether CRLF was observed. Uses SIMD `memchr` to copy contiguous UTF-8 slices.
pub fn normalize_line_endings(input: &str) -> (Cow<'_, str>, bool) {
    let bytes = input.as_bytes();
    let Some(mut pos) = memchr::memchr(b'\r', bytes) else {
        return (Cow::Borrowed(input), false);
    };
    let mut out = String::with_capacity(bytes.len());
    let mut saw_crlf = false;
    let mut last = 0usize;
    loop {
        out.push_str(&input[last..pos]);
        out.push('\n');
        if pos + 1 < bytes.len() && bytes[pos + 1] == b'\n' {
            saw_crlf = true;
            last = pos + 2;
        } else {
            last = pos + 1;
        }
        if last >= bytes.len() {
            break;
        }
        match memchr::memchr(b'\r', &bytes[last..]) {
            Some(rel) => pos = last + rel,
            None => {
                out.push_str(&input[last..]);
                break;
            }
        }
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

    #[inline]
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    #[inline]
    pub fn rope_mut(&mut self) -> &mut Rope {
        &mut self.rope
    }

    #[inline]
    pub fn set_rope(&mut self, rope: Rope) {
        self.rope = rope;
    }

    /// O(1) exact check: in UTF-8, `len_bytes == len_chars` iff every byte is 1-byte ASCII (`< 0x80`).
    #[inline]
    pub fn is_ascii_only(&self) -> bool {
        self.rope.len_bytes() == self.rope.len_chars()
    }

    #[inline]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    #[inline]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    #[inline]
    pub fn len_utf16(&self) -> usize {
        if self.is_ascii_only() {
            self.rope.len_bytes()
        } else {
            self.rope.len_utf16_cu()
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    #[inline]
    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    /// Borrows a byte range directly from a single Rope chunk when possible (zero heap allocation),
    /// falling back to a temporary String only when the range straddles a chunk boundary.
    #[inline]
    pub fn with_byte_slice<R>(&self, range: Range<usize>, f: impl FnOnce(&str) -> R) -> R {
        let slice = self.rope.byte_slice(range);
        if let Some(s) = slice.as_str() {
            f(s)
        } else {
            let mut owned = String::with_capacity(slice.len_bytes());
            for chunk in slice.chunks() {
                owned.push_str(chunk);
            }
            f(&owned)
        }
    }

    /// Replaces `byte_range` with normalized UTF-8 text and returns the removed text.
    pub fn replace_bytes(&mut self, byte_range: Range<usize>, insert: &str) -> String {
        let len = self.len_bytes();
        let start_b = byte_range.start.min(len);
        let end_b = byte_range.end.min(len).max(start_b);
        let (start_c, end_c) = if self.is_ascii_only() {
            (start_b, end_b)
        } else {
            (self.rope.byte_to_char(start_b), self.rope.byte_to_char(end_b))
        };
        let removed = if start_c < end_c {
            let s = self.with_byte_slice(start_b..end_b, |s| s.to_string());
            self.rope.remove(start_c..end_c);
            s
        } else {
            String::new()
        };
        if !insert.is_empty() {
            let (norm, _) = normalize_line_endings(insert);
            self.rope.insert(start_c, &norm);
        }
        removed
    }

    pub fn slice_bytes(&self, range: Range<usize>) -> String {
        let start_b = self.clamp_to_char_boundary(range.start);
        let end_b = self.clamp_to_char_boundary(range.end).max(start_b);
        self.with_byte_slice(start_b..end_b, |s| s.to_string())
    }

    pub fn export_all(&self, crlf: bool) -> String {
        if !crlf {
            let mut out = String::with_capacity(self.rope.len_bytes());
            for chunk in self.rope.chunks() {
                out.push_str(chunk);
            }
            return out;
        }
        let mut out = String::with_capacity(self.rope.len_bytes() + self.rope.len_lines());
        for chunk in self.rope.chunks() {
            let bytes = chunk.as_bytes();
            let mut last = 0usize;
            for pos in memchr::memchr_iter(b'\n', bytes) {
                out.push_str(&chunk[last..pos]);
                out.push_str("\r\n");
                last = pos + 1;
            }
            if last < bytes.len() {
                out.push_str(&chunk[last..]);
            }
        }
        out
    }

    #[inline]
    pub fn clamp_to_char_boundary(&self, byte: usize) -> usize {
        let len = self.len_bytes();
        if byte >= len {
            return len;
        }
        if byte == 0 || self.is_ascii_only() {
            return byte;
        }
        let mut b = byte;
        while b > 0 && (self.rope.byte(b) & 0xC0) == 0x80 {
            b -= 1;
        }
        b
    }

    #[inline]
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        if self.is_ascii_only() {
            return byte.min(self.len_bytes());
        }
        let b = self.clamp_to_char_boundary(byte);
        let ch = self.rope.byte_to_char(b);
        self.rope.char_to_utf16_cu(ch)
    }

    #[inline]
    pub fn utf16_to_byte(&self, utf16: usize) -> usize {
        if self.is_ascii_only() {
            return utf16.min(self.len_bytes());
        }
        let cu = utf16.min(self.len_utf16());
        let ch = self.rope.utf16_cu_to_char(cu);
        self.rope.char_to_byte(ch)
    }

    #[inline]
    pub fn byte_to_line(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        self.rope.byte_to_line(b).min(self.line_count() - 1)
    }

    /// Returns `(line_index, col_chars)` (both 0-based).
    pub fn byte_to_line_col(&self, byte: usize) -> (usize, usize) {
        let b = self.clamp_to_char_boundary(byte);
        let line = self.rope.byte_to_line(b).min(self.line_count() - 1);
        if self.is_ascii_only() {
            let ls = self.rope.line_to_byte(line);
            return (line, b.saturating_sub(ls));
        }
        let line_start_char = self.rope.line_to_char(line);
        let ch = self.rope.byte_to_char(b);
        (line, ch.saturating_sub(line_start_char))
    }

    /// Returns `(content_range, full_range)` for `line` in at most two `line_to_byte` calls.
    #[inline]
    pub fn line_byte_ranges(&self, line: usize) -> (Range<usize>, Range<usize>) {
        let line = line.min(self.line_count() - 1);
        let start = self.rope.line_to_byte(line);
        let full_end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_byte(line + 1)
        } else {
            self.rope.len_bytes()
        };
        let content_end = if full_end > start && self.rope.byte(full_end - 1) == b'\n' {
            full_end - 1
        } else {
            full_end
        };
        (start..content_end, start..full_end)
    }

    /// Returns byte range of `line` EXCLUDING trailing `\n`.
    #[inline]
    pub fn line_content_bytes(&self, line: usize) -> Range<usize> {
        self.line_byte_ranges(line).0
    }

    /// Returns byte range of `line` INCLUDING trailing `\n` if present.
    #[inline]
    pub fn line_full_bytes(&self, line: usize) -> Range<usize> {
        self.line_byte_ranges(line).1
    }

    pub fn line_content_string(&self, line: usize) -> String {
        let r = self.line_content_bytes(line);
        self.with_byte_slice(r, |s| s.to_string())
    }

    pub fn line_utf16_len(&self, line: usize) -> usize {
        let r = self.line_content_bytes(line);
        if self.is_ascii_only() {
            return r.end - r.start;
        }
        self.with_byte_slice(r, |s| {
            if s.is_ascii() {
                s.len()
            } else {
                s.encode_utf16().count()
            }
        })
    }

    /// Returns `(start_utf16, len_utf16)` (excluding trailing `\n`) for `line` in O(log N).
    pub fn line_utf16_range(&self, line: usize) -> Option<(usize, usize)> {
        if line >= self.line_count() {
            return None;
        }
        if self.is_ascii_only() {
            let r = self.line_content_bytes(line);
            return Some((r.start, r.end - r.start));
        }
        let start_ch = self.rope.line_to_char(line);
        let start_u16 = self.rope.char_to_utf16_cu(start_ch);
        let len_u16 = self.line_utf16_len(line);
        Some((start_u16, len_u16))
    }

    /// Maps a UTF-16 code unit offset to its 0-based line index in O(log N).
    pub fn utf16_to_line(&self, utf16: usize) -> usize {
        if self.is_ascii_only() {
            let b = utf16.min(self.len_bytes());
            return self.rope.byte_to_line(b).min(self.line_count() - 1);
        }
        let cu = utf16.min(self.len_utf16());
        let ch = self.rope.utf16_cu_to_char(cu);
        self.rope.char_to_line(ch).min(self.line_count() - 1)
    }

    #[inline]
    pub fn line_start_byte(&self, line: usize) -> usize {
        self.rope.line_to_byte(line.min(self.line_count() - 1))
    }

    #[inline]
    pub fn line_end_byte(&self, line: usize) -> usize {
        self.line_content_bytes(line).end
    }

    pub fn prev_grapheme(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        if b == 0 {
            return 0;
        }
        // Fast UAX #29 ASCII path (buffer never contains '\r').
        if self.is_ascii_only() || self.rope.byte(b - 1) < 0x80 {
            return b - 1;
        }
        let line = self.byte_to_line(b);
        let ls = self.line_start_byte(line);
        if b == ls {
            return b - 1;
        }
        let win_start = self.clamp_to_char_boundary(b.saturating_sub(256));
        let start = win_start.max(ls);
        self.with_byte_slice(start..b, |slice| {
            if let Some((offset, _)) = slice.grapheme_indices(true).next_back() {
                start + offset
            } else {
                b
            }
        })
    }

    pub fn next_grapheme(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        let total = self.len_bytes();
        if b >= total {
            return total;
        }
        if self.is_ascii_only() {
            return b + 1;
        }
        let cur = self.rope.byte(b);
        if cur == b'\n' {
            return b + 1;
        }
        if cur < 0x80 && (b + 1 >= total || self.rope.byte(b + 1) < 0x80) {
            return b + 1;
        }
        let line = self.byte_to_line(b);
        let le = self.line_end_byte(line);
        let end = self.clamp_to_char_boundary((b + 256).min(le));
        if b >= end {
            return (b + 1).min(total);
        }
        self.with_byte_slice(b..end, |slice| {
            if let Some((_, g)) = slice.grapheme_indices(true).next() {
                b + g.len()
            } else {
                total
            }
        })
    }

    #[inline]
    pub fn clamp_to_grapheme(&self, byte: usize) -> usize {
        let len = self.len_bytes();
        if byte >= len {
            return len;
        }
        if byte == 0 || self.is_ascii_only() {
            return byte;
        }
        let b = self.clamp_to_char_boundary(byte);
        if b == 0 || b == len {
            return b;
        }
        // UAX #29: two non-CR ASCII bytes always have a grapheme boundary between them.
        if self.rope.byte(b) < 0x80 && self.rope.byte(b - 1) < 0x80 {
            return b;
        }
        let prev = self.prev_grapheme(b);
        let next_from_prev = self.next_grapheme(prev);
        if next_from_prev == b {
            b
        } else {
            prev
        }
    }

    pub fn prev_word(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        if b == 0 {
            return 0;
        }
        let start = self.clamp_to_char_boundary(b.saturating_sub(512));
        self.with_byte_slice(start..b, |slice| {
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
        })
    }

    pub fn next_word(&self, byte: usize) -> usize {
        let b = self.clamp_to_char_boundary(byte);
        let total = self.len_bytes();
        if b >= total {
            return total;
        }
        let end = self.clamp_to_char_boundary((b + 512).min(total));
        self.with_byte_slice(b..end, |slice| {
            for (idx, seg) in slice.split_word_bound_indices() {
                if !seg.chars().all(|c| c.is_whitespace()) {
                    return b + idx + seg.len();
                }
            }
            end
        })
    }

    pub fn word_at(&self, byte: usize) -> Range<usize> {
        let b = self.clamp_to_char_boundary(byte);
        let line = self.byte_to_line(b);
        let r = self.line_content_bytes(line);
        if r.is_empty() {
            return b..b;
        }
        self.with_byte_slice(r.clone(), |line_str| {
            let rel = b.saturating_sub(r.start).min(line_str.len());
            for (idx, seg) in line_str.split_word_bound_indices() {
                let end = idx + seg.len();
                if rel >= idx && rel < end {
                    return (r.start + idx)..(r.start + end);
                }
            }
            if let Some((idx, seg)) = line_str.split_word_bound_indices().next_back() {
                if rel == idx + seg.len() {
                    return (r.start + idx)..(r.start + idx + seg.len());
                }
            }
            b..b
        })
    }

    #[inline]
    pub fn byte_to_point(&self, byte: usize) -> (usize, usize) {
        let b = self.clamp_to_char_boundary(byte);
        let line = self.rope.byte_to_line(b).min(self.line_count() - 1);
        let ls = self.rope.line_to_byte(line);
        (line, b.saturating_sub(ls))
    }

    /// Leading whitespace byte count (up to `width` spaces or 1 tab) on `line`.
    pub fn leading_outdent_bytes(&self, line: usize, width: usize) -> usize {
        let r = self.line_content_bytes(line);
        if r.is_empty() {
            return 0;
        }
        let end = (r.start + width.max(1)).min(r.end);
        self.with_byte_slice(r.start..end, |s| {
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
        })
    }

    /// Converts a UTF-16 slice across `[start_u16, end_u16)` into a `String`.
    pub fn slice_utf16(&self, start_u16: usize, end_u16: usize) -> String {
        if self.is_ascii_only() {
            let len = self.len_bytes();
            let a = start_u16.min(len);
            let b = end_u16.min(len).max(a);
            return self.with_byte_slice(a..b, |s| s.to_string());
        }
        let total = self.len_utf16();
        let a = start_u16.min(total);
        let b = end_u16.min(total).max(a);
        let sa = self.rope.utf16_cu_to_char(a);
        let sb = self.rope.utf16_cu_to_char(b);
        self.rope.slice(sa..sb).to_string()
    }
}
