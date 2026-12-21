use std::ops::Range;

use crate::buffer::TextBuffer;
use crate::selection::SelectionSet;

/// Non-mutating IME preedit overlay that preserves all secondary cursors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composition {
    pub text: String,
    /// Selected subrange inside `text` (UTF-8 byte offsets).
    pub selected_utf8: Range<usize>,
}

impl Composition {
    pub fn new(text: String, selected_utf8: Range<usize>) -> Self {
        let s = selected_utf8.start.min(text.len());
        let e = selected_utf8.end.min(text.len()).max(s);
        Self {
            text,
            selected_utf8: s..e,
        }
    }

    pub fn len_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }

    pub fn selected_utf16(&self) -> Range<usize> {
        let s = self.text[..self.selected_utf8.start].encode_utf16().count();
        let e = self.text[..self.selected_utf8.end].encode_utf16().count();
        s..e
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImeState {
    pub composition: Option<Composition>,
}

impl ImeState {
    pub fn is_composing(&self) -> bool {
        self.composition.is_some()
    }

    pub fn set_marked(&mut self, text: &str, sel_utf8: Range<usize>) {
        if text.is_empty() {
            self.composition = None;
        } else {
            self.composition = Some(Composition::new(text.to_string(), sel_utf8));
        }
    }

    pub fn set_marked_utf16(&mut self, utf16: &[u16], sel_start_u16: usize, sel_len_u16: usize) {
        if utf16.is_empty() {
            self.composition = None;
            return;
        }
        let text = String::from_utf16_lossy(utf16);
        let s = utf16_slice_to_utf8(&text, sel_start_u16);
        let e = utf16_slice_to_utf8(&text, sel_start_u16.saturating_add(sel_len_u16));
        self.composition = Some(Composition::new(text, s..e));
    }

    pub fn take_clear(&mut self) -> Option<Composition> {
        self.composition.take()
    }

    /// Virtual UTF-16 length where active preedit replaces the primary selection.
    pub fn virtual_utf16_len(&self, buf: &TextBuffer, sels: &SelectionSet) -> usize {
        let base = buf.len_utf16();
        let Some(comp) = &self.composition else {
            return base;
        };
        let p = sels.primary_sel();
        let sel_len = buf.byte_to_utf16(p.end()) - buf.byte_to_utf16(p.start());
        base.saturating_sub(sel_len) + comp.len_utf16()
    }

    /// Returns the UTF-16 range occupied by the active preedit in the virtual buffer.
    pub fn virtual_marked_range_utf16(
        &self,
        buf: &TextBuffer,
        sels: &SelectionSet,
    ) -> Option<Range<usize>> {
        let comp = self.composition.as_ref()?;
        let start = buf.byte_to_utf16(sels.primary_sel().start());
        Some(start..(start + comp.len_utf16()))
    }

    /// Returns the primary selection in the virtual UTF-16 buffer.
    pub fn virtual_primary_selection_utf16(
        &self,
        buf: &TextBuffer,
        sels: &SelectionSet,
    ) -> Range<usize> {
        let p = sels.primary_sel();
        let start = buf.byte_to_utf16(p.start());
        if let Some(comp) = &self.composition {
            let sub = comp.selected_utf16();
            (start + sub.start)..(start + sub.end)
        } else {
            start..buf.byte_to_utf16(p.end())
        }
    }

    /// Extracts `[start_u16, end_u16)` from the virtual UTF-16 view (primary preedit spliced in).
    pub fn virtual_utf16_slice(
        &self,
        buf: &TextBuffer,
        sels: &SelectionSet,
        start_u16: usize,
        end_u16: usize,
    ) -> String {
        let Some(comp) = &self.composition else {
            return buf.slice_utf16(start_u16, end_u16);
        };
        let p = sels.primary_sel();
        let p_start = buf.byte_to_utf16(p.start());
        let p_end = buf.byte_to_utf16(p.end());
        let comp_u16_len = comp.len_utf16();
        let comp_end_virt = p_start + comp_u16_len;

        let total = self.virtual_utf16_len(buf, sels);
        let a = start_u16.min(total);
        let b = end_u16.min(total).max(a);
        let mut out = String::new();

        // Prefix before composition
        if a < p_start {
            out.push_str(&buf.slice_utf16(a, b.min(p_start)));
        }
        // Inside composition
        if b > p_start && a < comp_end_virt {
            let ca = a.saturating_sub(p_start);
            let cb = (b - p_start).min(comp_u16_len);
            let sa = utf16_slice_to_utf8(&comp.text, ca);
            let sb = utf16_slice_to_utf8(&comp.text, cb);
            out.push_str(&comp.text[sa..sb]);
        }
        // Suffix after composition
        if b > comp_end_virt {
            let delta_after = a.saturating_sub(comp_end_virt);
            let len_after = b - comp_end_virt.max(a);
            let real_start = p_end + delta_after;
            let real_end = real_start + len_after;
            out.push_str(&buf.slice_utf16(real_start, real_end));
        }
        out
    }
}

pub fn utf16_slice_to_utf8(s: &str, target_u16: usize) -> usize {
    let mut u16_acc = 0usize;
    for (idx, ch) in s.char_indices() {
        if u16_acc >= target_u16 {
            return idx;
        }
        u16_acc += ch.len_utf16();
    }
    s.len()
}
