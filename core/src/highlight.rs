use std::ops::Range;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use ropey::Rope;

use crate::segment::{scan_prose_line, segment_document, Block, BlockKind, ByteSpan, LanguageMode};
use crate::theme::{FontClass, StyleId};
use crate::transaction::{ChangeSet, InputEditRecord};

#[derive(Debug, Clone, Default)]
pub struct HighlightSnapshot {
    pub revision: u64,
    pub mode: LanguageMode,
    pub blocks: Vec<Block>,
    /// Sorted by `start`, non-overlapping byte spans.
    pub spans: Vec<ByteSpan>,
}

impl HighlightSnapshot {
    /// Shifts existing spans and blocks across an edit so there is zero flicker
    /// while waiting for an asynchronous re-parse on huge pastes.
    pub fn shift_by_changeset(&mut self, cs: &ChangeSet) {
        let mut next_spans = Vec::with_capacity(self.spans.len());
        for mut sp in self.spans.drain(..) {
            sp.start = cs.map_byte_post(sp.start);
            sp.end = cs.map_byte_post(sp.end);
            if sp.end > sp.start {
                next_spans.push(sp);
            }
        }
        self.spans = next_spans;
        let mut next_blocks = Vec::with_capacity(self.blocks.len());
        for mut b in self.blocks.drain(..) {
            b.range.start = cs.map_byte_post(b.range.start);
            b.range.end = cs.map_byte_post(b.range.end);
            if b.range.end > b.range.start {
                next_blocks.push(b);
            }
        }
        self.blocks = next_blocks;
    }

    pub fn spans_in_range(&self, range: Range<usize>) -> &[ByteSpan] {
        let first = self.spans.partition_point(|s| s.end <= range.start);
        let mut end = first;
        while end < self.spans.len() && self.spans[end].start < range.end {
            end += 1;
        }
        &self.spans[first..end]
    }
}

struct WorkerRequest {
    revision: u64,
    mode: LanguageMode,
    rope: Rope,
}

