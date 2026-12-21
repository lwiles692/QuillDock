use std::ops::Range;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::buffer::{normalize_line_endings, TextBuffer};
use crate::command::Command;
use crate::draft::{self, DraftSnapshot};
use crate::highlight::{AsyncReadyCallback, Highlighter};
use crate::ime::ImeState;
use crate::json_tool::{process_json, JsonError, JsonErrorKind, JsonOp, JsonOutcome};
use crate::sql_tool::{process_sql, SqlOp, SqlOutcome};
use crate::search::{SearchOptions, SearchState};
use crate::segment::LanguageMode;
use crate::selection::{Selection, SelectionSet};
use crate::transaction::{ChangeSet, EditOp, History, HistoryEntry, UndoGroupKind};
use crate::viewport::{build_line_snapshot, LineSnapshot};

pub const INDENT_WIDTH: usize = 2;

pub const DIRTY_NONE: u32 = 0;
pub const DIRTY_TEXT: u32 = 1 << 0;
pub const DIRTY_STYLE: u32 = 1 << 1;
pub const DIRTY_SELECTION: u32 = 1 << 2;
pub const DIRTY_SEARCH: u32 = 1 << 3;
pub const DIRTY_FONT: u32 = 1 << 4;
pub const DIRTY_STATUS: u32 = 1 << 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonActionResult {
    Applied { is_selection: bool, pretty: bool },
    AlreadyFormatted { is_selection: bool, pretty: bool },
    Valid { is_selection: bool },
    Error { is_selection: bool, error: JsonError },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlActionResult {
    Applied { is_selection: bool, pretty: bool },
    AlreadyFormatted { is_selection: bool, pretty: bool },
    Empty { is_selection: bool },
    TooLarge { is_selection: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchStats {
    pub count: usize,
    pub active_index: i32, // -1 if none
    pub invalid_regex: bool,
}

pub struct Editor {
    pub buffer: TextBuffer,
    pub selections: SelectionSet,
    pub history: History,
    pub ime: ImeState,
    pub highlighter: Highlighter,
    pub search: SearchState,
    pub font_size: f32,
    pub json_error_range: Option<Range<usize>>,
    pub restored_from_crash: bool,
    draft_path: Option<PathBuf>,
    draft_dirty: bool,
    last_edit_ms: u64,
    cleaned_exit: bool,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Editor {
    pub fn new(draft_path: Option<PathBuf>, on_async_ready: Option<AsyncReadyCallback>) -> Self {
        let mut buffer = TextBuffer::new();
        let mut selections = SelectionSet::single(0);
        let mut mode = LanguageMode::Auto;
        let mut restored_from_crash = false;

        if let Some(ref path) = draft_path {
            if let Some(snap) = draft::load_if_valid(path) {
                buffer = TextBuffer::from_text(&snap.text);
                selections = snap.selections.normalized(&buffer);
                mode = LanguageMode::from_u8(snap.mode);
                restored_from_crash = true;
            }
        }

        let mut highlighter = Highlighter::new(on_async_ready);
        highlighter.set_mode(mode, buffer.rope());

        Self {
            buffer,
            selections,
            history: History::new(),
            ime: ImeState::default(),
            highlighter,
            search: SearchState::default(),
            font_size: 16.0,
            json_error_range: None,
            restored_from_crash,
            draft_path,
            draft_dirty: false,
            last_edit_ms: 0,
            cleaned_exit: false,
        }
    }

    pub fn mode(&self) -> LanguageMode {
        self.highlighter.mode()
    }

    pub fn set_mode(&mut self, mode: LanguageMode) -> u32 {
        self.highlighter.set_mode(mode, self.buffer.rope());
        self.mark_draft_dirty();
        DIRTY_STYLE | DIRTY_FONT
    }

    pub fn poll_async(&mut self) -> u32 {
        if self.highlighter.poll_async() {
            DIRTY_STYLE
        } else {
            DIRTY_NONE
        }
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty() && !self.ime.is_composing()
    }

    pub fn line_count(&self) -> usize {
        self.buffer.line_count()
    }

    pub fn line_snapshot(&self, line_index: usize) -> LineSnapshot {
        let default_mono = !matches!(self.mode(), LanguageMode::Auto | LanguageMode::Plain);
        build_line_snapshot(
            &self.buffer,
            &self.selections,
            &self.ime,
            &self.highlighter.snapshot,
            &self.search,
            self.json_error_range.as_ref(),
            line_index,
            default_mono,
        )
    }

    fn mark_draft_dirty(&mut self) {
        self.draft_dirty = true;
        self.last_edit_ms = now_ms();
    }

    /// Writes the crash-recovery draft if dirty and idle for at least `debounce_ms`.
    pub fn tick_draft(&mut self, debounce_ms: u64) -> bool {
        if !self.draft_dirty || self.cleaned_exit {
            return false;
        }
        let Some(ref path) = self.draft_path else {
            return false;
        };
        if debounce_ms > 0 && now_ms().saturating_sub(self.last_edit_ms) < debounce_ms {
            return false;
        }
        let snap = DraftSnapshot {
            mode: self.mode() as u8,
            selections: self.selections.clone(),
            text: self.buffer.export_all(false),
        };
        let ok = draft::save_atomic(path, &snap).is_ok();
        if ok {
            self.draft_dirty = false;
        }
        ok
    }

    /// Explicitly requested application quit: wipes crash draft securely.
    pub fn clean_exit(&mut self) {
        self.cleaned_exit = true;
        self.draft_dirty = false;
        if let Some(ref path) = self.draft_path {
            let _ = draft::secure_delete(path);
        }
    }

    fn apply_changeset(
        &mut self,
        cs: ChangeSet,
        after_sel: SelectionSet,
        kind: UndoGroupKind,
    ) -> u32 {
        if cs.is_empty() {
            return DIRTY_NONE;
        }
        let before_sel = self.selections.clone();
        let single_cursor = before_sel.ranges.len() == 1;
        let (inverse, records) = cs.apply(&mut self.buffer);
        let after = after_sel.normalized(&self.buffer);
        self.selections = after.clone();
        self.history.record(HistoryEntry {
            forward: cs.clone(),
            inverse,
            before_sel,
            after_sel: after,
            timestamp_ms: now_ms(),
            kind,
            single_cursor,
        });
        self.json_error_range = None;
        self.highlighter.schedule(self.buffer.rope(), &records, Some(&cs));
        if !self.search.query.is_empty() {
            self.search
                .refresh_matches(&self.buffer, Some(self.selections.primary_sel().start()));
        }
        self.mark_draft_dirty();
        DIRTY_TEXT | DIRTY_STYLE | DIRTY_SELECTION | DIRTY_SEARCH | DIRTY_STATUS
    }

    pub fn insert_text(&mut self, text: &str) -> u32 {
        self.insert_text_with_kind(text, UndoGroupKind::Typing)
    }

    pub fn insert_text_with_kind(&mut self, text: &str, kind: UndoGroupKind) -> u32 {
        self.ime.take_clear();
        if text.is_empty() {
            return DIRTY_NONE;
        }
        let (norm, _) = normalize_line_endings(text);
        let mut ops = Vec::with_capacity(self.selections.ranges.len());
        let mut new_ranges = Vec::with_capacity(self.selections.ranges.len());
        let mut delta: isize = 0;

        for sel in &self.selections.ranges {
            let s = sel.start();
            let e = sel.end();
            ops.push(EditOp {
                start: s,
                end: e,
                insert: norm.to_string(),
            });
            let new_pos = (s as isize + delta + norm.len() as isize).max(0) as usize;
            new_ranges.push(Selection::caret(new_pos));
            delta += norm.len() as isize - (e as isize - s as isize);
        }

        let after_sel = SelectionSet::from_ranges(new_ranges, self.selections.primary);
        let actual_kind = if self.selections.is_multi() || norm.contains('\n') || norm.chars().count() > 1 {
            UndoGroupKind::Atomic
        } else {
            kind
        };
        self.apply_changeset(ChangeSet { ops }, after_sel, actual_kind)
    }

    /// Multi-cursor aware paste: if line count matches cursor count, distributes one line per cursor.
    pub fn paste(&mut self, text: &str) -> u32 {
        self.ime.take_clear();
        if text.is_empty() {
            return DIRTY_NONE;
        }
        let (norm, _) = normalize_line_endings(text);
        let lines: Vec<&str> = norm.split('\n').collect();
        if self.selections.is_multi() && lines.len() == self.selections.ranges.len() {
            let mut ops = Vec::with_capacity(lines.len());
            let mut new_ranges = Vec::with_capacity(lines.len());
            let mut delta: isize = 0;
            for (sel, line_text) in self.selections.ranges.iter().zip(lines.iter()) {
                let s = sel.start();
                let e = sel.end();
                ops.push(EditOp {
                    start: s,
                    end: e,
                    insert: (*line_text).to_string(),
                });
                let new_pos = (s as isize + delta + line_text.len() as isize).max(0) as usize;
                new_ranges.push(Selection::caret(new_pos));
                delta += line_text.len() as isize - (e as isize - s as isize);
            }
            let after = SelectionSet::from_ranges(new_ranges, self.selections.primary);
            self.apply_changeset(ChangeSet { ops }, after, UndoGroupKind::Atomic)
        } else {
            self.insert_text_with_kind(&norm, UndoGroupKind::Atomic)
        }
    }

    /// Multi-cursor IME preedit update (preserves all secondary cursors!).
    pub fn ime_set_marked(&mut self, text: &str, sel_utf8: Range<usize>) -> u32 {
        self.ime.set_marked(text, sel_utf8);
        DIRTY_TEXT | DIRTY_SELECTION
    }

    pub fn ime_set_marked_utf16(&mut self, utf16: &[u16], sel_start: usize, sel_len: usize) -> u32 {
        self.ime.set_marked_utf16(utf16, sel_start, sel_len);
        DIRTY_TEXT | DIRTY_SELECTION
    }

    pub fn ime_commit(&mut self, text: &str) -> u32 {
        let was_composing = self.ime.take_clear().is_some();
        if text.is_empty() {
            return DIRTY_TEXT | DIRTY_SELECTION;
        }
        let kind = if !was_composing
            && !self.selections.is_multi()
            && text.chars().count() == 1
            && text != "\n"
        {
            UndoGroupKind::Typing
        } else {
            UndoGroupKind::Atomic
        };
        self.insert_text_with_kind(text, kind)
    }

    pub fn ime_cancel(&mut self) -> u32 {
        if self.ime.take_clear().is_some() {
            DIRTY_TEXT | DIRTY_SELECTION
        } else {
            DIRTY_NONE
        }
    }

    fn delete_selection_or(&mut self, forward: bool, word: bool, to_line_end: bool) -> u32 {
        self.ime.take_clear();
        let mut raw_intervals: Vec<(usize, usize)> = Vec::new();
        let mut anchors: Vec<usize> = Vec::with_capacity(self.selections.ranges.len());

        for sel in &self.selections.ranges {
            let (s, e) = if !sel.is_empty() {
                (sel.start(), sel.end())
            } else if to_line_end {
                let line = self.buffer.byte_to_line(sel.head);
                let le = self.buffer.line_end_byte(line);
                if le > sel.head {
                    (sel.head, le)
                } else {
                    (sel.head, self.buffer.next_grapheme(sel.head))
                }
            } else if forward {
                let end = if word {
                    self.buffer.next_word(sel.head)
                } else {
                    self.buffer.next_grapheme(sel.head)
                };
                (sel.head, end)
            } else {
                let start = if word {
                    self.buffer.prev_word(sel.head)
                } else {
                    self.buffer.prev_grapheme(sel.head)
                };
                (start, sel.head)
            };
            anchors.push(s);
            if s < e {
                raw_intervals.push((s, e));
            }
        }

        if raw_intervals.is_empty() {
            return DIRTY_NONE;
        }

        // Merge overlapping/adjacent deletion intervals before computing ops & caret mapping.
        raw_intervals.sort_unstable_by_key(|&(s, e)| (s, e));
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(raw_intervals.len());
        for (s, e) in raw_intervals {
            if let Some(last) = merged.last_mut() {
                if s <= last.1 {
                    last.1 = last.1.max(e);
                    continue;
                }
            }
            merged.push((s, e));
        }

        let ops: Vec<EditOp> = merged
            .iter()
            .map(|&(s, e)| EditOp {
                start: s,
                end: e,
                insert: String::new(),
            })
            .collect();

        let new_ranges: Vec<Selection> = anchors
            .into_iter()
            .map(|anchor| {
                let mut removed_before = 0usize;
                for &(ms, me) in &merged {
                    if me <= anchor {
                        removed_before += me - ms;
                    } else if ms < anchor {
                        removed_before += anchor - ms;
                        break;
                    } else {
                        break;
                    }
                }
                Selection::caret(anchor.saturating_sub(removed_before))
            })
            .collect();

        let kind = if !forward && !word && !to_line_end && self.selections.ranges.len() == 1 {
            UndoGroupKind::Delete
        } else {
            UndoGroupKind::Atomic
        };
        let after = SelectionSet::from_ranges(new_ranges, self.selections.primary);
        self.apply_changeset(ChangeSet { ops }, after, kind)
    }

    fn indent(&mut self, outdent: bool) -> u32 {
        self.ime.take_clear();
        let spaces = " ".repeat(INDENT_WIDTH);

        // Single-line Tab (no newline inside selection) inserts spaces at each caret/selection.
        if !outdent {
            let any_multiline = self.selections.ranges.iter().any(|s| {
                !s.is_empty()
                    && self
                        .buffer
                        .byte_to_line(s.start())
                        != self.buffer.byte_to_line(s.end().saturating_sub(1))
            });
            if !any_multiline {
                return self.insert_text_with_kind(&spaces, UndoGroupKind::Atomic);
            }
        }

        // Line-based indent / outdent (works seamlessly with multiple cursors!).
        let lines = self.selections.touched_lines(&self.buffer);
        let mut ops = Vec::new();
        let mut line_deltas: Vec<(usize, isize, usize)> = Vec::new(); // (line_start, delta, removed)

        for line in lines {
            let ls = self.buffer.line_start_byte(line);
            let le = self.buffer.line_end_byte(line);
            if outdent {
                let rem = self.buffer.leading_outdent_bytes(line, INDENT_WIDTH);
                if rem > 0 {
                    ops.push(EditOp {
                        start: ls,
                        end: ls + rem,
                        insert: String::new(),
                    });
                    line_deltas.push((ls, -(rem as isize), rem));
                }
            } else if le > ls {
                ops.push(EditOp {
                    start: ls,
                    end: ls,
                    insert: spaces.clone(),
                });
                line_deltas.push((ls, INDENT_WIDTH as isize, 0));
            }
        }

        if ops.is_empty() {
            return DIRTY_NONE;
        }

        let map_pos = |pos: usize, is_anchor_or_caret: bool| -> usize {
            let mut shift: isize = 0;
            for &(ls, d, rem) in &line_deltas {
                if d > 0 {
                    if pos > ls || (pos == ls && !is_anchor_or_caret) {
                        shift += d;
                    }
                } else if pos >= ls + rem {
                    shift += d;
                } else if pos > ls {
                    shift -= (pos - ls) as isize;
                }
            }
            (pos as isize + shift).max(0) as usize
        };

        let new_ranges = self
            .selections
            .ranges
            .iter()
            .map(|s| {
                let a = map_pos(s.anchor, s.anchor < s.head);
                let h = map_pos(s.head, s.head <= s.anchor);
                Selection::new(a, h)
            })
            .collect();
        let after = SelectionSet::from_ranges(new_ranges, self.selections.primary);
        self.apply_changeset(ChangeSet { ops }, after, UndoGroupKind::Atomic)
    }

    pub fn add_next_occurrence(&mut self) -> u32 {
        let p = self.selections.primary_sel();
        if p.is_empty() {
            let word = self.buffer.word_at(p.head);
            if word.start < word.end {
                let mut ranges = self.selections.ranges.clone();
                ranges[self.selections.primary] = Selection::new(word.start, word.end);
                self.selections = SelectionSet::from_ranges(ranges, self.selections.primary);
                return DIRTY_SELECTION;
            }
            return DIRTY_NONE;
        }
        let needle = self.buffer.slice_bytes(p.range());
        let exclude: Vec<Range<usize>> = self.selections.ranges.iter().map(|s| s.range()).collect();
        if let Some(found) = SearchState::find_next_literal(&self.buffer, &needle, p.end(), &exclude)
        {
            let mut ranges = self.selections.ranges.clone();
            ranges.push(Selection::new(found.start, found.end));
            let new_primary = ranges.len() - 1;
            self.selections = SelectionSet::from_ranges(ranges, new_primary);
            return DIRTY_SELECTION;
        }
        DIRTY_NONE
    }

    pub fn command(&mut self, cmd: Command) -> u32 {
        match cmd {
            Command::Newline => self.insert_text_with_kind("\n", UndoGroupKind::Atomic),
            Command::Backspace => self.delete_selection_or(false, false, false),
            Command::DeleteForward => self.delete_selection_or(true, false, false),
            Command::DeleteWordBackward => self.delete_selection_or(false, true, false),
            Command::DeleteWordForward => self.delete_selection_or(true, true, false),
            Command::DeleteToLineEnd => self.delete_selection_or(true, false, true),
            Command::Indent => self.indent(false),
            Command::Outdent => self.indent(true),

            Command::MoveLeft => {
                self.selections = self.selections.move_left(&self.buffer, false, false);
                DIRTY_SELECTION
            }
            Command::MoveRight => {
                self.selections = self.selections.move_right(&self.buffer, false, false);
                DIRTY_SELECTION
            }
            Command::MoveLeftExtend => {
                self.selections = self.selections.move_left(&self.buffer, false, true);
                DIRTY_SELECTION
            }
            Command::MoveRightExtend => {
                self.selections = self.selections.move_right(&self.buffer, false, true);
                DIRTY_SELECTION
            }
            Command::MoveWordLeft => {
                self.selections = self.selections.move_left(&self.buffer, true, false);
                DIRTY_SELECTION
            }
            Command::MoveWordRight => {
                self.selections = self.selections.move_right(&self.buffer, true, false);
                DIRTY_SELECTION
            }
            Command::MoveWordLeftExtend => {
                self.selections = self.selections.move_left(&self.buffer, true, true);
                DIRTY_SELECTION
            }
            Command::MoveWordRightExtend => {
                self.selections = self.selections.move_right(&self.buffer, true, true);
                DIRTY_SELECTION
            }
            Command::MoveLineHome => {
                self.selections = self.selections.move_line_home(&self.buffer, false);
                DIRTY_SELECTION
            }
            Command::MoveLineEnd => {
                self.selections = self.selections.move_line_end(&self.buffer, false);
                DIRTY_SELECTION
            }
            Command::MoveLineHomeExtend => {
                self.selections = self.selections.move_line_home(&self.buffer, true);
                DIRTY_SELECTION
            }
            Command::MoveLineEndExtend => {
                self.selections = self.selections.move_line_end(&self.buffer, true);
                DIRTY_SELECTION
            }
            Command::MoveDocStart => {
                self.selections = self.selections.move_doc_start(false);
                DIRTY_SELECTION
            }
            Command::MoveDocEnd => {
                self.selections = self.selections.move_doc_end(&self.buffer, false);
                DIRTY_SELECTION
            }
            Command::MoveDocStartExtend => {
                self.selections = self.selections.move_doc_start(true);
                DIRTY_SELECTION
            }
            Command::MoveDocEndExtend => {
                self.selections = self.selections.move_doc_end(&self.buffer, true);
                DIRTY_SELECTION
            }

            Command::SelectAll => {
                self.ime.take_clear();
                self.selections = SelectionSet::select_all(&self.buffer);
                DIRTY_SELECTION
            }
            Command::CollapseCursors => {
                if self.ime.is_composing() {
                    return self.ime_cancel();
                }
                if self.selections.is_multi() {
                    self.selections = self.selections.collapse_to_primary();
                    DIRTY_SELECTION
                } else {
                    DIRTY_NONE
                }
            }
            Command::AddLineCursors => {
                if let Some(next) = self.selections.add_line_end_cursors(&self.buffer) {
                    self.selections = next;
                    DIRTY_SELECTION
                } else {
                    DIRTY_NONE
                }
            }
            Command::AddNextOccurrence => self.add_next_occurrence(),

            Command::Undo => {
                self.ime.take_clear();
                if let Some((sel, records)) = self.history.undo(&mut self.buffer) {
                    self.selections = sel.normalized(&self.buffer);
                    self.json_error_range = None;
                    self.highlighter
                        .schedule(self.buffer.rope(), &records, None);
                    if !self.search.query.is_empty() {
                        self.search.refresh_matches(&self.buffer, None);
                    }
                    self.mark_draft_dirty();
                    DIRTY_TEXT | DIRTY_STYLE | DIRTY_SELECTION | DIRTY_SEARCH | DIRTY_STATUS
                } else {
                    DIRTY_NONE
                }
            }
            Command::Redo => {
                self.ime.take_clear();
                if let Some((sel, records)) = self.history.redo(&mut self.buffer) {
                    self.selections = sel.normalized(&self.buffer);
                    self.json_error_range = None;
                    self.highlighter
                        .schedule(self.buffer.rope(), &records, None);
                    if !self.search.query.is_empty() {
                        self.search.refresh_matches(&self.buffer, None);
                    }
                    self.mark_draft_dirty();
                    DIRTY_TEXT | DIRTY_STYLE | DIRTY_SELECTION | DIRTY_SEARCH | DIRTY_STATUS
                } else {
                    DIRTY_NONE
                }
            }

            Command::ZoomIn => {
                let next = (self.font_size + 1.0).min(32.0);
                if (next - self.font_size).abs() > f32::EPSILON {
                    self.font_size = next;
                    DIRTY_FONT
                } else {
                    DIRTY_NONE
                }
            }
            Command::ZoomOut => {
                let next = (self.font_size - 1.0).max(11.0);
                if (next - self.font_size).abs() > f32::EPSILON {
                    self.font_size = next;
                    DIRTY_FONT
                } else {
                    DIRTY_NONE
                }
            }
            Command::ZoomReset => {
                if (self.font_size - 16.0).abs() > f32::EPSILON {
                    self.font_size = 16.0;
                    DIRTY_FONT
                } else {
                    DIRTY_NONE
                }
            }
        }
    }

    pub fn copy_selection_text(&self) -> String {
        if self.selections.is_multi() {
            self.selections
                .ranges
                .iter()
                .map(|s| self.buffer.slice_bytes(s.range()))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            self.buffer.slice_bytes(self.selections.primary_sel().range())
        }
    }

    pub fn cut_selection_text(&mut self) -> (String, u32) {
        let copied = self.copy_selection_text();
        if self.selections.ranges.iter().all(|s| s.is_empty()) {
            return (String::new(), DIRTY_NONE);
        }
        let dirty = self.delete_selection_or(false, false, false);
        (copied, dirty)
    }

    pub fn export_all(&self, crlf: bool) -> String {
        self.buffer.export_all(crlf)
    }

    pub fn set_cursor_at_line_utf16(
        &mut self,
        line: usize,
        utf16_col: usize,
        extend: bool,
        add: bool,
    ) -> u32 {
        let r = self.buffer.line_content_bytes(line);
        let base_u16 = self.buffer.byte_to_utf16(r.start);
        let target_byte = self.buffer.clamp_to_grapheme(self.buffer.utf16_to_byte(base_u16 + utf16_col));
        let clamped = target_byte.clamp(r.start, r.end);
        self.ime.take_clear();

        if add {
            let mut ranges = self.selections.ranges.clone();
            ranges.push(Selection::caret(clamped));
            let primary = ranges.len() - 1;
            self.selections = SelectionSet::from_ranges(ranges, primary);
        } else if extend {
            let p = self.selections.primary_sel();
            self.selections = SelectionSet::from_range(p.anchor, clamped);
        } else {
            self.selections = SelectionSet::single(clamped);
        }
        DIRTY_SELECTION
    }

    pub fn select_word_at_line_utf16(&mut self, line: usize, utf16_col: usize) -> u32 {
        let r = self.buffer.line_content_bytes(line);
        let base_u16 = self.buffer.byte_to_utf16(r.start);
        let byte = self.buffer.utf16_to_byte(base_u16 + utf16_col).clamp(r.start, r.end);
        let w = self.buffer.word_at(byte);
        self.ime.take_clear();
        self.selections = SelectionSet::from_range(w.start, w.end);
        DIRTY_SELECTION
    }

    pub fn select_line_at(&mut self, line: usize) -> u32 {
        let r = self.buffer.line_full_bytes(line);
        self.ime.take_clear();
        self.selections = SelectionSet::from_range(r.start, r.end);
        DIRTY_SELECTION
    }

    pub fn search_stats(&self) -> SearchStats {
        SearchStats {
            count: self.search.matches.len(),
            active_index: self.search.active.map(|i| i as i32).unwrap_or(-1),
            invalid_regex: self.search.invalid_regex,
        }
    }

    pub fn find(&mut self, query: &str, options: SearchOptions) -> (u32, SearchStats) {
        let caret = self.selections.primary_sel().start();
        self.search.set_query(query, options, &self.buffer, caret);
        let mut dirty = DIRTY_SEARCH;
        if let Some(m) = self.search.active_match() {
            self.selections = SelectionSet::from_range(m.start, m.end);
            dirty |= DIRTY_SELECTION;
        }
        (dirty, self.search_stats())
    }

    pub fn find_step(&mut self, forward: bool) -> (u32, SearchStats) {
        let mut dirty = DIRTY_SEARCH;
        if let Some(m) = self.search.step(forward) {
            self.selections = SelectionSet::from_range(m.start, m.end);
            dirty |= DIRTY_SELECTION;
        }
        (dirty, self.search_stats())
    }

    pub fn replace_current(&mut self, replacement: &str) -> (u32, SearchStats) {
        if self.search.query.is_empty() {
            return (DIRTY_NONE, self.search_stats());
        }
        let Some(active_range) = self.search.active_match() else {
            return (DIRTY_NONE, self.search_stats());
        };
        let full = self.buffer.export_all(false);
        let repl = self.search.replacement_for(&full, active_range.clone(), replacement);
        let end = active_range.start + repl.len();
        let dirty = self.apply_changeset(
            ChangeSet::single(active_range.start, active_range.end, repl),
            SelectionSet::from_range(active_range.start, end),
            UndoGroupKind::Atomic,
        );
        self.search.refresh_matches(&self.buffer, Some(end));
        if let Some(next) = self.search.active_match() {
            self.selections = SelectionSet::from_range(next.start, next.end);
        }
        (dirty | DIRTY_SEARCH | DIRTY_SELECTION, self.search_stats())
    }

    pub fn replace_all(&mut self, replacement: &str) -> (u32, SearchStats) {
        if self.search.matches.is_empty() {
            return (DIRTY_NONE, self.search_stats());
        }
        let full = self.buffer.export_all(false);
        let mut ops = Vec::with_capacity(self.search.matches.len());
        let mut last_end = 0usize;
        let mut delta: isize = 0;
        for m in &self.search.matches {
            let repl = self.search.replacement_for(&full, m.clone(), replacement);
            delta += repl.len() as isize - (m.end as isize - m.start as isize);
            last_end = (m.start as isize + delta).max(0) as usize;
            ops.push(EditOp {
                start: m.start,
                end: m.end,
                insert: repl,
            });
        }
        let dirty = self.apply_changeset(
            ChangeSet { ops },
            SelectionSet::single(last_end),
            UndoGroupKind::Atomic,
        );
        self.search.refresh_matches(&self.buffer, Some(0));
        (dirty | DIRTY_SEARCH, self.search_stats())
    }

    pub fn clear_search(&mut self) -> u32 {
        if self.search.query.is_empty() && self.search.matches.is_empty() {
            return DIRTY_NONE;
        }
        self.search.clear();
        DIRTY_SEARCH
    }

    pub fn run_json(&mut self, op: JsonOp) -> (u32, JsonActionResult) {
        self.ime.take_clear();
        if self.selections.is_multi() {
            self.selections = self.selections.collapse_to_primary();
        }
        let sel = self.selections.primary_sel();
        let is_selection = !sel.is_empty();
        let range = if is_selection {
            sel.range()
        } else {
            0..self.buffer.len_bytes()
        };
        let input = self.buffer.slice_bytes(range.clone());
        let pretty = op == JsonOp::Pretty;

        match process_json(&input, op, false) {
            JsonOutcome::Valid => {
                self.json_error_range = None;
                (DIRTY_STATUS | DIRTY_STYLE, JsonActionResult::Valid { is_selection })
            }
            JsonOutcome::AlreadyFormatted => {
                self.json_error_range = None;
                (
                    DIRTY_STATUS | DIRTY_STYLE,
                    JsonActionResult::AlreadyFormatted {
                        is_selection,
                        pretty,
                    },
                )
            }
            JsonOutcome::Formatted(formatted) => {
                let new_len = formatted.len();
                let after = if is_selection {
                    SelectionSet::from_range(range.start, range.start + new_len)
                } else {
                    SelectionSet::single(0)
                };
                let dirty = self.apply_changeset(
                    ChangeSet::single(range.start, range.end, formatted),
                    after,
                    UndoGroupKind::Atomic,
                );
                (
                    dirty,
                    JsonActionResult::Applied {
                        is_selection,
                        pretty,
                    },
                )
            }
            JsonOutcome::Error(mut err) => {
                // Convert byte offset relative to slice into document byte offset for error underline.
                let doc_byte = (range.start + err.byte_offset).min(self.buffer.len_bytes());
                err.byte_offset = doc_byte;
                let end = if doc_byte < self.buffer.len_bytes() {
                    self.buffer.next_grapheme(doc_byte)
                } else {
                    doc_byte
                };
                self.json_error_range = Some(doc_byte..end);
                let _ = JsonErrorKind::None;
                (
                    DIRTY_STATUS | DIRTY_STYLE,
                    JsonActionResult::Error {
                        is_selection,
                        error: err,
                    },
                )
            }
        }
    }

    pub fn should_format_as_sql(&self) -> bool {
        if self.mode() == LanguageMode::Sql {
            return true;
        }
        if self.mode() != LanguageMode::Auto {
            return false;
        }
        let sel = self.selections.primary_sel();
        let slice = if !sel.is_empty() {
            self.buffer.slice_bytes(sel.range())
        } else {
            self.buffer.export_all(false)
        };
        let trimmed = slice.trim_start();
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            return false;
        }
        matches!(
            crate::segment::score_unfenced_block(&slice),
            Some((LanguageMode::Sql, _, _))
        )
    }

    pub fn run_sql(&mut self, op: SqlOp) -> (u32, SqlActionResult) {
        self.ime.take_clear();
        if self.selections.is_multi() {
            self.selections = self.selections.collapse_to_primary();
        }
        let sel = self.selections.primary_sel();
        let is_selection = !sel.is_empty();
        let range = if is_selection {
            sel.range()
        } else {
            0..self.buffer.len_bytes()
        };
        let input = self.buffer.slice_bytes(range.clone());
        let pretty = op == SqlOp::Pretty;

        match process_sql(&input, op) {
            SqlOutcome::Empty => (DIRTY_STATUS, SqlActionResult::Empty { is_selection }),
            SqlOutcome::OutputTooLarge => {
                (DIRTY_STATUS, SqlActionResult::TooLarge { is_selection })
            }
            SqlOutcome::AlreadyFormatted => (
                DIRTY_STATUS,
                SqlActionResult::AlreadyFormatted {
                    is_selection,
                    pretty,
                },
            ),
            SqlOutcome::Formatted(formatted) => {
                let new_len = formatted.len();
                let after = if is_selection {
                    SelectionSet::from_range(range.start, range.start + new_len)
                } else {
                    SelectionSet::single(0)
                };
                let dirty = self.apply_changeset(
                    ChangeSet::single(range.start, range.end, formatted),
                    after,
                    UndoGroupKind::Atomic,
                );
                (
                    dirty,
                    SqlActionResult::Applied {
                        is_selection,
                        pretty,
                    },
                )
            }
        }
    }

    pub fn jump_to_json_error(&mut self) -> u32 {
        if let Some(ref err) = self.json_error_range {
            self.selections = SelectionSet::single(err.start);
            DIRTY_SELECTION
        } else {
            DIRTY_NONE
        }
    }
}
