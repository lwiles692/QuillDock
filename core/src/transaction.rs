use crate::buffer::TextBuffer;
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

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Applies this `ChangeSet` to `buf`, returning the exact inverse `ChangeSet`
    /// plus `InputEditRecord`s in sequential post-previous-edit coordinates for Tree-sitter.
    pub fn apply(&self, buf: &mut TextBuffer) -> (ChangeSet, Vec<InputEditRecord>) {
        let mut sorted = self.ops.clone();
        sorted.sort_by_key(|op| (op.start, op.end));

        let mut inverse_ops = Vec::with_capacity(sorted.len());
        let mut records = Vec::with_capacity(sorted.len());
        let mut delta: isize = 0;

        for op in sorted {
            let start = (op.start as isize + delta).max(0) as usize;
            let end = (op.end as isize + delta).max(start as isize) as usize;
            let start_point = buf.byte_to_point(start);
            let old_end_point = buf.byte_to_point(end);

            let (norm, _) = crate::buffer::normalize_line_endings(&op.insert);
            let insert_len = norm.len();
            let removed = buf.replace_bytes(start..end, &norm);
            let new_end = start + insert_len;
            let new_end_point = buf.byte_to_point(new_end);

            records.push(InputEditRecord {
                start_byte: start,
                old_end_byte: end,
                new_end_byte: new_end,
                start_point,
                old_end_point,
                new_end_point,
            });

            // Store inverse op in post-edit coordinates.
            inverse_ops.push(EditOp {
                start,
                end: new_end,
                insert: removed,
            });

            delta += insert_len as isize - (end as isize - start as isize);
        }

        (ChangeSet { ops: inverse_ops }, records)
    }

    /// Maps a byte offset from PRE-edit coordinates to POST-edit coordinates.
    pub fn map_byte_post(&self, byte: usize) -> usize {
        let mut delta: isize = 0;
        for op in &self.ops {
            if byte <= op.start {
                break;
            }
            let norm_len = crate::buffer::normalize_line_endings(&op.insert).0.len();
            if byte >= op.end {
                delta += norm_len as isize - (op.end as isize - op.start as isize);
            } else {
                // Inside deleted range: clamp to end of insertion.
                return (op.start as isize + delta + norm_len as isize).max(0) as usize;
            }
        }
        (byte as isize + delta).max(0) as usize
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
