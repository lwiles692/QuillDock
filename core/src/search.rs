use std::ops::Range;

use memchr::memmem::Finder;
use regex::{Regex, RegexBuilder};

use crate::buffer::TextBuffer;
use crate::selection::Selection;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub query: String,
    pub options: SearchOptions,
    pub matches: Vec<Range<usize>>,
    pub active: Option<usize>,
    pub invalid_regex: bool,
    compiled: Option<Regex>,
    scratch_text: String,
}

const MAX_MATCHES: usize = 50_000;
const REGEX_SIZE_LIMIT: usize = 1 << 20;

#[inline]
fn is_ascii_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

impl SearchState {
    pub fn clear(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.active = None;
        self.invalid_regex = false;
        self.compiled = None;
    }

    pub fn set_query(&mut self, query: &str, options: SearchOptions, buf: &TextBuffer, caret: usize) {
        self.query = query.to_string();
        self.options = options;
        self.recompile();
        self.refresh_matches(buf, Some(caret));
    }

    #[inline]
    fn can_use_rope_literal(&self, buf: &TextBuffer) -> bool {
        if self.options.regex {
            return false;
        }
        if !self.options.case_sensitive && !self.query.is_ascii() {
            return false;
        }
        if self.options.whole_word && !(self.query.is_ascii() && buf.is_ascii_only()) {
            return false;
        }
        true
    }

    fn recompile(&mut self) {
        self.invalid_regex = false;
        self.compiled = None;
        if self.query.is_empty() {
            return;
        }
        // Only defer regex compilation when literal mode can handle any buffer without regex.
        if !self.options.regex
            && (self.options.case_sensitive || self.query.is_ascii())
            && !self.options.whole_word
        {
            return;
        }
        self.compile_regex_now();
    }

    fn compile_regex_now(&mut self) {
        let pattern = if self.options.regex {
            if self.options.whole_word {
                format!(r"\b(?:{})\b", self.query)
            } else {
                self.query.clone()
            }
        } else {
            let escaped = regex::escape(&self.query);
            if self.options.whole_word {
                format!(r"\b{escaped}\b")
            } else {
                escaped
            }
        };
        let built = RegexBuilder::new(&pattern)
            .case_insensitive(!self.options.case_sensitive)
            .multi_line(true)
            .size_limit(REGEX_SIZE_LIMIT)
            .build();
        match built {
            Ok(re) => self.compiled = Some(re),
            Err(_) => self.invalid_regex = true,
        }
    }

    pub fn refresh_matches(&mut self, buf: &TextBuffer, preferred_from: Option<usize>) {
        self.matches.clear();
        if self.query.is_empty() || self.invalid_regex || buf.is_empty() {
            self.active = None;
            return;
        }

        if self.can_use_rope_literal(buf) {
            self.refresh_literal_rope(buf);
        } else {
            if self.compiled.is_none() {
                self.compile_regex_now();
            }
            let Some(re) = &self.compiled else {
                self.active = None;
                return;
            };
            if let Some(s) = buf.rope().slice(..).as_str() {
                for m in re.find_iter(s) {
                    if m.start() == m.end() {
                        continue;
                    }
                    self.matches.push(m.start()..m.end());
                    if self.matches.len() >= MAX_MATCHES {
                        break;
                    }
                }
            } else {
                self.scratch_text.clear();
                self.scratch_text.reserve(buf.len_bytes());
                for chunk in buf.rope().chunks() {
                    self.scratch_text.push_str(chunk);
                }
                for m in re.find_iter(&self.scratch_text) {
                    if m.start() == m.end() {
                        continue;
                    }
                    self.matches.push(m.start()..m.end());
                    if self.matches.len() >= MAX_MATCHES {
                        break;
                    }
                }
            }
        }

        if self.matches.is_empty() {
            self.active = None;
            return;
        }
        if let Some(pos) = preferred_from {
            let idx = self.matches.partition_point(|r| r.start < pos);
            self.active = Some(if idx < self.matches.len() { idx } else { 0 });
        } else if let Some(a) = self.active {
            self.active = Some(a.min(self.matches.len() - 1));
        } else {
            self.active = Some(0);
        }
    }

