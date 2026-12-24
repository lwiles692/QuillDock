use std::borrow::Cow;

use ropey::RopeBuilder;

use crate::buffer::{normalize_line_endings, TextBuffer};
use crate::selection::SelectionSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditOp {
    pub start: usize,
    pub end: usize,
    pub insert: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputEditRecord {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start_point: (usize, usize),
    pub old_end_point: (usize, usize),
    pub new_end_point: (usize, usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeSet {
    /// Sorted, non-overlapping edits addressed in the PRE-edit buffer coordinates.
    pub ops: Vec<EditOp>,
}

const BULK_APPLY_THRESHOLD: usize = 32;

#[inline]
fn advance_point(pt: (usize, usize), s: &str) -> (usize, usize) {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return pt;
    }
    match memchr::memrchr(b'\n', bytes) {
        Some(last_nl) => {
            let nls = memchr::memchr_iter(b'\n', &bytes[..=last_nl]).count();
            (pt.0 + nls, bytes.len() - 1 - last_nl)
        }
        None => (pt.0, pt.1 + bytes.len()),
    }
}

#[inline]
fn normalized_insert_len(s: &str) -> usize {
    let bytes = s.as_bytes();
    if memchr::memchr(b'\r', bytes).is_none() {
        return bytes.len();
    }
    let mut crlf_pairs = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = memchr::memchr(b'\r', &bytes[pos..]) {
        let idx = pos + rel;
        if idx + 1 < bytes.len() && bytes[idx + 1] == b'\n' {
            crlf_pairs += 1;
            pos = idx + 2;
        } else {
            pos = idx + 1;
        }
    }
    bytes.len() - crlf_pairs
}

impl ChangeSet {
    pub fn single(start: usize, end: usize, insert: impl Into<String>) -> Self {
        Self {
            ops: vec![EditOp {
                start: start.min(end),
                end: start.max(end),
                insert: insert.into(),
            }],
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    fn sorted_ops(&self) -> Cow<'_, [EditOp]> {
        let already_sorted = self
            .ops
            .windows(2)
            .all(|w| (w[0].start, w[0].end) <= (w[1].start, w[1].end));
        if already_sorted {
            Cow::Borrowed(&self.ops)
        } else {
            let mut v = self.ops.clone();
            v.sort_by_key(|op| (op.start, op.end));
            Cow::Owned(v)
        }
    }

    /// Applies this `ChangeSet` to `buf`, returning the exact inverse `ChangeSet`
    /// plus `InputEditRecord`s in sequential post-previous-edit coordinates for Tree-sitter.
    /// Automatically switches to a linear O(N + M) `RopeBuilder` stream for bulk multi-cursor / replace-all edits.
    pub fn apply(&self, buf: &mut TextBuffer) -> (ChangeSet, Vec<InputEditRecord>) {
        if self.ops.is_empty() {
            return (ChangeSet::default(), Vec::new());
        }
        let sorted = self.sorted_ops();
        if sorted.len() >= BULK_APPLY_THRESHOLD {
            return Self::apply_bulk(&sorted, buf);
        }

        let mut inverse_ops = Vec::with_capacity(sorted.len());
        let mut records = Vec::with_capacity(sorted.len());
        let mut delta: isize = 0;

        for op in sorted.iter() {
            let start = (op.start as isize + delta).max(0) as usize;
            let end = (op.end as isize + delta).max(start as isize) as usize;
            let start_point = buf.byte_to_point(start);
            let old_end_point = if end == start {
                start_point
            } else {
                buf.byte_to_point(end)
            };

            let (norm, _) = normalize_line_endings(&op.insert);
            let insert_len = norm.len();
            let removed = buf.replace_bytes(start..end, &norm);
            let new_end = start + insert_len;
            let new_end_point = advance_point(start_point, &norm);

            records.push(InputEditRecord {
                start_byte: start,
                old_end_byte: end,
                new_end_byte: new_end,
                start_point,
                old_end_point,
                new_end_point,
            });

            inverse_ops.push(EditOp {
                start,
                end: new_end,
                insert: removed,
            });

            delta += insert_len as isize - (end as isize - start as isize);
        }

        (ChangeSet { ops: inverse_ops }, records)
    }

    fn apply_bulk(sorted: &[EditOp], buf: &mut TextBuffer) -> (ChangeSet, Vec<InputEditRecord>) {
        let old_len = buf.len_bytes();
        let mut builder = RopeBuilder::new();
        let mut inverse_ops = Vec::with_capacity(sorted.len());
        let mut records = Vec::with_capacity(sorted.len());

        let mut prev_old_end = 0usize;
        let mut post_byte = 0usize;
        let mut post_point = (0usize, 0usize);

        for op in sorted {
            let s_old = op.start.min(old_len).max(prev_old_end);
            let e_old = op.end.min(old_len).max(s_old);

            if s_old > prev_old_end {
                let gap = buf.rope().byte_slice(prev_old_end..s_old);
                for chunk in gap.chunks() {
                    builder.append(chunk);
                    post_point = advance_point(post_point, chunk);
                }
                post_byte += s_old - prev_old_end;
            }

            let start_byte = post_byte;
            let start_point = post_point;

            let removed = if e_old > s_old {
                buf.with_byte_slice(s_old..e_old, |s| s.to_string())
            } else {
                String::new()
            };
            let old_end_byte = start_byte + removed.len();
            let old_end_point = advance_point(start_point, &removed);

            let (norm, _) = normalize_line_endings(&op.insert);
            let insert_len = norm.len();
            if !norm.is_empty() {
                builder.append(&norm);
            }
            let new_end_byte = start_byte + insert_len;
            let new_end_point = advance_point(start_point, &norm);

            records.push(InputEditRecord {
                start_byte,
                old_end_byte,
                new_end_byte,
                start_point,
                old_end_point,
                new_end_point,
            });

            inverse_ops.push(EditOp {
                start: start_byte,
                end: new_end_byte,
                insert: removed,
            });

            post_byte = new_end_byte;
            post_point = new_end_point;
            prev_old_end = e_old;
        }

        if prev_old_end < old_len {
            let tail = buf.rope().byte_slice(prev_old_end..old_len);
            for chunk in tail.chunks() {
                builder.append(chunk);
            }
        }

        buf.set_rope(builder.finish());
        (ChangeSet { ops: inverse_ops }, records)
    }

    /// Precomputes `(start, end, norm_insert_len)` for O(S + M) two-pointer coordinate mapping.
    pub fn compiled_mapper(&self) -> ChangeMapper {
        let sorted = self.sorted_ops();
        let mut ops = Vec::with_capacity(sorted.len());
        for op in sorted.iter() {
            ops.push((op.start, op.end, normalized_insert_len(&op.insert)));
        }
        ChangeMapper { ops }
    }

    /// Maps a byte offset from PRE-edit coordinates to POST-edit coordinates.
    pub fn map_byte_post(&self, byte: usize) -> usize {
        let mut delta: isize = 0;
        for op in &self.ops {
            if byte <= op.start {
                break;
            }
            let norm_len = normalized_insert_len(&op.insert);
            if byte >= op.end {
                delta += norm_len as isize - (op.end as isize - op.start as isize);
            } else {
                return (op.start as isize + delta + norm_len as isize).max(0) as usize;
            }
        }
        (byte as isize + delta).max(0) as usize
    }
}

/// Stateful O(1)-amortized monotonic mapper for shifting sorted spans/blocks across a `ChangeSet` in O(S + M).
pub struct ChangeMapper {
    /// `(pre_start, pre_end, insert_len)` sorted by `pre_start`.
    ops: Vec<(usize, usize, usize)>,
}

impl ChangeMapper {
    #[inline]
    pub fn is_single(&self) -> Option<(usize, usize, usize)> {
        if self.ops.len() == 1 {
            Some(self.ops[0])
        } else {
            None
        }
    }

    #[inline]
    pub fn map_with_cursor(&self, byte: usize, cursor: &mut usize, cum_delta: &mut isize) -> usize {
        while *cursor < self.ops.len() && self.ops[*cursor].1 <= byte {
            let (s, e, ins) = self.ops[*cursor];
            *cum_delta += ins as isize - (e as isize - s as isize);
            *cursor += 1;
        }
        if *cursor < self.ops.len() {
            let (s, _e, ins) = self.ops[*cursor];
            if byte > s {
                return (s as isize + *cum_delta + ins as isize).max(0) as usize;
            }
        }
        (byte as isize + *cum_delta).max(0) as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndoGroupKind {
    Typing,
    Delete,
    Atomic,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub forward: ChangeSet,
    pub inverse: ChangeSet,
    pub before_sel: SelectionSet,
    pub after_sel: SelectionSet,
    pub timestamp_ms: u64,
    pub kind: UndoGroupKind,
    pub single_cursor: bool,
}

const COALESCE_WINDOW_MS: u64 = 600;
const MAX_HISTORY_ENTRIES: usize = 512;

#[derive(Debug, Default)]
pub struct History {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn peek_undo_inverse_cloned(&self) -> Option<ChangeSet> {
        self.undo_stack.last().map(|e| e.inverse.clone())
    }

    pub fn peek_redo_forward_cloned(&self) -> Option<ChangeSet> {
        self.redo_stack.last().map(|e| e.forward.clone())
    }

    pub fn record(&mut self, entry: HistoryEntry) {
        self.redo_stack.clear();
        if entry.single_cursor
            && entry.kind != UndoGroupKind::Atomic
            && entry.forward.ops.len() == 1
            && entry.inverse.ops.len() == 1
        {
            if let Some(prev) = self.undo_stack.last_mut() {
                if prev.single_cursor
                    && prev.kind == entry.kind
                    && prev.forward.ops.len() == 1
                    && prev.inverse.ops.len() == 1
                    && entry.timestamp_ms.saturating_sub(prev.timestamp_ms) <= COALESCE_WINDOW_MS
                {
                    let pf = &mut prev.forward.ops[0];
                    let pi = &mut prev.inverse.ops[0];
                    let nf = &entry.forward.ops[0];
                    let ni = &entry.inverse.ops[0];

                    // Coalesce contiguous forward typing.
                    if entry.kind == UndoGroupKind::Typing
                        && pf.end == pf.start
                        && nf.end == nf.start
                        && nf.start == pf.start + pf.insert.len()
                        && !nf.insert.contains('\n')
                        && !pf.insert.contains('\n')
                    {
                        pf.insert.push_str(&nf.insert);
                        pi.end = ni.end;
                        prev.after_sel = entry.after_sel;
                        prev.timestamp_ms = entry.timestamp_ms;
                        return;
                    }

                    // Coalesce contiguous backspace deletion.
                    if entry.kind == UndoGroupKind::Delete
                        && nf.insert.is_empty()
                        && pf.insert.is_empty()
                        && nf.end == pf.start
                        && !ni.insert.contains('\n')
                        && !pi.insert.contains('\n')
                    {
                        pf.start = nf.start;
                        let mut merged_removed = ni.insert.clone();
                        merged_removed.push_str(&pi.insert);
                        pi.start = ni.start;
                        pi.end = ni.start;
                        pi.insert = merged_removed;
                        prev.after_sel = entry.after_sel;
                        prev.timestamp_ms = entry.timestamp_ms;
                        return;
                    }
                }
            }
        }

        self.undo_stack.push(entry);
        if self.undo_stack.len() > MAX_HISTORY_ENTRIES {
            let overflow = self.undo_stack.len() - MAX_HISTORY_ENTRIES;
            self.undo_stack.drain(0..overflow);
        }
    }

    pub fn undo(&mut self, buf: &mut TextBuffer) -> Option<(SelectionSet, Vec<InputEditRecord>)> {
        let entry = self.undo_stack.pop()?;
        let (_, records) = entry.inverse.apply(buf);
        let sel = entry.before_sel.clone();
        self.redo_stack.push(entry);
        Some((sel, records))
    }

    pub fn redo(&mut self, buf: &mut TextBuffer) -> Option<(SelectionSet, Vec<InputEditRecord>)> {
        let entry = self.redo_stack.pop()?;
        let (_, records) = entry.forward.apply(buf);
        let sel = entry.after_sel.clone();
        self.undo_stack.push(entry);
        Some((sel, records))
    }
}
