use std::collections::BinaryHeap;
use std::ops::Range;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use ropey::Rope;

use crate::segment::{
    scan_prose_line, segment_document_rope, Block, BlockKind, ByteSpan, LanguageMode,
};
#[cfg(feature = "treesitter")]
use crate::segment::{parse_fence, score_unfenced_block};
use crate::theme::{FontClass, StyleId};
use crate::transaction::{ChangeSet, InputEditRecord};

#[derive(Debug, Clone, Default)]
pub struct HighlightSnapshot {
    pub revision: u64,
    pub mode: LanguageMode,
    pub blocks: Vec<Block>,
    /// Sorted by `start`, non-overlapping colored/styled byte spans.
    /// Base `Text` styling and `Mono` block fonts are carried by `Block` + `is_mono_line`,
    /// avoiding thousands of redundant whitespace/punctuation gap spans.
    pub spans: Vec<ByteSpan>,
}

impl HighlightSnapshot {
    /// Shifts existing spans and blocks across an edit in O(log S + trailing) for single edits
    /// and O(S + M) in-place two-pointer sweep for bulk multi-cursor / replace-all edits.
    pub fn shift_by_changeset(&mut self, cs: &ChangeSet) {
        if cs.is_empty() {
            return;
        }
        let mapper = cs.compiled_mapper();
        if let Some((op_s, op_e, ins_len)) = mapper.is_single() {
            shift_spans_single(&mut self.spans, op_s, op_e, ins_len);
            shift_blocks_single(&mut self.blocks, op_s, op_e, ins_len);
            return;
        }

        let mut cur_s = 0usize;
        let mut delta_s: isize = 0;
        let mut cur_e = 0usize;
        let mut delta_e: isize = 0;
        let mut write = 0usize;
        for read in 0..self.spans.len() {
            let ns = mapper.map_with_cursor(self.spans[read].start, &mut cur_s, &mut delta_s);
            let ne = mapper.map_with_cursor(self.spans[read].end, &mut cur_e, &mut delta_e);
            if ne > ns {
                let mut sp = self.spans[read];
                sp.start = ns;
                sp.end = ne;
                self.spans[write] = sp;
                write += 1;
            }
        }
        self.spans.truncate(write);

        let mut bcur_s = 0usize;
        let mut bdelta_s: isize = 0;
        let mut bcur_e = 0usize;
        let mut bdelta_e: isize = 0;
        let mut bwrite = 0usize;
        for read in 0..self.blocks.len() {
            let ns =
                mapper.map_with_cursor(self.blocks[read].range.start, &mut bcur_s, &mut bdelta_s);
            let ne =
                mapper.map_with_cursor(self.blocks[read].range.end, &mut bcur_e, &mut bdelta_e);
            if ne > ns {
                let mut blk = self.blocks[read].clone();
                blk.range = ns..ne;
                self.blocks[bwrite] = blk;
                bwrite += 1;
            }
        }
        self.blocks.truncate(bwrite);
    }

    #[inline]
    pub fn spans_in_range(&self, range: Range<usize>) -> &[ByteSpan] {
        let first = self.spans.partition_point(|s| s.end <= range.start);
        let mut end = first;
        while end < self.spans.len() && self.spans[end].start < range.end {
            end += 1;
        }
        &self.spans[first..end]
    }
}

fn shift_spans_single(spans: &mut Vec<ByteSpan>, op_s: usize, op_e: usize, ins_len: usize) {
    if spans.is_empty() {
        return;
    }
    let delta: isize = ins_len as isize - (op_e as isize - op_s as isize);
    let first = spans.partition_point(|s| s.end <= op_s);
    if first >= spans.len() {
        return;
    }
    if delta == 0 && op_s == op_e {
        return;
    }
    let map_span = |s: usize, e: usize| -> (usize, usize) {
        if e <= op_s {
            (s, e)
        } else if s >= op_e {
            (
                (s as isize + delta).max(0) as usize,
                (e as isize + delta).max(0) as usize,
            )
        } else if s < op_s && e > op_e {
            (s, (e as isize + delta).max(s as isize) as usize)
        } else if s < op_s {
            (s, op_s)
        } else if e > op_e {
            (
                op_s + ins_len,
                (e as isize + delta).max((op_s + ins_len) as isize) as usize,
            )
        } else {
            (0, 0)
        }
    };
    let mut write = first;
    for read in first..spans.len() {
        let (ns, ne) = map_span(spans[read].start, spans[read].end);
        if ne > ns {
            let mut sp = spans[read];
            sp.start = ns;
            sp.end = ne;
            spans[write] = sp;
            write += 1;
        }
    }
    spans.truncate(write);
}

fn shift_blocks_single(blocks: &mut Vec<Block>, op_s: usize, op_e: usize, ins_len: usize) {
    if blocks.is_empty() {
        return;
    }
    let delta: isize = ins_len as isize - (op_e as isize - op_s as isize);
    let first = blocks.partition_point(|b| b.range.end <= op_s);
    if first >= blocks.len() {
        return;
    }
    let map1 = |b: usize| -> usize {
        if b <= op_s {
            b
        } else if b >= op_e {
            (b as isize + delta).max(0) as usize
        } else {
            op_s + ins_len
        }
    };
    let mut write = first;
    for read in first..blocks.len() {
        let ns = map1(blocks[read].range.start);
        let ne = map1(blocks[read].range.end);
        if ne > ns {
            if write != read {
                blocks[write] = blocks[read].clone();
            }
            blocks[write].range = ns..ne;
            write += 1;
        }
    }
    blocks.truncate(write);
}

/// Replaces spans inside `[win.start .. win.end)` of `target` with `replacement` (sorted,
/// non-overlapping, and clipped to `win`), splitting straddling spans and coalescing neighbors.
#[cfg(feature = "treesitter")]
fn splice_spans_window(target: &mut Vec<ByteSpan>, win: Range<usize>, replacement: &[ByteSpan]) {
    if win.start > win.end {
        return;
    }
    let first = target.partition_point(|s| s.end <= win.start);
    let mut last = first;
    while last < target.len() && target[last].start < win.end {
        last += 1;
    }

    let mut mid: Vec<ByteSpan> = Vec::with_capacity(replacement.len() + 2);
    if first < last && target[first].start < win.start {
        let mut left = target[first];
        left.end = win.start;
        if left.end > left.start {
            mid.push(left);
        }
    }
    for &sp in replacement {
        if sp.end <= sp.start {
            continue;
        }
        if let Some(prev) = mid.last_mut() {
            if prev.end == sp.start
                && prev.style == sp.style
                && prev.font == sp.font
                && prev.flags == sp.flags
            {
                prev.end = sp.end;
                continue;
            }
        }
        mid.push(sp);
    }
    if first < last && target[last - 1].end > win.end {
        let mut right = target[last - 1];
        right.start = win.end;
        if right.end > right.start {
            if let Some(prev) = mid.last_mut() {
                if prev.end == right.start
                    && prev.style == right.style
                    && prev.font == right.font
                    && prev.flags == right.flags
                {
                    prev.end = right.end;
                } else {
                    mid.push(right);
                }
            } else {
                mid.push(right);
            }
        }
    }

    let mid_len = mid.len();
    target.splice(first..last, mid);

    let right_seam = (first + mid_len + 1).min(target.len());
    let mut i = first.saturating_sub(1);
    while i + 1 < right_seam.min(target.len()) {
        if target[i].end == target[i + 1].start
            && target[i].style == target[i + 1].style
            && target[i].font == target[i + 1].font
            && target[i].flags == target[i + 1].flags
        {
            target[i].end = target[i + 1].end;
            target.remove(i + 1);
        } else {
            i += 1;
        }
    }
}

struct WorkerRequest {
    revision: u64,
    mode: LanguageMode,
    rope: Rope,
}