#[cfg(feature = "treesitter")]
mod ts {
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use streaming_iterator::StreamingIterator;
    use tree_sitter::{InputEdit, Language, ParseOptions, ParseState, Parser, Point, Query, QueryCursor, Tree};

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum GrammarKey {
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

    // tree-sitter-typescript and tree-sitter-cpp ship only TS/C++ deltas without base JS/C rules.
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
                    format!("{JS_BASE_HIGHLIGHTS_QUERY}\n{}", tree_sitter_typescript::HIGHLIGHTS_QUERY),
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

    struct CompiledGrammar {
        language: Language,
        query: Option<Query>,
        capture_styles: Vec<StyleId>,
    }

    pub struct Engine {
        parser: Parser,
        grammars: HashMap<GrammarKey, CompiledGrammar>,
        /// Cached parse tree for single-block explicit modes (incremental fast path).
        single_tree: Option<(GrammarKey, Tree)>,
        use_single_tree: bool,
    }

    impl Engine {
        pub fn new() -> Self {
            Self {
                parser: Parser::new(),
                grammars: HashMap::new(),
                single_tree: None,
                use_single_tree: true,
            }
        }

        pub fn new_worker() -> Self {
            Self {
                parser: Parser::new(),
                grammars: HashMap::new(),
                single_tree: None,
                use_single_tree: false,
            }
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
            if let Some((_, ref mut tree)) = self.single_tree {
                for e in edits {
                    tree.edit(&InputEdit {
                        start_byte: e.start_byte,
                        old_end_byte: e.old_end_byte,
                        new_end_byte: e.new_end_byte,
                        start_position: Point::new(e.start_point.0, e.start_point.1),
                        old_end_position: Point::new(e.old_end_point.0, e.old_end_point.1),
                        new_end_position: Point::new(e.new_end_point.0, e.new_end_point.1),
                    });
                }
            }
        }

        /// Parses the entire document. Returns `None` if `budget` expires before completion.
        pub fn parse(
            &mut self,
            revision: u64,
            rope: &Rope,
            mode: LanguageMode,
            budget: Option<Duration>,
        ) -> Option<HighlightSnapshot> {
            let started = Instant::now();
            if mode == LanguageMode::Plain || rope.len_bytes() == 0 {
                self.single_tree = None;
                return Some(HighlightSnapshot {
                    revision,
                    mode,
                    blocks: if rope.len_bytes() == 0 {
                        Vec::new()
                    } else {
                        vec![Block {
                            kind: BlockKind::Prose,
                            range: 0..rope.len_bytes(),
                            is_tsx: false,
                            is_csharp: false,
                        }]
                    },
                    spans: Vec::new(),
                });
            }

            let text = rope.to_string();
            let blocks = segment_document(&text, mode);
            let mut spans = Vec::new();

            // Fast incremental single-tree path for explicit language modes (main thread only).
            let is_single_code = self.use_single_tree && mode != LanguageMode::Auto && blocks.len() == 1;
            if !is_single_code {
                self.single_tree = None;
            }

            for block in &blocks {
                if let Some(limit) = budget {
                    if started.elapsed() >= limit {
                        return None;
                    }
                }
                match block.kind {
                    BlockKind::Prose => {
                        let slice = &text[block.range.clone()];
                        let mut rel = 0usize;
                        for raw_line in slice.split_inclusive('\n') {
                            let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
                            scan_prose_line(line, block.range.start + rel, &mut spans);
                            rel += raw_line.len();
                        }
                    }
                    BlockKind::FencedCode(LanguageMode::Sql)
                    | BlockKind::UnfencedCode(LanguageMode::Sql) => {
                        tokenize_sql(&text[block.range.clone()], block.range.start, &mut spans);
                    }
                    BlockKind::FencedCode(lang) | BlockKind::UnfencedCode(lang) => {
                        let Some(key) =
                            GrammarKey::for_block(lang, block.is_tsx, block.is_csharp)
                        else {
                            // Unrecognized fenced code block: still render mono!
                            spans.push(ByteSpan {
                                start: block.range.start,
                                end: block.range.end,
                                style: StyleId::Text,
                                font: FontClass::Mono,
                                flags: 0,
                            });
                            continue;
                        };
                        let grammar = Self::ensure_grammar(&mut self.grammars, key);
                        if self.parser.set_language(&grammar.language).is_err() {
                            spans.push(ByteSpan {
                                start: block.range.start,
                                end: block.range.end,
                                style: StyleId::Text,
                                font: FontClass::Mono,
                                flags: 0,
                            });
                            continue;
                        }

                        let old_tree = if is_single_code {
                            match &self.single_tree {
                                Some((k, t)) if *k == key => Some(t),
                                _ => None,
                            }
                        } else {
                            None
                        };

                        let block_text = &text[block.range.clone()];
                        let mut progress_cb = |_: &ParseState| {
                            budget.is_some_and(|limit| started.elapsed() >= limit)
                        };
                        let opts =
                            budget.map(|_| ParseOptions::new().progress_callback(&mut progress_cb));
                        let block_bytes = block_text.as_bytes();
                        let mut read_cb = |byte_offset: usize, _: Point| {
                            if byte_offset < block_bytes.len() {
                                &block_bytes[byte_offset..]
                            } else {
                                &[][..]
                            }
                        };
                        let Some(tree) = self.parser.parse_with_options(&mut read_cb, old_tree, opts)
                        else {
                            return None; // timed out
                        };

                        // Base Mono span for the entire code block.
                        spans.push(ByteSpan {
                            start: block.range.start,
                            end: block.range.end,
                            style: StyleId::Text,
                            font: FontClass::Mono,
                            flags: 0,
                        });

                        // Extract highlight captures.
                        if let Some(query) = &grammar.query {
                            let mut cursor = QueryCursor::new();
                            let mut captures =
                                cursor.captures(query, tree.root_node(), block_text.as_bytes());
                            while let Some((mat, capture_idx)) = captures.next() {
                                let cap = mat.captures[*capture_idx];
                                let style = grammar.capture_styles[cap.index as usize];
                                if style == StyleId::Text {
                                    continue;
                                }
                                let s = block.range.start + cap.node.start_byte();
                                let e = block.range.start + cap.node.end_byte();
                                if e > s {
                                    spans.push(ByteSpan {
                                        start: s,
                                        end: e,
                                        style,
                                        font: FontClass::Mono,
                                        flags: 0,
                                    });
                                }
                            }
                        }

                        if is_single_code {
                            self.single_tree = Some((key, tree));
                        }
                    }
                }
            }

            // Normalize spans into sorted non-overlapping list (later/more-specific wins over Text).
            let normalized = flatten_spans(spans);
            Some(HighlightSnapshot {
                revision,
                mode,
                blocks,
                spans: normalized,
            })
        }
    }
}

#[cfg(not(feature = "treesitter"))]
mod ts {
    use std::time::Duration;

