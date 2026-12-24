use std::ops::Range;

use crate::buffer::TextBuffer;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub sticky_x: Option<f32>,
}

impl Selection {
    #[inline]
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
            sticky_x: None,
        }
    }

    #[inline]
    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            sticky_x: None,
        }
    }

    #[inline]
    pub fn with_sticky(anchor: usize, head: usize, sticky_x: Option<f32>) -> Self {
        Self {
            anchor,
            head,
            sticky_x,
        }
    }

    #[inline]
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    #[inline]
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    #[inline]
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    #[inline]
    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }
}

#[inline]
fn selections_overlap(last: &Selection, sel: &Selection) -> bool {
    if last.is_empty() && sel.is_empty() {
        sel.start() == last.start()
    } else {
        sel.start() < last.end() || (last.is_empty() && sel.start() == last.start())
    }
}

/// Strictly sorted, non-overlapping, always non-empty set of selections.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectionSet {
    pub ranges: Vec<Selection>,
    pub primary: usize,
}

impl Default for SelectionSet {
    fn default() -> Self {
        Self::single(0)
    }
}

impl SelectionSet {
    #[inline]
    pub fn single(pos: usize) -> Self {
        Self {
            ranges: vec![Selection::caret(pos)],
            primary: 0,
        }
    }

    #[inline]
    pub fn from_range(anchor: usize, head: usize) -> Self {
        Self {
            ranges: vec![Selection::new(anchor, head)],
            primary: 0,
        }
    }

    pub fn from_ranges(mut ranges: Vec<Selection>, primary: usize) -> Self {
        if ranges.is_empty() {
            return Self::single(0);
        }
        if ranges.len() == 1 {
            return Self { ranges, primary: 0 };
        }
        let primary_idx = primary.min(ranges.len() - 1);

        // Zero-allocation fast path when already strictly sorted and non-overlapping (99% of multi-cursor ops).
        let already_clean = ranges.windows(2).all(|w| {
            (w[0].start(), w[0].end()) <= (w[1].start(), w[1].end())
                && !selections_overlap(&w[0], &w[1])
        });
        if already_clean {
            return Self {
                ranges,
                primary: primary_idx,
            };
        }

        let mut tagged: Vec<(Selection, bool)> = ranges
            .drain(..)
            .enumerate()
            .map(|(i, s)| (s, i == primary_idx))
            .collect();
        tagged.sort_by_key(|(s, _)| (s.start(), s.end()));

        let mut merged: Vec<Selection> = Vec::with_capacity(tagged.len());
        let mut new_primary = 0usize;

        for (sel, is_primary) in tagged {
            if let Some(last) = merged.last_mut() {
                if selections_overlap(last, &sel) {
                    let s = last.start().min(sel.start());
                    let e = last.end().max(sel.end());
                    let rev = if is_primary {
                        sel.is_reversed()
                    } else {
                        last.is_reversed()
                    };
                    let sticky = if is_primary {
                        sel.sticky_x
                    } else {
                        last.sticky_x
                    };
                    *last = if rev {
                        Selection::with_sticky(e, s, sticky)
                    } else {
                        Selection::with_sticky(s, e, sticky)
                    };
                    if is_primary {
                        new_primary = merged.len() - 1;
                    }
                    continue;
                }
            }
            if is_primary {
                new_primary = merged.len();
            }
            merged.push(sel);
        }

        let max_primary = merged.len().saturating_sub(1);
        Self {
            ranges: merged,
            primary: new_primary.min(max_primary),
        }
    }

    pub fn normalized(mut self, buf: &TextBuffer) -> Self {
        let len = buf.len_bytes();
        if buf.is_ascii_only() {
            for s in &mut self.ranges {
                s.anchor = s.anchor.min(len);
                s.head = s.head.min(len);
            }
        } else {
            for s in &mut self.ranges {
                s.anchor = buf.clamp_to_grapheme(s.anchor);
                s.head = buf.clamp_to_grapheme(s.head);
            }
        }
        Self::from_ranges(self.ranges, self.primary)
    }

    #[inline]
    pub fn primary_sel(&self) -> Selection {
        self.ranges[self.primary.min(self.ranges.len() - 1)]
    }

    #[inline]
    pub fn is_multi(&self) -> bool {
        self.ranges.len() > 1
    }