struct WorkerResponse {
    snapshot: HighlightSnapshot,
    cache_seed: ts::CacheSeed,
}

#[cfg(feature = "treesitter")]
mod ts {
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use streaming_iterator::StreamingIterator;
    use tree_sitter::{
        InputEdit, Language, Node, ParseOptions, ParseState, Parser, Point, Query, QueryCursor,
        TextProvider, Tree,
    };

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum GrammarKey {
        TypeScript,
        Tsx,
        Python,
        Go,
        Rust,
        Swift,
        Cpp,
        Java,
        Bash,
        Json,
        Yaml,
        Html,
        Css,
    }

    const JS_BASE_HIGHLIGHTS_QUERY: &str = r#"
(comment) @comment
(string) @string
(template_string) @string
(regex) @string
(escape_sequence) @escape
(number) @number
(true) @constant.builtin
(false) @constant.builtin
(null) @constant.builtin
(undefined) @constant.builtin
(property_identifier) @property
(call_expression function: (identifier) @function)
(call_expression function: (member_expression property: (property_identifier) @function.method))
(function_declaration name: (identifier) @function)
(method_definition name: (property_identifier) @function.method)
[
  "as" "async" "await" "break" "case" "catch" "class" "const" "continue"
  "debugger" "default" "delete" "do" "else" "export" "extends" "finally"
  "for" "from" "function" "get" "if" "import" "in" "instanceof" "let" "new"
  "of" "return" "set" "static" "switch" "throw" "try" "typeof" "var" "void"
  "while" "with" "yield"
] @keyword
"#;

    const TSX_EXTRA_HIGHLIGHTS_QUERY: &str = r#"
(jsx_opening_element name: (_) @tag)
(jsx_closing_element name: (_) @tag)
(jsx_self_closing_element name: (_) @tag)
(jsx_attribute (property_identifier) @attribute)
"#;

    const C_BASE_HIGHLIGHTS_QUERY: &str = r##"
(comment) @comment
(string_literal) @string
(system_lib_string) @string
(char_literal) @string
(escape_sequence) @escape
(number_literal) @number
(true) @constant.builtin
(false) @constant.builtin
(null) @constant.builtin
(primitive_type) @type
(type_identifier) @type
(sized_type_specifier) @type
(field_identifier) @property
(call_expression function: (identifier) @function)
(call_expression function: (field_expression field: (field_identifier) @function))
(function_declarator declarator: (identifier) @function)
[
  "#define" "#elif" "#else" "#endif" "#if" "#ifdef" "#ifndef" "#include"
  "break" "case" "const" "continue" "default" "do" "else" "enum" "extern"
  "for" "goto" "if" "inline" "register" "restrict" "return" "sizeof"
  "static" "struct" "switch" "typedef" "union" "volatile" "while"
] @keyword
"##;

    impl GrammarKey {
        fn for_block(lang: LanguageMode, is_tsx: bool, _is_csharp: bool) -> Option<Self> {
            match lang {
                LanguageMode::Web => Some(if is_tsx { Self::Tsx } else { Self::TypeScript }),
                LanguageMode::Python => Some(Self::Python),
                LanguageMode::Go => Some(Self::Go),
                LanguageMode::Rust => Some(Self::Rust),
                LanguageMode::Swift => Some(Self::Swift),
                LanguageMode::Cpp => Some(Self::Cpp),
                LanguageMode::Java => Some(Self::Java),
                LanguageMode::Shell => Some(Self::Bash),
                LanguageMode::Json => Some(Self::Json),
                LanguageMode::Yaml => Some(Self::Yaml),
                LanguageMode::Html => Some(Self::Html),
                LanguageMode::Css => Some(Self::Css),
                LanguageMode::Sql | LanguageMode::Auto | LanguageMode::Plain => None,
            }
        }

