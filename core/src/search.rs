use std::ops::Range;

use regex::{Regex, RegexBuilder};

use crate::buffer::TextBuffer;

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
}

const MAX_MATCHES: usize = 50_000;
const REGEX_SIZE_LIMIT: usize = 1 << 20;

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

    fn recompile(&mut self) {
        self.invalid_regex = false;
        self.compiled = None;
        if self.query.is_empty() {
            return;
        }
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
        let Some(re) = &self.compiled else {
            self.active = None;
            return;
        };
        if buf.is_empty() {
            self.active = None;
            return;
        }
        let text = buf.rope().to_string();
        for m in re.find_iter(&text) {
            if m.start() == m.end() {
                continue;
            }
            self.matches.push(m.start()..m.end());
            if self.matches.len() >= MAX_MATCHES {
                break;
            }
        }
        if self.matches.is_empty() {
            self.active = None;
            return;
        }
        if let Some(pos) = preferred_from {
            let idx = self
                .matches
                .iter()
                .position(|r| r.start >= pos)
                .unwrap_or(0);
            self.active = Some(idx);
        } else if let Some(a) = self.active {
            self.active = Some(a.min(self.matches.len() - 1));
        } else {
            self.active = Some(0);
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

    pub fn replacement_for(&self, text: &str, range: Range<usize>, replacement: &str) -> String {
        if !self.options.regex {
            return replacement.to_string();
        }
        let Some(re) = &self.compiled else {
            return replacement.to_string();
        };
        re.replace(&text[range], replacement).into_owned()
    }

    pub fn matches_in_range(&self, range: Range<usize>) -> Vec<(Range<usize>, bool)> {
        if self.matches.is_empty() {
            return Vec::new();
        }
        // Binary search to first match whose end > range.start.
        let first = self
            .matches
            .partition_point(|m| m.end <= range.start);
        let mut out = Vec::new();
        for (idx, m) in self.matches.iter().enumerate().skip(first) {
            if m.start >= range.end {
                break;
            }
            out.push((m.clone(), self.active == Some(idx)));
        }
        out
    }

    /// Finds the next occurrence of `needle` after `from`, wrapping around if needed.
    pub fn find_next_literal(
        buf: &TextBuffer,
        needle: &str,
        from: usize,
        exclude: &[Range<usize>],
    ) -> Option<Range<usize>> {
        if needle.is_empty() {
            return None;
        }
        let text = buf.rope().to_string();
        let start = buf.clamp_to_char_boundary(from);
        let scan = |haystack: &str, base: usize| -> Option<Range<usize>> {
            let mut offset = 0;
            while let Some(rel) = haystack[offset..].find(needle) {
                let s = base + offset + rel;
                let e = s + needle.len();
                if !exclude.iter().any(|r| r.start < e && s < r.end) {
                    return Some(s..e);
                }
                offset += rel + needle.len();
            }
            None
        };
        scan(&text[start..], start).or_else(|| scan(&text[..start.min(text.len())], 0))
    }
}