    use super::*;

    pub struct Engine;
    impl Engine {
        pub fn new() -> Self {
            Self
        }
        pub fn new_worker() -> Self {
            Self
        }
        pub fn apply_edits(&mut self, _edits: &[InputEditRecord]) {}
        pub fn parse(
            &mut self,
            revision: u64,
            rope: &Rope,
            mode: LanguageMode,
            _budget: Option<Duration>,
        ) -> Option<HighlightSnapshot> {
            let text = rope.to_string();
            let blocks = segment_document(&text, mode);
            let mut spans = Vec::new();
            for block in &blocks {
                match block.kind {
                    BlockKind::Prose => {
                        let slice = &text[block.range.clone()];
                        let mut rel = 0usize;
                        for raw_line in slice.split_inclusive('\n') {
                            let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
                            scan_prose_line(line, block.range.start + rel, &mut spans);
                            rel += raw_line.len();
                        }
                    }
                    BlockKind::FencedCode(LanguageMode::Sql)
                    | BlockKind::UnfencedCode(LanguageMode::Sql) => {
                        tokenize_sql(&text[block.range.clone()], block.range.start, &mut spans);
                    }
                    BlockKind::FencedCode(_) | BlockKind::UnfencedCode(_) => {
                        spans.push(ByteSpan {
                            start: block.range.start,
                            end: block.range.end,
                            style: StyleId::Text,
                            font: FontClass::Mono,
                            flags: 0,
                        });
                    }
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

/// Lightweight exact SQL tokenizer (replaces 13 MB tree-sitter-sequel grammar).
fn tokenize_sql(src: &str, base: usize, out: &mut Vec<ByteSpan>) {
    if src.is_empty() {
        return;
    }
    out.push(ByteSpan {
        start: base,
        end: base + src.len(),
        style: StyleId::Text,
        font: FontClass::Mono,
        flags: 0,
    });
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        let b = bytes[i];
        // Line comment: -- ...
        if b == b'-' && i + 1 < n && bytes[i + 1] == b'-' {
            let start = i;
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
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
        // Block comment: /* ... */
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
        // Strings / quoted identifiers: '...', "...", `...` (with doubled-quote escape)
        if b == b'\'' || b == b'"' || b == b'`' {
            let q = b;
            let start = i;
            i += 1;
            while i < n {
                if bytes[i] == q {
                    i += 1;
                    if i < n && bytes[i] == q {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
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
        // Numeric literal
        if b.is_ascii_digit() {
            let start = i;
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
        // Identifier / keyword / function call
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            let upper = word.to_ascii_uppercase();
            let mut look = i;
            while look < n && (bytes[look] == b' ' || bytes[look] == b'\t') {
                look += 1;
            }
            let style = if matches!(upper.as_str(), "TRUE" | "FALSE" | "NULL") {
                StyleId::Number
            } else if is_sql_keyword(&upper) {
                StyleId::Keyword
            } else if is_sql_type(&upper) {
                StyleId::Type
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

/// Flattens overlapping spans into sorted, non-overlapping spans where
/// non-`Text` style spans override base `Text` Mono spans, and narrower spans win.
fn flatten_spans(mut spans: Vec<ByteSpan>) -> Vec<ByteSpan> {
    if spans.is_empty() {
        return spans;
    }
    // Collect unique boundary points.
    let mut points = Vec::with_capacity(spans.len() * 2);
    for sp in &spans {
        if sp.end > sp.start {
            points.push(sp.start);
            points.push(sp.end);
        }
    }
    points.sort_unstable();
    points.dedup();
    if points.len() < 2 {
        return Vec::new();
    }

    // Sort spans so higher-priority spans appear later when scanned (wider/base first,
    // colored narrower tokens last).
    spans.sort_by_key(|s| {
        let priority = if s.style == StyleId::Text { 0u8 } else { 1u8 };
        (priority, std::cmp::Reverse(s.end - s.start), s.start)
    });

    // Sweep-line active set (small for code blocks; fast in practice).
    let mut out: Vec<ByteSpan> = Vec::with_capacity(points.len());
    let mut starts: Vec<usize> = (0..spans.len()).collect();
    starts.sort_by_key(|&i| spans[i].start);
    let mut cursor = 0usize;
    let mut active: Vec<usize> = Vec::new();

    for w in points.windows(2) {
        let a = w[0];
        let b = w[1];
        if a >= b {
            continue;
        }
        while cursor < starts.len() && spans[starts[cursor]].start <= a {
            active.push(starts[cursor]);
            cursor += 1;
        }
        active.retain(|&idx| spans[idx].end > a);
        if active.is_empty() {
            continue;
        }
        // Pick winner: colored beats Text, narrower beats wider, later beats earlier.
        let mut best = active[0];
        for &idx in &active[1..] {
            let s_best = &spans[best];
            let s_cur = &spans[idx];
            let best_key = (
                s_best.style != StyleId::Text,
                std::cmp::Reverse(s_best.end - s_best.start),
                best,
            );
            let cur_key = (
                s_cur.style != StyleId::Text,
                std::cmp::Reverse(s_cur.end - s_cur.start),
                idx,
            );
            if cur_key > best_key {
                best = idx;
            }
        }
        let chosen = &spans[best];
        if let Some(last) = out.last_mut() {
            if last.end == a
                && last.style == chosen.style
                && last.font == chosen.font
                && last.flags == chosen.flags
            {
                last.end = b;
                continue;
            }
        }
        out.push(ByteSpan {
            start: a,
            end: b,
            style: chosen.style,
            font: chosen.font,
            flags: chosen.flags,
        });
    }
    out
}

pub type AsyncReadyCallback = Arc<dyn Fn() + Send + Sync>;

pub struct Highlighter {
    sync_engine: ts::Engine,
    pub snapshot: HighlightSnapshot,
    tx: Option<mpsc::Sender<WorkerRequest>>,
    rx: Arc<Mutex<mpsc::Receiver<HighlightSnapshot>>>,
    revision: u64,
    mode: LanguageMode,
}

impl Highlighter {
    pub fn new(on_ready: Option<AsyncReadyCallback>) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<WorkerRequest>();
        let (res_tx, res_rx) = mpsc::channel::<HighlightSnapshot>();

        thread::Builder::new()
            .name("quill-highlight".into())
            .spawn(move || {
                let mut engine = ts::Engine::new_worker();
                while let Ok(mut req) = req_rx.recv() {
                    // Drain stale queued requests to always parse the newest revision.
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    if let Some(snap) = engine.parse(req.revision, &req.rope, req.mode, None) {
                        if res_tx.send(snap).is_err() {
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
            revision: 0,
            mode: LanguageMode::Auto,
        }
    }

    pub fn mode(&self) -> LanguageMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: LanguageMode, rope: &Rope) {
        if self.mode == mode && self.snapshot.mode == mode && self.snapshot.revision == self.revision {
            return;
        }
        self.mode = mode;
        self.schedule(rope, &[], None);
    }

    /// Runs incremental parse with a 3ms synchronous budget. If exceeded or text is >200KB,
    /// keeps shifted old spans and dispatches to the background worker thread.
    pub fn schedule(&mut self, rope: &Rope, edits: &[InputEditRecord], cs: Option<&ChangeSet>) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(change) = cs {
            self.snapshot.shift_by_changeset(change);
        }
        self.sync_engine.apply_edits(edits);

        if self.mode == LanguageMode::Plain || rope.len_bytes() == 0 {
            self.snapshot = self
                .sync_engine
                .parse(self.revision, rope, self.mode, None)
                .unwrap_or_default();
            return;
        }

        // Large pastes skip straight to background worker so UI never stalls.
        if rope.len_bytes() <= 200_000 {
            let budget = std::time::Duration::from_millis(3);
            if let Some(snap) =
                self.sync_engine
                    .parse(self.revision, rope, self.mode, Some(budget))
            {
                self.snapshot = snap;
                return;
            }
        }

        if let Some(ref tx) = self.tx {
            let _ = tx.send(WorkerRequest {
                revision: self.revision,
                mode: self.mode,
                rope: rope.clone(),
            });
        }
    }

    /// Forces synchronous parse (used in tests and initial small loads).
    pub fn parse_sync(&mut self, rope: &Rope) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(snap) = self.sync_engine.parse(self.revision, rope, self.mode, None) {
            self.snapshot = snap;
        }
    }

    /// Polls completed background highlight results. Returns true if a newer snapshot was adopted.
    pub fn poll_async(&mut self) -> bool {
        let mut updated = false;
        if let Ok(rx) = self.rx.lock() {
            while let Ok(snap) = rx.try_recv() {
                if snap.revision >= self.snapshot.revision && snap.mode == self.mode {
                    self.snapshot = snap;
                    updated = true;
                }
            }
        }
        updated
    }
}