        fn load(self) -> (Language, String) {
            match self {
                Self::TypeScript => (
                    tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                    format!(
                        "{JS_BASE_HIGHLIGHTS_QUERY}\n{}",
                        tree_sitter_typescript::HIGHLIGHTS_QUERY
                    ),
                ),
                Self::Tsx => (
                    tree_sitter_typescript::LANGUAGE_TSX.into(),
                    format!(
                        "{JS_BASE_HIGHLIGHTS_QUERY}\n{}\n{TSX_EXTRA_HIGHLIGHTS_QUERY}",
                        tree_sitter_typescript::HIGHLIGHTS_QUERY
                    ),
                ),
                Self::Python => (
                    tree_sitter_python::LANGUAGE.into(),
                    tree_sitter_python::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Go => (
                    tree_sitter_go::LANGUAGE.into(),
                    tree_sitter_go::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Rust => (
                    tree_sitter_rust::LANGUAGE.into(),
                    tree_sitter_rust::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Swift => (
                    tree_sitter_swift::LANGUAGE.into(),
                    tree_sitter_swift::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Cpp => (
                    tree_sitter_cpp::LANGUAGE.into(),
                    format!("{C_BASE_HIGHLIGHTS_QUERY}\n{}", tree_sitter_cpp::HIGHLIGHT_QUERY),
                ),
                Self::Java => (
                    tree_sitter_java::LANGUAGE.into(),
                    tree_sitter_java::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Bash => (
                    tree_sitter_bash::LANGUAGE.into(),
                    tree_sitter_bash::HIGHLIGHT_QUERY.to_string(),
                ),
                Self::Json => (
                    tree_sitter_json::LANGUAGE.into(),
                    tree_sitter_json::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Yaml => (
                    tree_sitter_yaml::LANGUAGE.into(),
                    tree_sitter_yaml::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Html => (
                    tree_sitter_html::LANGUAGE.into(),
                    tree_sitter_html::HIGHLIGHTS_QUERY.to_string(),
                ),
                Self::Css => (
                    tree_sitter_css::LANGUAGE.into(),
                    tree_sitter_css::HIGHLIGHTS_QUERY.to_string(),
                ),
            }
        }
    }

    fn capture_to_style(name: &str) -> StyleId {
        let base = name.split('.').next().unwrap_or(name);
        match name {
            "constant.builtin" | "boolean" | "number" | "float" | "integer" => StyleId::Number,
            "string.special.key" => StyleId::Key,
            "attribute" | "property" | "field" | "label" => StyleId::Key,
            "tag" => StyleId::Keyword,
            "punctuation.special" | "markup.raw" => StyleId::Mark,
            "markup.heading" => StyleId::Heading,
            "function.builtin" | "function.method" | "function.call" | "constructor" => {
                StyleId::Call
            }
            _ => match base {
                "keyword" | "include" | "conditional" | "repeat" | "exception" | "operator" => {
                    if name == "operator" {
                        StyleId::Text
                    } else {
                        StyleId::Keyword
                    }
                }
                "string" | "character" | "escape" => StyleId::String,
                "comment" => StyleId::Comment,
                "number" | "constant" | "float" | "boolean" => StyleId::Number,
                "function" | "method" | "macro" => StyleId::Call,
                "type" | "namespace" | "module" | "enum" | "struct" | "class" | "interface"
                | "lifetime" => StyleId::Type,
                "property" | "attribute" | "field" | "variable.member" | "key" => StyleId::Key,
                "tag" => StyleId::Keyword,
                _ => StyleId::Text,
            },
        }
    }

    struct RopeTextProvider<'a> {
        slice: ropey::RopeSlice<'a>,
    }

    impl<'a> TextProvider<&'a [u8]> for RopeTextProvider<'a> {
        type I = std::iter::Map<ropey::iter::Chunks<'a>, fn(&'a str) -> &'a [u8]>;

        #[inline]
        fn text(&mut self, node: Node) -> Self::I {
            let len = self.slice.len_bytes();
            let s = node.start_byte().min(len);
            let e = node.end_byte().min(len).max(s);
            self.slice.byte_slice(s..e).chunks().map(str::as_bytes)
        }
    }

    struct CompiledGrammar {
        language: Language,
        query: Option<Query>,
        capture_styles: Vec<StyleId>,
    }

    /// Lightweight AST-only cache entry (zero duplicate `local_spans` vector — `HighlightSnapshot.spans`
    /// is the single source of truth!).
    #[derive(Clone)]
    pub struct CachedCodeBlock {
        pub key: GrammarKey,
        pub doc_range: Range<usize>,
        pub doc_start_row: usize,
        pub tree: Tree,
        pub dirty_local_ranges: Vec<Range<usize>>,
        pub needs_reparse: bool,
    }

    pub type CacheSeed = Vec<CachedCodeBlock>;

    pub struct Engine {
        parser: Parser,
        current_key: Option<GrammarKey>,
        query_cursor: QueryCursor,
        grammars: HashMap<GrammarKey, CompiledGrammar>,
        cached_blocks: Vec<CachedCodeBlock>,
    }

    fn expand_window_to_ast_context(
        root: Node,
        slice: &ropey::RopeSlice<'_>,
        raw: Range<usize>,
    ) -> Range<usize> {
        let len = slice.len_bytes();
        if len == 0 {
            return 0..0;
        }
        let start_line = slice.byte_to_line(raw.start.min(len));
        let end_line = slice.byte_to_line(raw.end.min(len));
        let pad_start_line = start_line.saturating_sub(1);
        let pad_end_line = (end_line + 2).min(slice.len_lines());
        let mut s = slice.line_to_byte(pad_start_line);
        let mut e = if pad_end_line < slice.len_lines() {
            slice.line_to_byte(pad_end_line)
        } else {
            len
        };

        const MAX_SNAP_SPAN: usize = 1024;
        if let Some(mut node) = root.descendant_for_byte_range(s.min(len), s.min(len)) {
            while let Some(parent) = node.parent() {
                if parent.parent().is_none() {
                    break;
                }
                if parent.end_byte().saturating_sub(parent.start_byte()) <= MAX_SNAP_SPAN {
                    node = parent;
                } else {
                    break;
                }
            }
            if node.end_byte().saturating_sub(node.start_byte()) <= MAX_SNAP_SPAN {
                s = s.min(node.start_byte());
                e = e.max(node.end_byte().min(len));
            }
        }
        let probe_e = e.saturating_sub(1).min(len);
        if let Some(mut node) = root.descendant_for_byte_range(probe_e, probe_e) {
            while let Some(parent) = node.parent() {
                if parent.parent().is_none() {
                    break;
                }
                if parent.end_byte().saturating_sub(parent.start_byte()) <= MAX_SNAP_SPAN {
                    node = parent;
                } else {
                    break;
                }
            }
            if node.end_byte().saturating_sub(node.start_byte()) <= MAX_SNAP_SPAN {
                s = s.min(node.start_byte());
                e = e.max(node.end_byte().min(len));
            }
        }
        s.min(len)..e.min(len).max(s.min(len))
    }

    fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
        if ranges.len() <= 1 {
            return ranges;
        }
        ranges.sort_unstable_by_key(|r| (r.start, r.end));
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
        for r in ranges {
            if let Some(last) = merged.last_mut() {
                if r.start <= last.end + 64 {
                    last.end = last.end.max(r.end);
                    continue;
                }
            }
            merged.push(r);
        }
        merged
    }

    impl Engine {
        pub fn new() -> Self {
            Self {
                parser: Parser::new(),
                current_key: None,
                query_cursor: QueryCursor::new(),
                grammars: HashMap::new(),
                cached_blocks: Vec::new(),
            }
        }

        pub fn new_worker() -> Self {
            Self::new()
        }

        pub fn export_cache_seed(&self) -> CacheSeed {
            self.cached_blocks.clone()
        }

        pub fn import_cache_seed(&mut self, seed: CacheSeed) {
            self.cached_blocks = seed;
        }

        pub fn clear_cache(&mut self) {
            self.cached_blocks.clear();
        }

        fn ensure_grammar(
            grammars: &mut HashMap<GrammarKey, CompiledGrammar>,
            key: GrammarKey,
        ) -> &CompiledGrammar {
            grammars.entry(key).or_insert_with(|| {
                let (language, query_src) = key.load();
                let query = Query::new(&language, &query_src).ok();
                let capture_styles = match &query {
                    Some(q) => q
                        .capture_names()
                        .iter()
                        .map(|n| capture_to_style(n))
                        .collect(),
                    None => Vec::new(),
                };
                CompiledGrammar {
                    language,
                    query,
                    capture_styles,
                }
            })
        }

        pub fn apply_edits(&mut self, edits: &[InputEditRecord]) {
            if edits.is_empty() || self.cached_blocks.is_empty() {
                return;
            }
            if edits.len() > 64 {
                self.cached_blocks.clear();
                return;
            }

            for e in edits {
                let byte_delta: isize = e.new_end_byte as isize - e.old_end_byte as isize;
                let row_delta: isize = e.new_end_point.0 as isize - e.old_end_point.0 as isize;
                let mut idx = 0usize;
                while idx < self.cached_blocks.len() {
                    let b_start = self.cached_blocks[idx].doc_range.start;
                    let b_end = self.cached_blocks[idx].doc_range.end;

                    if e.start_byte >= b_end
                        && !(self.cached_blocks.len() == 1
                            && b_start == 0
                            && e.start_byte == b_end
                            && e.old_end_byte == b_end)
                    {
                        idx += 1;
                        continue;
                    }

                    if e.old_end_byte <= b_start
                        && !(b_start == 0
                            && e.start_byte == 0
                            && b_end > 0
                            && self.cached_blocks.len() == 1)
                    {
                        let cb = &mut self.cached_blocks[idx];
                        cb.doc_range.start =
                            (cb.doc_range.start as isize + byte_delta).max(0) as usize;
                        cb.doc_range.end = (cb.doc_range.end as isize + byte_delta)
                            .max(cb.doc_range.start as isize)
                            as usize;
                        cb.doc_start_row = (cb.doc_start_row as isize + row_delta).max(0) as usize;
                        idx += 1;
                        continue;
                    }

                    if e.start_byte >= b_start && e.old_end_byte <= b_end {
                        let cb = &mut self.cached_blocks[idx];
                        let local_s = e.start_byte - b_start;
                        let local_old_e = e.old_end_byte - b_start;
                        let local_new_e = e.new_end_byte - b_start;

                        let s_row = e.start_point.0.saturating_sub(cb.doc_start_row);
                        let old_e_row = e.old_end_point.0.saturating_sub(cb.doc_start_row);
                        let new_e_row = e.new_end_point.0.saturating_sub(cb.doc_start_row);

                        cb.tree.edit(&InputEdit {
                            start_byte: local_s,
                            old_end_byte: local_old_e,
                            new_end_byte: local_new_e,
                            start_position: Point::new(s_row, e.start_point.1),
                            old_end_position: Point::new(old_e_row, e.old_end_point.1),
                            new_end_position: Point::new(new_e_row, e.new_end_point.1),
                        });

                        let local_delta: isize = local_new_e as isize - local_old_e as isize;
                        for r in &mut cb.dirty_local_ranges {
                            if r.start > local_old_e {
                                r.start = (r.start as isize + local_delta).max(0) as usize;
                            } else if r.start > local_s {
                                r.start = local_s;
                            }
                            if r.end >= local_old_e {
                                r.end =
                                    (r.end as isize + local_delta).max(r.start as isize) as usize;
                            } else if r.end > local_s {
                                r.end = local_new_e;
                            }
                        }
                        cb.dirty_local_ranges.push(local_s..local_new_e);
                        cb.doc_range.end = (cb.doc_range.end as isize + byte_delta)
                            .max(cb.doc_range.start as isize)
                            as usize;
                        cb.needs_reparse = true;
                        idx += 1;
                        continue;
                    }

                    self.cached_blocks.remove(idx);
                }
            }
        }

        fn can_preserve_shifted_blocks(
            rope: &Rope,
            mode: LanguageMode,
            prev_blocks: &[Block],
            edits: &[InputEditRecord],
        ) -> bool {
            let total = rope.len_bytes();
            if total == 0 || prev_blocks.is_empty() {
                return false;
            }
            if mode != LanguageMode::Auto && mode != LanguageMode::Plain {
                return prev_blocks.len() == 1 && prev_blocks[0].range == (0..total);
            }
            if mode == LanguageMode::Plain || edits.len() != 1 {
                return false;
            }
            let e = &edits[0];
            if e.start_point.0 != e.old_end_point.0 || e.start_point.0 != e.new_end_point.0 {
                return false;
            }
            let edit_s = e.start_byte;
            let edit_e = e.new_end_byte;
            let b_idx = prev_blocks.partition_point(|b| b.range.end <= edit_s);
            let Some(blk) = prev_blocks.get(b_idx) else {
                return false;
            };
            if edit_s < blk.range.start || edit_e > blk.range.end {
                return false;
            }
            let line_idx = e.start_point.0;
            if line_idx >= rope.len_lines() {
                return false;
            }
            let check_line_non_blank_non_fence = |l_idx: usize| -> bool {
                let ls = rope.line(l_idx);
                if let Some(s) = ls.as_str() {
                    let line = s.strip_suffix('\n').unwrap_or(s);
                    !line.trim().is_empty() && parse_fence(line).is_none()
                } else {
                    let mut tmp = String::with_capacity(ls.len_bytes());
                    for c in ls.chunks() {
                        tmp.push_str(c);
                    }
                    let line = tmp.strip_suffix('\n').unwrap_or(&tmp);
                    !line.trim().is_empty() && parse_fence(line).is_none()
                }
            };
            if !check_line_non_blank_non_fence(line_idx) {
                return false;
            }

            match blk.kind {
                BlockKind::FencedCode(lang) if lang != LanguageMode::Auto => true,
                BlockKind::Prose | BlockKind::UnfencedCode(_) => {
                    let blk_first_line = rope.byte_to_line(blk.range.start.min(total));
                    if !check_line_non_blank_non_fence(blk_first_line) {
                        return false;
                    }
                    let slice = rope.byte_slice(blk.range.clone());
                    let scored = if let Some(s) = slice.as_str() {
                        score_unfenced_block(s)
                    } else if slice.len_bytes() <= 8192 {
                        let mut tmp = String::with_capacity(slice.len_bytes());
                        for c in slice.chunks() {
                            tmp.push_str(c);
                        }
                        score_unfenced_block(&tmp)
                    } else {
                        return false;
                    };
                    match scored {
                        Some((lang, is_tsx, is_csharp)) => {
                            blk.kind == BlockKind::UnfencedCode(lang)
                                && blk.is_tsx == is_tsx
                                && blk.is_csharp == is_csharp
                        }
                        None => blk.kind == BlockKind::Prose && !blk.is_tsx && !blk.is_csharp,
                    }
                }
                _ => false,
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn parse_in_place(
            &mut self,
            revision: u64,
            rope: &Rope,
            mode: LanguageMode,
            budget: Option<Duration>,
            snapshot: &mut HighlightSnapshot,
            edits: &[InputEditRecord],
            edited_post_range: Option<Range<usize>>,
        ) -> bool {
            let started = Instant::now();
            let total_bytes = rope.len_bytes();
            if mode == LanguageMode::Plain || total_bytes == 0 {
                self.cached_blocks.clear();
                snapshot.revision = revision;
                snapshot.mode = mode;
                snapshot.blocks.clear();
                if total_bytes > 0 {
                    snapshot.blocks.push(Block {
                        kind: BlockKind::Prose,
                        range: 0..total_bytes,
                        is_tsx: false,
                        is_csharp: false,
                    });
                }
                snapshot.spans.clear();
                return true;
            }

            if snapshot.mode == mode && !edits.is_empty() {
                if let Some(ref edit_win) = edited_post_range {
                    let same_topology =
                        Self::can_preserve_shifted_blocks(rope, mode, &snapshot.blocks, edits)
                            || segment_document_rope(rope, mode) == snapshot.blocks;

                    if same_topology {
                        let mut patches: Vec<(Range<usize>, Vec<ByteSpan>)> = Vec::with_capacity(2);
                        let mut next_cached = Vec::with_capacity(self.cached_blocks.len() + 1);
                        let mut line_scratch = String::new();

                        for block in &snapshot.blocks {
                            if budget.is_some_and(|limit| started.elapsed() >= limit) {
                                return false;
                            }
                            let block_touched = block.range.end >= edit_win.start
                                && block.range.start <= edit_win.end;

                            match block.kind {
                                BlockKind::Prose => {
                                    if block_touched {
                                        let start_line = rope.byte_to_line(
                                            edit_win.start.max(block.range.start).min(total_bytes),
                                        );
                                        let end_line = rope.byte_to_line(
                                            edit_win.end.min(block.range.end).min(total_bytes),
                                        );
                                        let win_s =
                                            rope.line_to_byte(start_line).max(block.range.start);
                                        let win_e = if end_line + 1 < rope.len_lines() {
                                            rope.line_to_byte(end_line + 1).min(block.range.end)
                                        } else {
                                            block.range.end
                                        };
                                        let mut prose_spans = Vec::new();
                                        let mut cur = win_s;
                                        for line_idx in start_line..=end_line {
                                            if cur >= win_e || line_idx >= rope.len_lines() {
                                                break;
                                            }
                                            let ls = rope.line(line_idx);
                                            let raw_len = ls.len_bytes();
                                            let raw_str: &str = if let Some(s) = ls.as_str() {
                                                s
                                            } else {
                                                line_scratch.clear();
                                                for c in ls.chunks() {
                                                    line_scratch.push_str(c);
                                                }
                                                &line_scratch
                                            };
                                            let line =
                                                raw_str.strip_suffix('\n').unwrap_or(raw_str);
                                            scan_prose_line(line, cur, &mut prose_spans);
                                            cur += raw_len;
                                        }
                                        patches.push((win_s..win_e, prose_spans));
                                    }
                                }
                                BlockKind::FencedCode(LanguageMode::Sql)
                                | BlockKind::UnfencedCode(LanguageMode::Sql) => {
                                    if block_touched {
                                        let mut sql_raw = Vec::new();
                                        let slice = rope.byte_slice(block.range.clone());
                                        if let Some(s) = slice.as_str() {
                                            tokenize_sql(s, block.range.start, &mut sql_raw);
                                        } else {
                                            let mut owned =
                                                String::with_capacity(slice.len_bytes());
                                            for c in slice.chunks() {
                                                owned.push_str(c);
                                            }
                                            tokenize_sql(&owned, block.range.start, &mut sql_raw);
                                        }
                                        patches.push((block.range.clone(), flatten_spans(sql_raw)));
                                    }
                                }
                                BlockKind::FencedCode(lang) | BlockKind::UnfencedCode(lang) => {
                                    let Some(key) = GrammarKey::for_block(
                                        lang,
                                        block.is_tsx,
                                        block.is_csharp,
                                    ) else {
                                        continue;
                                    };

                                    if let Some(pos) = self
                                        .cached_blocks
                                        .iter()
                                        .position(|cb| cb.key == key && cb.doc_range == block.range)
                                    {
                                        let mut cb = self.cached_blocks.swap_remove(pos);
                                        if !cb.needs_reparse && !block_touched {
                                            next_cached.push(cb);
                                            continue;
                                        }
                                        let Some(window_patches) = self
                                            .reparse_cached_block_incremental(
                                                rope, block, &mut cb, started, budget,
                                            )
                                        else {
                                            self.cached_blocks.push(cb);
                                            self.cached_blocks.extend(next_cached);
                                            return false;
                                        };
                                        patches.extend(window_patches);
                                        next_cached.push(cb);
                                    } else {
                                        let Some((cb, doc_spans)) = self
                                            .parse_block_fresh(rope, block, key, started, budget)
                                        else {
                                            self.cached_blocks.extend(next_cached);
                                            return false;
                                        };
                                        patches.push((block.range.clone(), doc_spans));
                                        next_cached.push(cb);
                                    }
                                }
                            }
                        }

                        self.cached_blocks = next_cached;
                        for (win, rep) in patches {
                            splice_spans_window(&mut snapshot.spans, win, &rep);
                        }
                        snapshot.revision = revision;
                        return true;
                    }
                }
            }

            if let Some(fresh_snap) =
                self.parse_full(revision, rope, mode, budget, Some(snapshot))
            {
                *snapshot = fresh_snap;
                true
            } else {
                false
            }
        }

        pub fn parse_full(
            &mut self,
            revision: u64,
            rope: &Rope,
            mode: LanguageMode,
            budget: Option<Duration>,
            prev_snapshot: Option<&HighlightSnapshot>,
        ) -> Option<HighlightSnapshot> {
            let started = Instant::now();
            let total_bytes = rope.len_bytes();
            if mode == LanguageMode::Plain || total_bytes == 0 {
                self.cached_blocks.clear();
                return Some(HighlightSnapshot {
                    revision,
                    mode,
                    blocks: if total_bytes == 0 {
                        Vec::new()
                    } else {
                        vec![Block {
                            kind: BlockKind::Prose,
                            range: 0..total_bytes,
                            is_tsx: false,
                            is_csharp: false,
                        }]
                    },
                    spans: Vec::new(),
                });
            }

            let blocks = segment_document_rope(rope, mode);
            let mut all_spans: Vec<ByteSpan> = Vec::new();
            let mut next_cached: Vec<CachedCodeBlock> = Vec::new();
            let mut line_scratch = String::new();

            for block in &blocks {
                if budget.is_some_and(|limit| started.elapsed() >= limit) {
                    return None;
                }
                match block.kind {
                    BlockKind::Prose => {
                        let slice = rope.byte_slice(block.range.clone());
                        let mut rel = 0usize;
                        for ls in slice.lines() {
                            let raw_len = ls.len_bytes();
                            if raw_len == 0 {
                                continue;
                            }
                            let raw_str: &str = if let Some(s) = ls.as_str() {
                                s
                            } else {
                                line_scratch.clear();
                                for c in ls.chunks() {
                                    line_scratch.push_str(c);
                                }
                                &line_scratch
                            };
                            let line = raw_str.strip_suffix('\n').unwrap_or(raw_str);
                            scan_prose_line(line, block.range.start + rel, &mut all_spans);
                            rel += raw_len;
                        }
                    }
                    BlockKind::FencedCode(LanguageMode::Sql)
                    | BlockKind::UnfencedCode(LanguageMode::Sql) => {
                        let mut sql_raw = Vec::new();
                        let slice = rope.byte_slice(block.range.clone());
                        if let Some(s) = slice.as_str() {
                            tokenize_sql(s, block.range.start, &mut sql_raw);
                        } else {
                            let mut owned = String::with_capacity(slice.len_bytes());
                            for c in slice.chunks() {
                                owned.push_str(c);
                            }
                            tokenize_sql(&owned, block.range.start, &mut sql_raw);
                        }
                        all_spans.extend(flatten_spans(sql_raw));
                    }
                    BlockKind::FencedCode(lang) | BlockKind::UnfencedCode(lang) => {
                        let Some(key) =
                            GrammarKey::for_block(lang, block.is_tsx, block.is_csharp)
                        else {
                            continue;
                        };

                        if let Some(pos) = self
                            .cached_blocks
                            .iter()
                            .position(|c| c.key == key && c.doc_range == block.range)
                        {
                            let mut existing = self.cached_blocks.swap_remove(pos);
                            if !existing.needs_reparse {
                                if let Some(prev) = prev_snapshot {
                                    if prev.mode == mode {
                                        for &sp in prev.spans_in_range(block.range.clone()) {
                                            let cs = sp.start.max(block.range.start);
                                            let ce = sp.end.min(block.range.end);
                                            if ce > cs {
                                                all_spans.push(ByteSpan {
                                                    start: cs,
                                                    end: ce,
                                                    ..sp
                                                });
                                            }
                                        }
                                        next_cached.push(existing);
                                        continue;
                                    }
                                }
                            }
                            if let Some(prev) = prev_snapshot {
                                if prev.mode == mode {
                                    let mut block_spans: Vec<ByteSpan> = prev
                                        .spans_in_range(block.range.clone())
                                        .iter()
                                        .filter_map(|&sp| {
                                            let cs = sp.start.max(block.range.start);
                                            let ce = sp.end.min(block.range.end);
                                            (ce > cs).then_some(ByteSpan {
                                                start: cs,
                                                end: ce,
                                                ..sp
                                            })
                                        })
                                        .collect();
                                    let patches = self.reparse_cached_block_incremental(
                                        rope,
                                        block,
                                        &mut existing,
                                        started,
                                        budget,
                                    )?;
                                    for (win, rep) in patches {
                                        splice_spans_window(&mut block_spans, win, &rep);
                                    }
                                    all_spans.extend(block_spans);
                                    next_cached.push(existing);
                                    continue;
                                }
                            }
                        }

                        let (cb, doc_spans) =
                            self.parse_block_fresh(rope, block, key, started, budget)?;
                        all_spans.extend(doc_spans);
                        next_cached.push(cb);
                    }
                }
            }

            self.cached_blocks = next_cached;
            let mut coalesced: Vec<ByteSpan> = Vec::with_capacity(all_spans.len());
            for sp in all_spans {
                if sp.end <= sp.start {
                    continue;
                }
                if let Some(last) = coalesced.last_mut() {
                    if last.end == sp.start
                        && last.style == sp.style
                        && last.font == sp.font
                        && last.flags == sp.flags
                    {
                        last.end = sp.end;
                        continue;
                    }
                }
                coalesced.push(sp);
            }

            Some(HighlightSnapshot {
                revision,
                mode,
                blocks,
                spans: coalesced,
            })
        }

        fn parse_block_fresh(
            &mut self,
            rope: &Rope,
            block: &Block,
            key: GrammarKey,
            started: Instant,
            budget: Option<Duration>,
        ) -> Option<(CachedCodeBlock, Vec<ByteSpan>)> {
            let block_len = block.range.end.saturating_sub(block.range.start);
            let doc_start_row = rope.byte_to_line(block.range.start);
            let grammar = Self::ensure_grammar(&mut self.grammars, key);
            if self.current_key != Some(key) {
                if self.parser.set_language(&grammar.language).is_err() {
                    return None;
                }
                self.current_key = Some(key);
            }

            let block_slice = rope.byte_slice(block.range.clone());
            let contiguous_storage: Option<String> = if block_slice.as_str().is_none() {
                let mut s = String::with_capacity(block_len);
                for c in block_slice.chunks() {
                    s.push_str(c);
                }
                Some(s)
            } else {
                None
            };
            let block_bytes: &[u8] = match &contiguous_storage {
                Some(s) => s.as_bytes(),
                None => block_slice.as_str().unwrap_or("").as_bytes(),
            };

            let mut parse_ticks = 0u32;
            let mut progress_cb = |_: &ParseState| {
                parse_ticks = parse_ticks.wrapping_add(1);
                (parse_ticks & 1023) == 0 && budget.is_some_and(|limit| started.elapsed() >= limit)
            };
            let opts = budget.map(|_| ParseOptions::new().progress_callback(&mut progress_cb));
            let mut read_cb = |byte_offset: usize, _: Point| -> &[u8] {
                if byte_offset < block_bytes.len() {
                    &block_bytes[byte_offset..]
                } else {
                    &[]
                }
            };
            self.parser.reset();
            let Some(tree) = self.parser.parse_with_options(&mut read_cb, None, opts) else {
                self.parser.reset();
                return None;
            };

            let mut doc_raw = Vec::new();
            if let Some(query) = &grammar.query {
                self.query_cursor.set_byte_range(0..usize::MAX);
                let mut captures =
                    self.query_cursor
                        .captures(query, tree.root_node(), block_bytes);
                let mut tick = 0usize;
                while let Some((mat, capture_idx)) = captures.next() {
                    tick += 1;
                    if (tick & 255) == 0 && budget.is_some_and(|limit| started.elapsed() >= limit) {
                        return None;
                    }
                    let cap = mat.captures[*capture_idx];
                    let style = grammar.capture_styles[cap.index as usize];
                    if style == StyleId::Text {
                        continue;
                    }
                    let s = block.range.start + cap.node.start_byte().min(block_len);
                    let e = block.range.start + cap.node.end_byte().min(block_len);
                    if e > s {
                        doc_raw.push(ByteSpan {
                            start: s,
                            end: e,
                            style,
                            font: FontClass::Mono,
                            flags: 0,
                        });
                    }
                }
            }

            let doc_spans = flatten_spans(doc_raw);
            Some((
                CachedCodeBlock {
                    key,
                    doc_range: block.range.clone(),
                    doc_start_row,
                    tree,
                    dirty_local_ranges: Vec::new(),
                    needs_reparse: false,
                },
                doc_spans,
            ))
        }

        /// Incrementally reparses `cb.tree` and returns document-coordinate `(window, replacement_spans)` patches!
        fn reparse_cached_block_incremental(
            &mut self,
            rope: &Rope,
            block: &Block,
            cb: &mut CachedCodeBlock,
            started: Instant,
            budget: Option<Duration>,
        ) -> Option<Vec<(Range<usize>, Vec<ByteSpan>)>> {
            let block_len = block.range.end.saturating_sub(block.range.start);
            cb.doc_start_row = rope.byte_to_line(block.range.start);
            let grammar = Self::ensure_grammar(&mut self.grammars, cb.key);
            if self.current_key != Some(cb.key) {
                if self.parser.set_language(&grammar.language).is_err() {
                    return None;
                }
                self.current_key = Some(cb.key);
            }

            let block_slice = rope.byte_slice(block.range.clone());
            let mut parse_ticks = 0u32;
            let mut progress_cb = |_: &ParseState| {
                parse_ticks = parse_ticks.wrapping_add(1);
                (parse_ticks & 1023) == 0 && budget.is_some_and(|limit| started.elapsed() >= limit)
            };
            let opts = budget.map(|_| ParseOptions::new().progress_callback(&mut progress_cb));
            let mut read_cb = |byte_offset: usize, _: Point| -> &[u8] {
                if byte_offset >= block_len {
                    return &[];
                }
                let (mut chunks, chunk_start, _, _) = block_slice.chunks_at_byte(byte_offset);
                match chunks.next() {
                    Some(c) => &c.as_bytes()[byte_offset - chunk_start..],
                    None => &[],
                }
            };
            self.parser.reset();
            let Some(new_tree) = self
                .parser
                .parse_with_options(&mut read_cb, Some(&cb.tree), opts)
            else {
                self.parser.reset();
                return None;
            };

            let mut raw_dirty: Vec<Range<usize>> = std::mem::take(&mut cb.dirty_local_ranges);
            for r in cb.tree.changed_ranges(&new_tree) {
                raw_dirty.push(r.start_byte.min(block_len)..r.end_byte.min(block_len));
            }
            cb.tree = new_tree;
            cb.needs_reparse = false;

            if block_len == 0 {
                return Some(vec![(block.range.start..block.range.start, Vec::new())]);
            }
            if raw_dirty.is_empty() {
                return Some(Vec::new());
            }

            let root = cb.tree.root_node();
            let expanded: Vec<Range<usize>> = raw_dirty
                .into_iter()
                .map(|r| expand_window_to_ast_context(root, &block_slice, r))
                .collect();
            let windows = merge_ranges(expanded);
            let mut out_patches = Vec::with_capacity(windows.len());

            for w in windows {
                if w.start >= w.end {
                    continue;
                }
                let mut win_raw = Vec::with_capacity(32);

                if let Some(query) = &grammar.query {
                    let candidate = root
                        .descendant_for_byte_range(w.start, w.end.min(root.end_byte()))
                        .unwrap_or(root);

                    let mut scope_nodes: Vec<Node> = Vec::with_capacity(4);
                    if candidate.id() == root.id() && root.child_count() > 16 {
                        let mut child_opt = root.first_child_for_byte(w.start);
                        while let Some(ch) = child_opt {
                            if ch.start_byte() >= w.end {
                                break;
                            }
                            if ch.end_byte() > w.start {
                                scope_nodes.push(ch);
                            }
                            child_opt = ch.next_sibling();
                        }
                        if scope_nodes.is_empty() {
                            scope_nodes.push(root);
                        }
                    } else {
                        scope_nodes.push(candidate);
                    }

                    let mut tick = 0usize;
                    for qnode in scope_nodes {
                        self.query_cursor.set_byte_range(w.clone());
                        let provider = RopeTextProvider { slice: block_slice };
                        let mut captures = self.query_cursor.captures(query, qnode, provider);
                        while let Some((mat, capture_idx)) = captures.next() {
                            tick += 1;
                            if (tick & 255) == 0
                                && budget.is_some_and(|limit| started.elapsed() >= limit)
                            {
                                return None;
                            }
                            let cap = mat.captures[*capture_idx];
                            let style = grammar.capture_styles[cap.index as usize];
                            if style == StyleId::Text {
                                continue;
                            }
                            let s = cap.node.start_byte().min(block_len);
                            let e = cap.node.end_byte().min(block_len);
                            if e > s && e > w.start && s < w.end {
                                win_raw.push(ByteSpan {
                                    start: s,
                                    end: e,
                                    style,
                                    font: FontClass::Mono,
                                    flags: 0,
                                });
                            }
                        }
                    }
                }

                let flat = flatten_spans(win_raw);
                let doc_win = (block.range.start + w.start)..(block.range.start + w.end);
                let mut clipped = Vec::with_capacity(flat.len());
                for sp in flat {
                    if sp.end <= w.start {
                        continue;
                    }
                    if sp.start >= w.end {
                        break;
                    }
                    let cs = sp.start.max(w.start);
                    let ce = sp.end.min(w.end);
                    if ce > cs {
                        clipped.push(ByteSpan {
                            start: block.range.start + cs,
                            end: block.range.start + ce,
                            style: sp.style,
                            font: sp.font,
                            flags: sp.flags,
                        });
                    }
                }
                out_patches.push((doc_win, clipped));
            }

            Some(out_patches)
        }
    }
}

#[cfg(not(feature = "treesitter"))]
mod ts {
    use std::time::Duration;

    use super::*;

    pub struct CacheSeed;

    pub struct Engine;
    impl Engine {
        pub fn new() -> Self {
            Self
        }
        pub fn new_worker() -> Self {
            Self
        }
        pub fn export_cache_seed(&self) -> CacheSeed {
            CacheSeed
        }
        pub fn import_cache_seed(&mut self, _seed: CacheSeed) {}
        pub fn clear_cache(&mut self) {}
        pub fn apply_edits(&mut self, _edits: &[InputEditRecord]) {}
        #[allow(clippy::too_many_arguments)]
        pub fn parse_in_place(
            &mut self,
            revision: u64,
            rope: &Rope,
            mode: LanguageMode,
            budget: Option<Duration>,
            snapshot: &mut HighlightSnapshot,
            _edits: &[InputEditRecord],
            _edited_post_range: Option<Range<usize>>,
        ) -> bool {
            if let Some(s) = self.parse_full(revision, rope, mode, budget, Some(snapshot)) {
                *snapshot = s;
                true
            } else {
                false
            }
        }
        pub fn parse_full(
            &mut self,
            revision: u64,
            rope: &Rope,
            mode: LanguageMode,
            _budget: Option<Duration>,
            _prev_snapshot: Option<&HighlightSnapshot>,
        ) -> Option<HighlightSnapshot> {
            let blocks = segment_document_rope(rope, mode);
            let mut spans = Vec::new();
            let mut line_scratch = String::new();
            for block in &blocks {
                match block.kind {
                    BlockKind::Prose => {
                        let slice = rope.byte_slice(block.range.clone());
                        let mut rel = 0usize;
                        for ls in slice.lines() {
                            let raw_len = ls.len_bytes();
                            let raw_str: &str = if let Some(s) = ls.as_str() {
                                s
                            } else {
                                line_scratch.clear();
                                for c in ls.chunks() {
                                    line_scratch.push_str(c);
                                }
                                &line_scratch
                            };
                            let line = raw_str.strip_suffix('\n').unwrap_or(raw_str);
                            scan_prose_line(line, block.range.start + rel, &mut spans);
                            rel += raw_len;
                        }
                    }
                    BlockKind::FencedCode(LanguageMode::Sql)
                    | BlockKind::UnfencedCode(LanguageMode::Sql) => {
                        let slice = rope.byte_slice(block.range.clone());
                        let mut owned = String::with_capacity(slice.len_bytes());
                        for c in slice.chunks() {
                            owned.push_str(c);
                        }
                        tokenize_sql(&owned, block.range.start, &mut spans);
                    }
                    BlockKind::FencedCode(_) | BlockKind::UnfencedCode(_) => {}
                }
            }
            Some(HighlightSnapshot {
                revision,
                mode,
                blocks,
                spans: flatten_spans(spans),
            })
        }
    }
}

/// Lightweight exact SQL tokenizer (emits only colored tokens; block mono font is carried by `is_mono_line`).
fn tokenize_sql(src: &str, base: usize, out: &mut Vec<ByteSpan>) {
    if src.is_empty() {
        return;
    }
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut up_buf = [0u8; 16];

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'-' && i + 1 < n && bytes[i + 1] == b'-' {
            let start = i;
            i += 2;
            match memchr::memchr(b'\n', &bytes[i..]) {
                Some(rel) => i += rel,
                None => i = n,
            }
            out.push(ByteSpan {
                start: base + start,
                end: base + i,
                style: StyleId::Comment,
                font: FontClass::Mono,
                flags: 0,
            });
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = if i + 1 < n { i + 2 } else { n };
            out.push(ByteSpan {
                start: base + start,
                end: base + i,
                style: StyleId::Comment,
                font: FontClass::Mono,
                flags: 0,
            });
            continue;
        }
        if b == b'\'' || b == b'"' || b == b'`' {
            let q = b;
            let start = i;
            i += 1;
            let mut closed = false;
            while let Some(rel) = memchr::memchr(q, &bytes[i..]) {
                i += rel + 1;
                if i < n && bytes[i] == q {
                    i += 1;
                    continue;
                }
                closed = true;
                break;
            }
            if !closed {
                i = n;
            }
            out.push(ByteSpan {
                start: base + start,
                end: base + i,
                style: if q == b'\'' {
                    StyleId::String
                } else {
                    StyleId::Key
                },
                font: FontClass::Mono,
                flags: 0,
            });
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            out.push(ByteSpan {
                start: base + start,
                end: base + i,
                style: StyleId::Number,
                font: FontClass::Mono,
                flags: 0,
            });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let wlen = i - start;
            let mut look = i;
            while look < n && (bytes[look] == b' ' || bytes[look] == b'\t') {
                look += 1;
            }
            let style = if wlen <= 16 {
                for (dst, &src_b) in up_buf.iter_mut().zip(bytes[start..i].iter()) {
                    *dst = src_b.to_ascii_uppercase();
                }
                let upper = unsafe { std::str::from_utf8_unchecked(&up_buf[..wlen]) };
                if matches!(upper, "TRUE" | "FALSE" | "NULL") {
                    StyleId::Number
                } else if is_sql_keyword(upper) {
                    StyleId::Keyword
                } else if is_sql_type(upper) {
                    StyleId::Type
                } else if look < n && bytes[look] == b'(' {
                    StyleId::Call
                } else {
                    StyleId::Text
                }
            } else if look < n && bytes[look] == b'(' {
                StyleId::Call
            } else {
                StyleId::Text
            };
            if style != StyleId::Text {
                out.push(ByteSpan {
                    start: base + start,
                    end: base + i,
                    style,
                    font: FontClass::Mono,
                    flags: 0,
                });
            }
            continue;
        }
        i += 1;
    }
}

fn is_sql_keyword(w: &str) -> bool {
    matches!(
        w,
        "ADD" | "ALL" | "ALTER" | "AND" | "AS" | "ASC" | "BEGIN" | "BETWEEN" | "BY" | "CASE"
            | "CAST" | "CHECK" | "COMMIT" | "CONSTRAINT" | "CREATE" | "CROSS" | "DATABASE"
            | "DEFAULT" | "DELETE" | "DESC" | "DISTINCT" | "DROP" | "ELSE" | "END" | "EXISTS"
            | "EXPLAIN" | "FOREIGN" | "FROM" | "FULL" | "GROUP" | "HAVING" | "IF" | "IN"
            | "INDEX" | "INNER" | "INSERT" | "INTO" | "IS" | "JOIN" | "KEY" | "LEFT" | "LIKE"
            | "LIMIT" | "NOT" | "OFFSET" | "ON" | "OR" | "ORDER" | "OUTER" | "PRIMARY"
            | "REFERENCES" | "RETURNING" | "RIGHT" | "ROLLBACK" | "SELECT" | "SET" | "TABLE"
            | "THEN" | "UNION" | "UNIQUE" | "UPDATE" | "USING" | "VALUES" | "VIEW" | "WHEN"
            | "WHERE" | "WITH" | "COUNT" | "SUM" | "AVG" | "MIN" | "MAX"
    )
}

fn is_sql_type(w: &str) -> bool {
    matches!(
        w,
        "INT" | "INTEGER" | "BIGINT" | "SMALLINT" | "TEXT" | "VARCHAR" | "CHAR" | "BOOLEAN"
            | "BOOL" | "FLOAT" | "DOUBLE" | "DECIMAL" | "NUMERIC" | "DATE" | "TIME" | "TIMESTAMP"
            | "BLOB" | "JSON" | "JSONB" | "UUID"
    )
}

fn flatten_spans(mut spans: Vec<ByteSpan>) -> Vec<ByteSpan> {
    spans.retain(|s| s.end > s.start);
    if spans.len() <= 1 {
        return spans;
    }

    spans.sort_by_key(|s| {
        let priority = if s.style == StyleId::Text { 0u8 } else { 1u8 };
        (priority, std::cmp::Reverse(s.end - s.start), s.start)
    });

    let mut starts: Vec<usize> = (0..spans.len()).collect();
    starts.sort_unstable_by_key(|&i| spans[i].start);

    let mut out: Vec<ByteSpan> = Vec::with_capacity(spans.len() + 4);
    let mut heap: BinaryHeap<(usize, usize)> = BinaryHeap::with_capacity(16);
    let mut cursor = 0usize;
    let mut pos = spans[starts[0]].start;

    loop {
        while let Some(&(_, end)) = heap.peek() {
            if end <= pos {
                heap.pop();
            } else {
                break;
            }
        }
        while cursor < starts.len() && spans[starts[cursor]].start <= pos {
            let idx = starts[cursor];
            let end = spans[idx].end;
            if end > pos {
                heap.push((idx, end));
            }
            cursor += 1;
        }
        let Some(&(best_idx, best_end)) = heap.peek() else {
            if cursor >= starts.len() {
                break;
            }
            pos = spans[starts[cursor]].start;
            continue;
        };
        let next_pos = if cursor < starts.len() {
            best_end.min(spans[starts[cursor]].start)
        } else {
            best_end
        };
        if next_pos > pos {
            let chosen = &spans[best_idx];
            if let Some(last) = out.last_mut() {
                if last.end == pos
                    && last.style == chosen.style
                    && last.font == chosen.font
                    && last.flags == chosen.flags
                {
                    last.end = next_pos;
                } else {
                    out.push(ByteSpan {
                        start: pos,
                        end: next_pos,
                        style: chosen.style,
                        font: chosen.font,
                        flags: chosen.flags,
                    });
                }
            } else {
                out.push(ByteSpan {
                    start: pos,
                    end: next_pos,
                    style: chosen.style,
                    font: chosen.font,
                    flags: chosen.flags,
                });
            }
        }
        pos = next_pos;
    }

    out
}

pub type AsyncReadyCallback = Arc<dyn Fn() + Send + Sync>;

pub struct Highlighter {
    sync_engine: ts::Engine,
    pub snapshot: HighlightSnapshot,
    tx: Option<mpsc::Sender<WorkerRequest>>,
    rx: Arc<Mutex<mpsc::Receiver<WorkerResponse>>>,
    worker_handle: Option<thread::JoinHandle<()>>,
    revision: u64,
    mode: LanguageMode,
    has_warm_cache: bool,
    recent_edits: Vec<(u64, Vec<InputEditRecord>)>,
}

impl Drop for Highlighter {
    fn drop(&mut self) {
        // Close request channel first so the background thread exits its recv loop, then join
        // before freeing any FFI callback context!
        drop(self.tx.take());
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }
}

fn combined_post_edit_range(edits: &[InputEditRecord]) -> Option<Range<usize>> {
    if edits.is_empty() {
        return None;
    }
    if edits.len() == 1 {
        return Some(edits[0].start_byte..edits[0].new_end_byte);
    }
    let mut min_s = usize::MAX;
    let mut max_e = 0usize;
    let mut tail_delta: isize = 0;
    for e in edits.iter().rev() {
        let s = (e.start_byte as isize + tail_delta).max(0) as usize;
        let end = (e.new_end_byte as isize + tail_delta).max(s as isize) as usize;
        min_s = min_s.min(s);
        max_e = max_e.max(end);
        tail_delta += e.new_end_byte as isize - e.old_end_byte as isize;
    }
    Some(min_s..max_e)
}

impl Highlighter {
    pub fn new(on_ready: Option<AsyncReadyCallback>) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<WorkerRequest>();
        let (res_tx, res_rx) = mpsc::channel::<WorkerResponse>();

        let worker_handle = thread::Builder::new()
            .name("quill-highlight".into())
            .spawn(move || {
                let mut engine = ts::Engine::new_worker();
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    engine.clear_cache();
                    if let Some(snap) =
                        engine.parse_full(req.revision, &req.rope, req.mode, None, None)
                    {
                        let seed = engine.export_cache_seed();
                        if res_tx
                            .send(WorkerResponse {
                                snapshot: snap,
                                cache_seed: seed,
                            })
                            .is_err()
                        {
                            break;
                        }
                        if let Some(ref cb) = on_ready {
                            cb();
                        }
                    }
                }
            })
            .ok();

        Self {
            sync_engine: ts::Engine::new(),
            snapshot: HighlightSnapshot::default(),
            tx: Some(req_tx),
            rx: Arc::new(Mutex::new(res_rx)),
            worker_handle,
            revision: 0,
            mode: LanguageMode::Auto,
            has_warm_cache: false,
            recent_edits: Vec::new(),
        }
    }

    pub fn mode(&self) -> LanguageMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: LanguageMode, rope: &Rope) {
        if self.mode == mode
            && self.snapshot.mode == mode
            && self.snapshot.revision == self.revision
        {
            return;
        }
        self.mode = mode;
        self.sync_engine.clear_cache();
        self.has_warm_cache = false;
        self.recent_edits.clear();
        self.schedule(rope, &[], None);
    }