    /// Streams SIMD literal search (both case-sensitive via `memmem::Finder` AND ASCII
    /// case-insensitive via `memchr2` + `eq_ignore_ascii_case`) directly across `Rope` chunks
    /// with zero full-document allocation!
    fn refresh_literal_rope(&mut self, buf: &TextBuffer) {
        let needle = self.query.as_bytes();
        let qlen = needle.len();
        if qlen == 0 {
            return;
        }
        let case_sensitive = self.options.case_sensitive;
        let whole_word = self.options.whole_word;
        let rope = buf.rope();
        let total_len = buf.len_bytes();

        let check_whole_word = |s: usize, e: usize| -> bool {
            if !whole_word {
                return true;
            }
            let before_ok = s == 0 || !is_ascii_word_byte(rope.byte(s - 1));
            let after_ok = e >= total_len || !is_ascii_word_byte(rope.byte(e));
            before_ok && after_ok
        };

        let finder = if case_sensitive {
            Some(Finder::new(needle))
        } else {
            None
        };
        let b0_lo = needle[0].to_ascii_lowercase();
        let b0_hi = needle[0].to_ascii_uppercase();
        let last_lo = needle[qlen - 1].to_ascii_lowercase();
        let last_hi = needle[qlen - 1].to_ascii_uppercase();

        let find_next_in_slice = |hay: &[u8]| -> Option<usize> {
            if hay.len() < qlen {
                return None;
            }
            if let Some(ref f) = finder {
                return f.find(hay);
            }
            let limit = hay.len() - qlen;
            let mut pos = 0usize;
            while pos <= limit {
                let rel = if b0_lo == b0_hi {
                    memchr::memchr(b0_lo, &hay[pos..=limit])?
                } else {
                    memchr::memchr2(b0_lo, b0_hi, &hay[pos..=limit])?
                };
                let cand = pos + rel;
                let tail_b = hay[cand + qlen - 1];
                if (tail_b == last_lo || tail_b == last_hi)
                    && (qlen <= 2 || hay[cand + 1..cand + qlen - 1].eq_ignore_ascii_case(&needle[1..qlen - 1]))
                {
                    return Some(cand);
                }
                pos = cand + 1;
            }
            None
        };

        let mut chunk_base = 0usize;
        let mut tail: Vec<u8> = Vec::new();
        let mut bridge: Vec<u8> = Vec::new();
        let mut next_allowed = 0usize;

        for chunk in rope.chunks() {
            let cb = chunk.as_bytes();
            if cb.is_empty() {
                continue;
            }
            if !tail.is_empty() && qlen > 1 {
                let tail_len = tail.len();
                let head_take = (qlen - 1).min(cb.len());
                bridge.clear();
                bridge.extend_from_slice(&tail);
                bridge.extend_from_slice(&cb[..head_take]);
                let bridge_base = chunk_base - tail_len;
                let mut off = 0usize;
                while let Some(rel) = find_next_in_slice(&bridge[off..]) {
                    let s = bridge_base + off + rel;
                    let e = s + qlen;
                    if s < chunk_base && e > chunk_base && s >= next_allowed && check_whole_word(s, e)
                    {
                        self.matches.push(s..e);
                        next_allowed = e;
                        if self.matches.len() >= MAX_MATCHES {
                            return;
                        }
                        off = (e - bridge_base).min(bridge.len());
                    } else {
                        off += rel + 1;
                    }
                }
            }

            let mut off = next_allowed.saturating_sub(chunk_base).min(cb.len());
            while let Some(rel) = find_next_in_slice(&cb[off..]) {
                let s = chunk_base + off + rel;
                let e = s + qlen;
                if check_whole_word(s, e) {
                    self.matches.push(s..e);
                    next_allowed = e;
                    if self.matches.len() >= MAX_MATCHES {
                        return;
                    }
                    off += rel + qlen;
                } else {
                    off += rel + 1;
                }
            }

            if qlen > 1 {
                let keep = qlen - 1;
                if cb.len() >= keep {
                    tail.clear();
                    tail.extend_from_slice(&cb[cb.len() - keep..]);
                } else {
                    let total_have = tail.len() + cb.len();
                    if total_have > keep {
                        tail.drain(0..(total_have - keep));
                    }
                    tail.extend_from_slice(cb);
                }
            }
            chunk_base += cb.len();
        }
    }