    pub fn collapse_to_primary(&self) -> Self {
        let p = self.primary_sel();
        Self::from_range(p.anchor, p.head)
    }

    pub fn clear_sticky_x(&mut self) {
        for s in &mut self.ranges {
            s.sticky_x = None;
        }
    }

    pub fn move_left(&self, buf: &TextBuffer, word: bool, extend: bool) -> Self {
        let next = self
            .ranges
            .iter()
            .map(|s| {
                if !extend && !s.is_empty() && !word {
                    return Selection::caret(s.start());
                }
                let head = if word {
                    buf.prev_word(s.head)
                } else {
                    buf.prev_grapheme(s.head)
                };
                if extend {
                    Selection::new(s.anchor, head)
                } else {
                    Selection::caret(head)
                }
            })
            .collect();
        Self::from_ranges(next, self.primary)
    }

    pub fn move_right(&self, buf: &TextBuffer, word: bool, extend: bool) -> Self {
        let next = self
            .ranges
            .iter()
            .map(|s| {
                if !extend && !s.is_empty() && !word {
                    return Selection::caret(s.end());
                }
                let head = if word {
                    buf.next_word(s.head)
                } else {
                    buf.next_grapheme(s.head)
                };
                if extend {
                    Selection::new(s.anchor, head)
                } else {
                    Selection::caret(head)
                }
            })
            .collect();
        Self::from_ranges(next, self.primary)
    }

    pub fn move_line_home(&self, buf: &TextBuffer, extend: bool) -> Self {
        let next = self
            .ranges
            .iter()
            .map(|s| {
                let line = buf.byte_to_line(s.head);
                let head = buf.line_start_byte(line);
                if extend {
                    Selection::new(s.anchor, head)
                } else {
                    Selection::caret(head)
                }
            })
            .collect();
        Self::from_ranges(next, self.primary)
    }

    pub fn move_line_end(&self, buf: &TextBuffer, extend: bool) -> Self {
        let next = self
            .ranges
            .iter()
            .map(|s| {
                let line = buf.byte_to_line(s.head);
                let head = buf.line_end_byte(line);
                if extend {
                    Selection::new(s.anchor, head)
                } else {
                    Selection::caret(head)
                }
            })
            .collect();
        Self::from_ranges(next, self.primary)
    }

    pub fn move_doc_start(&self, extend: bool) -> Self {
        if extend {
            let p = self.primary_sel();
            Self::from_range(p.anchor, 0)
        } else {
            Self::single(0)
        }
    }

    pub fn move_doc_end(&self, buf: &TextBuffer, extend: bool) -> Self {
        let end = buf.len_bytes();
        if extend {
            let p = self.primary_sel();
            Self::from_range(p.anchor, end)
        } else {
            Self::single(end)
        }
    }

    pub fn select_all(buf: &TextBuffer) -> Self {
        Self::from_range(0, buf.len_bytes())
    }

    /// Creates one caret at the end of each line touched by a multi-line selection.
    /// Returns `None` if no selection spans multiple lines.
    pub fn add_line_end_cursors(&self, buf: &TextBuffer) -> Option<Self> {
        let mut carets = Vec::new();
        for sel in &self.ranges {
            let start = sel.start();
            let end = sel.end();
            if end <= start {
                continue;
            }
            let first_line = buf.byte_to_line(start);
            let last_line = buf.byte_to_line(end.saturating_sub(1));
            if last_line > first_line {
                for line in first_line..=last_line {
                    carets.push(Selection::caret(buf.line_end_byte(line)));
                }
            }
        }
        if carets.len() < 2 {
            return None;
        }
        let primary = carets.len() - 1;
        Some(Self::from_ranges(carets, primary))
    }

    /// Distinct logical lines touched by the selection set (excluding a line if
    /// a non-empty selection ends right at column 0 of that line).
    pub fn touched_lines(&self, buf: &TextBuffer) -> Vec<usize> {
        let mut lines = Vec::new();
        for sel in &self.ranges {
            let first = buf.byte_to_line(sel.start());
            let last = if !sel.is_empty() {
                buf.byte_to_line(sel.end().saturating_sub(1))
            } else {
                first
            };
            for line in first..=last {
                if lines.last().copied() != Some(line) {
                    lines.push(line);
                }
            }
        }
        lines.sort_unstable();
        lines.dedup();
        lines
    }
}