    pub fn schedule(&mut self, rope: &Rope, edits: &[InputEditRecord], cs: Option<&ChangeSet>) {
        let _ = self.poll_async();

        self.revision = self.revision.wrapping_add(1);
        if let Some(change) = cs {
            self.snapshot.shift_by_changeset(change);
        }
        self.sync_engine.apply_edits(edits);

        if edits.is_empty() || edits.len() > 64 {
            self.recent_edits.clear();
            if edits.len() > 64 {
                self.has_warm_cache = false;
            }
        } else {
            self.recent_edits.push((self.revision, edits.to_vec()));
            if self.recent_edits.len() > 32 {
                self.recent_edits.drain(0..(self.recent_edits.len() - 32));
            }
        }

        if self.mode == LanguageMode::Plain || rope.len_bytes() == 0 {
            let _ = self.sync_engine.parse_in_place(
                self.revision,
                rope,
                self.mode,
                None,
                &mut self.snapshot,
                edits,
                None,
            );
            self.has_warm_cache = true;
            self.recent_edits.clear();
            return;
        }

        let try_sync = rope.len_bytes() <= 200_000 || (self.has_warm_cache && edits.len() <= 64);
        if try_sync {
            let budget = std::time::Duration::from_millis(3);
            let edit_win = combined_post_edit_range(edits);
            if self.sync_engine.parse_in_place(
                self.revision,
                rope,
                self.mode,
                Some(budget),
                &mut self.snapshot,
                edits,
                edit_win,
            ) {
                self.has_warm_cache = true;
                self.recent_edits.clear();
                return;
            }
            self.has_warm_cache = false;
        }

        if let Some(ref tx) = self.tx {
            let _ = tx.send(WorkerRequest {
                revision: self.revision,
                mode: self.mode,
                rope: rope.clone(),
            });
        }
    }