    pub fn step(&mut self, forward: bool) -> Option<Range<usize>> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let len = self.matches.len();
        let next = match self.active {
            Some(i) if forward => (i + 1) % len,
            Some(i) => (i + len - 1) % len,
            None if forward => 0,
            None => len - 1,
        };
        self.active = Some(next);
        Some(self.matches[next].clone())
    }

    pub fn active_match(&self) -> Option<Range<usize>> {
        self.active.and_then(|i| self.matches.get(i).cloned())
    }

    pub fn replacement_for(&self, matched_slice: &str, replacement: &str) -> String {
        if !self.options.regex {
            return replacement.to_string();
        }
        let Some(re) = &self.compiled else {
            return replacement.to_string();
        };
        re.replace(matched_slice, replacement).into_owned()
    }

    /// Zero-allocation slice view of matches intersecting `range`, returning `(slice, first_index)`.
    #[inline]
    pub fn matches_in_range_slice(&self, range: Range<usize>) -> (&[Range<usize>], usize) {
        if self.matches.is_empty() {
            return (&[], 0);
        }
        let first = self.matches.partition_point(|m| m.end <= range.start);
        let mut end = first;
        while end < self.matches.len() && self.matches[end].start < range.end {
            end += 1;
        }
        (&self.matches[first..end], first)
    }

    pub fn matches_in_range(&self, range: Range<usize>) -> Vec<(Range<usize>, bool)> {
        let (slice, first) = self.matches_in_range_slice(range);
        slice
            .iter()
            .enumerate()
            .map(|(i, m)| (m.clone(), self.active == Some(first + i)))
            .collect()
    }

    /// Finds the next occurrence of `needle` after `from` directly via `chunks_at_byte`
    /// without constructing a sliced Rope or allocating the document.
    pub fn find_next_literal_sorted(
        buf: &TextBuffer,
        needle: &str,
        from: usize,
        sorted_exclude: &[Selection],
    ) -> Option<Range<usize>> {
        let nb = needle.as_bytes();
        let qlen = nb.len();
        let total = buf.len_bytes();
        if qlen == 0 || total < qlen {
            return None;
        }
        let finder = Finder::new(nb);
        let start = buf.clamp_to_char_boundary(from);

        let is_excluded = |s: usize, e: usize| -> bool {
            let idx = sorted_exclude.partition_point(|sel| sel.end() <= s);
            idx < sorted_exclude.len() && sorted_exclude[idx].start() < e
        };

        let scan_range = |range: Range<usize>| -> Option<Range<usize>> {
            if range.end.saturating_sub(range.start) < qlen {
                return None;
            }
            let (chunks, first_chunk_byte, _, _) = buf.rope().chunks_at_byte(range.start);
            let mut chunk_base = first_chunk_byte;
            let mut tail = [0u8; 128];
            let mut tail_vec: Vec<u8> = Vec::new();
            let mut tail_len = 0usize;

            for raw_chunk in chunks {
                if chunk_base >= range.end {
                    break;
                }
                let raw_bytes = raw_chunk.as_bytes();
                let skip_front = range.start.saturating_sub(chunk_base);
                let limit_end = (range.end - chunk_base).min(raw_bytes.len());
                if skip_front >= limit_end {
                    chunk_base += raw_bytes.len();
                    continue;
                }
                let cb = &raw_bytes[skip_front..limit_end];
                let eff_base = chunk_base + skip_front;

                if tail_len > 0 && qlen > 1 {
                    let head_take = (qlen - 1).min(cb.len());
                    let tail_slice = if qlen - 1 <= 128 {
                        &tail[..tail_len]
                    } else {
                        &tail_vec[..tail_len]
                    };
                    let mut bridge_stack = [0u8; 256];
                    let bridge: &[u8] = if tail_len + head_take <= 256 {
                        bridge_stack[..tail_len].copy_from_slice(tail_slice);
                        bridge_stack[tail_len..tail_len + head_take]
                            .copy_from_slice(&cb[..head_take]);
                        &bridge_stack[..tail_len + head_take]
                    } else {
                        let mut v = Vec::with_capacity(tail_len + head_take);
                        v.extend_from_slice(tail_slice);
                        v.extend_from_slice(&cb[..head_take]);
                        // Rare needle > 128 bytes
                        let bridge_base = eff_base - tail_len;
                        let mut off = 0usize;
                        while let Some(rel) = finder.find(&v[off..]) {
                            let s = bridge_base + off + rel;
                            let e = s + qlen;
                            if s < eff_base && e > eff_base && !is_excluded(s, e) {
                                return Some(s..e);
                            }
                            off += rel + 1;
                        }
                        &[]
                    };
                    if !bridge.is_empty() {
                        let bridge_base = eff_base - tail_len;
                        let mut off = 0usize;
                        while let Some(rel) = finder.find(&bridge[off..]) {
                            let s = bridge_base + off + rel;
                            let e = s + qlen;
                            if s < eff_base && e > eff_base && !is_excluded(s, e) {
                                return Some(s..e);
                            }
                            off += rel + 1;
                        }
                    }
                }

                let mut off = 0usize;
                while let Some(rel) = finder.find(&cb[off..]) {
                    let s = eff_base + off + rel;
                    let e = s + qlen;
                    if !is_excluded(s, e) {
                        return Some(s..e);
                    }
                    off += rel + qlen;
                }

                if qlen > 1 {
                    let keep = qlen - 1;
                    if keep <= 128 {
                        if cb.len() >= keep {
                            tail[..keep].copy_from_slice(&cb[cb.len() - keep..]);
                            tail_len = keep;
                        } else {
                            let total_have = tail_len + cb.len();
                            if total_have > keep {
                                let drop_n = total_have - keep;
                                tail.copy_within(drop_n..tail_len, 0);
                                tail_len -= drop_n;
                            }
                            tail[tail_len..tail_len + cb.len()].copy_from_slice(cb);
                            tail_len += cb.len();
                        }
                    } else if cb.len() >= keep {
                        tail_vec.clear();
                        tail_vec.extend_from_slice(&cb[cb.len() - keep..]);
                        tail_len = keep;
                    } else {
                        let total_have = tail_vec.len() + cb.len();
                        if total_have > keep {
                            tail_vec.drain(0..(total_have - keep));
                        }
                        tail_vec.extend_from_slice(cb);
                        tail_len = tail_vec.len();
                    }
                }
                chunk_base += raw_bytes.len();
            }
            None
        };

        scan_range(start..total).or_else(|| {
            let wrap_end = (start + qlen - 1).min(total);
            scan_range(0..wrap_end)
        })
    }

    pub fn find_next_literal(
        buf: &TextBuffer,
        needle: &str,
        from: usize,
        exclude: &[Range<usize>],
    ) -> Option<Range<usize>> {
        let mut sels: Vec<Selection> = exclude.iter().map(|r| Selection::new(r.start, r.end)).collect();
        sels.sort_unstable_by_key(|s| (s.start(), s.end()));
        Self::find_next_literal_sorted(buf, needle, from, &sels)
    }
}