    pub fn parse_sync(&mut self, rope: &Rope) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(snap) = self.sync_engine.parse_full(
            self.revision,
            rope,
            self.mode,
            None,
            Some(&self.snapshot),
        ) {
            self.snapshot = snap;
            self.has_warm_cache = true;
            self.recent_edits.clear();
        }
    }

    pub fn poll_async(&mut self) -> bool {
        let mut latest: Option<WorkerResponse> = None;
        if let Ok(rx) = self.rx.lock() {
            while let Ok(resp) = rx.try_recv() {
                if resp.snapshot.mode == self.mode
                    && resp.snapshot.revision >= self.snapshot.revision
                {
                    latest = Some(resp);
                }
            }
        }
        let Some(resp) = latest else {
            return false;
        };

        if resp.snapshot.revision == self.revision {
            self.snapshot = resp.snapshot;
            self.sync_engine.import_cache_seed(resp.cache_seed);
            self.has_warm_cache = true;
            self.recent_edits.clear();
            return true;
        }

        if resp.snapshot.revision < self.revision {
            let needed_first = resp.snapshot.revision + 1;
            if let Some(start_idx) = self
                .recent_edits
                .iter()
                .position(|(rev, _)| *rev == needed_first)
            {
                let mut contiguous = true;
                let mut expected = needed_first;
                for (rev, _) in &self.recent_edits[start_idx..] {
                    if *rev != expected {
                        contiguous = false;
                        break;
                    }
                    expected += 1;
                }
                if contiguous && expected == self.revision + 1 {
                    self.sync_engine.import_cache_seed(resp.cache_seed);
                    for (_, eds) in &self.recent_edits[start_idx..] {
                        self.sync_engine.apply_edits(eds);
                    }
                    self.has_warm_cache = true;
                }
            }
        }
        false
    }
}
