use std::ops::Range;

use crate::theme::{FontClass, StyleId, RUN_FLAG_BOLD, RUN_FLAG_INLINE_CODE_BG};

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LanguageMode {
    #[default]
    Auto = 0,
    Plain = 1,
    Web = 2,
    Python = 3,
    Go = 4,
    Rust = 5,
    Swift = 6,
    Cpp = 7,
    Java = 8,
    Shell = 9,
    Sql = 10,
    Json = 11,
    Yaml = 12,
    Html = 13,
    Css = 14,
}

impl LanguageMode {
    pub const COUNT: usize = 15;

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Plain,
            2 => Self::Web,
            3 => Self::Python,
            4 => Self::Go,
            5 => Self::Rust,
            6 => Self::Swift,
            7 => Self::Cpp,
            8 => Self::Java,
            9 => Self::Shell,
            10 => Self::Sql,
            11 => Self::Json,
            12 => Self::Yaml,
            13 => Self::Html,
            14 => Self::Css,
            _ => Self::Auto,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Plain => "纯文本",
            Self::Web => "JS / TS",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Rust => "Rust",
            Self::Swift => "Swift",
            Self::Cpp => "C / C++",
            Self::Java => "Java / C#",
            Self::Shell => "Shell",
            Self::Sql => "SQL",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Html => "HTML",
            Self::Css => "CSS",
        }
    }

    pub fn from_alias(raw: &str) -> Self {
        let token = raw
            .trim()
            .split(|c: char| c.is_whitespace() || c == '{' || c == ',')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match token.as_str() {
            "text" | "txt" | "plain" | "plaintext" | "md" | "markdown" => Self::Plain,
            "js" | "javascript" | "ts" | "typescript" | "tsx" | "jsx" | "mjs" | "cjs" | "vue"
            | "svelte" => Self::Web,
            "python" | "py" | "python3" | "py3" => Self::Python,
            "go" | "golang" => Self::Go,
            "rs" | "rust" => Self::Rust,
            "swift" => Self::Swift,
            "c" | "cpp" | "c++" | "cxx" | "h" | "hpp" | "cc" | "objc" | "objective-c" => Self::Cpp,
            "java" | "cs" | "csharp" | "c#" | "kotlin" | "kt" => Self::Java,
            "sh" | "bash" | "shell" | "zsh" | "console" | "fish" => Self::Shell,
            "sql" | "mysql" | "sqlite" | "postgres" | "postgresql" => Self::Sql,
            "json" | "jsonc" | "json5" => Self::Json,
            "yaml" | "yml" => Self::Yaml,
            "html" | "htm" | "xml" | "svg" => Self::Html,
            "css" | "scss" | "less" => Self::Css,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Prose,
    FencedCode(LanguageMode),
    UnfencedCode(LanguageMode),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// Byte range inside the document covered by this block.
    pub range: Range<usize>,
    /// True if this block should be parsed as TSX (vs plain TS).
    pub is_tsx: bool,
    /// True if this block should be parsed as C# (vs Java).
    pub is_csharp: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub style: StyleId,
    pub font: FontClass,
    pub flags: u8,
}

/// Returns `(fence_char, fence_len, info_string_start_rel)` if `line` starts a fence.
fn parse_fence(line: &str) -> Option<(u8, usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i >= bytes.len() || (bytes[i] != b'`' && bytes[i] != b'~') {
        return None;
    }
    let ch = bytes[i];
    let start = i;
    while i < bytes.len() && bytes[i] == ch {
        i += 1;
    }
    let len = i - start;
    if len < 3 {
        return None;
    }
    Some((ch, len, i))
}

fn is_closing_fence(line: &str, open_char: u8, open_len: usize) -> bool {
    let Some((ch, len, after)) = parse_fence(line) else {
        return false;
    };
    ch == open_char && len >= open_len && line[after..].trim().is_empty()
}

fn is_mostly_cjk(s: &str) -> bool {
    let mut cjk = 0usize;
    let mut code = 0usize;
    for ch in s.chars() {
        if ('\u{3000}'..='\u{9FFF}').contains(&ch) || ('\u{FF00}'..='\u{FFEF}').contains(&ch) {
            cjk += 1;
        } else if matches!(
            ch,
            '{' | '}' | '[' | ']' | ';' | '=' | '(' | ')' | '<' | '>' | '\\' | '|' | '&'
        ) {
            code += 1;
        }
    }
    cjk > 0 && cjk >= code * 3
}

/// Scores a non-fenced paragraph to decide whether it is a bare code snippet
/// and which language fits best as a whole block (no line-by-line jumping).
pub fn score_unfenced_block(text: &str) -> Option<(LanguageMode, bool, bool)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let lines: Vec<&str> = trimmed
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }

    let first = lines[0];
    // Markdown headings / blockquotes are prose.
    if first.starts_with("# ")
        || first.starts_with("## ")
        || first.starts_with("### ")
        || first.starts_with("#### ")
        || first.starts_with("> ")
    {
        return None;
    }
    if first.starts_with("#!") {
        return Some((LanguageMode::Shell, false, false));
    }

    // Strict-ish JSON detection: starts with { or [ and looks structural.
    if (first.starts_with('{') || first.starts_with('['))
        && (trimmed.contains("\":")
            || trimmed.ends_with('}')
            || trimmed.ends_with(']')
            || trimmed == "{"
            || trimmed == "[")
        && (trimmed.contains('"')
            || trimmed.contains(':')
            || trimmed.chars().any(|c| c.is_ascii_digit()))
    {
        // Guard against prose like "[TODO] fix this"
        let json_like = first.starts_with('{')
            || first
                .chars()
                .nth(1)
                .map(|c| matches!(c, '"' | '{' | '[' | '0'..='9' | 't' | 'f' | 'n' | ']' | ' ' | '\t' | '\n'))
                .unwrap_or(true);
        if json_like && !is_mostly_cjk(trimmed) {
            return Some((LanguageMode::Json, false, false));
        }
    }

    let mut scores = [0i32; LanguageMode::COUNT];
    let mut is_tsx = false;
    let mut is_csharp = false;

    for line in &lines {
        if line.starts_with("//") || line.starts_with("/*") {
            scores[LanguageMode::Web as usize] += 1;
            scores[LanguageMode::Rust as usize] += 1;
            scores[LanguageMode::Go as usize] += 1;
            scores[LanguageMode::Cpp as usize] += 1;
            continue;
        }
        if line.starts_with("-- ") {
            scores[LanguageMode::Sql as usize] += 4;
            continue;
        }
        if line.starts_with("#include") || line.starts_with("#define") || line.starts_with("#pragma") {
            scores[LanguageMode::Cpp as usize] += 6;
            continue;
        }
        if line.starts_with("```") {
            continue;
        }

        // Ignore natural Chinese prose lines without strong code anchors.
        if is_mostly_cjk(line)
            && !line.contains("const ")
            && !line.contains("let ")
            && !line.contains("def ")
            && !line.contains("fn ")
            && !line.contains("func ")
            && !line.contains("SELECT ")
            && !line.contains("select ")
            && !line.contains("import ")
        {
            continue;
        }

        // HTML / XML / JSX tags
        if line.starts_with('<')
            && line.len() > 2
            && matches!(line.as_bytes()[1], b'a'..=b'z' | b'A'..=b'Z' | b'/' | b'!')
            && line.contains('>')
        {
            scores[LanguageMode::Html as usize] += 4;
            if line.contains("className=") || line.contains("=>") {
                is_tsx = true;
                scores[LanguageMode::Web as usize] += 6;
            }
        }

        // CSS selectors / rules
        if (line.starts_with('.') || line.starts_with('#') || line.starts_with('@'))
            && line.contains('{')
            && !line.contains("=>")
            && !line.contains("fn ")
        {
            scores[LanguageMode::Css as usize] += 4;
        }
        if line.ends_with(';') && line.contains(':') && !line.contains("::") && !line.contains("https://") && !line.contains("http://") {
            let prop = line.split(':').next().unwrap_or("").trim();
            if !prop.is_empty()
                && prop.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                && prop.contains('-')
            {
                scores[LanguageMode::Css as usize] += 3;
            }
        }

        let first_word = line
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
            .next()
            .unwrap_or("");
        let upper_word = first_word.to_ascii_uppercase();

        // SQL
        if matches!(
            upper_word.as_str(),
            "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "ALTER" | "CREATE" | "DROP" | "EXPLAIN" | "WITH"
        ) && (line.contains(' ') && (line.to_ascii_uppercase().contains("FROM ")
            || line.to_ascii_uppercase().contains("INTO ")
            || line.to_ascii_uppercase().contains("TABLE ")
            || line.to_ascii_uppercase().contains("WHERE ")
            || line.to_ascii_uppercase().contains("VALUES ")
            || line.to_ascii_uppercase().contains("SET ")))
        {
            scores[LanguageMode::Sql as usize] += 6;
        } else if matches!(
            upper_word.as_str(),
            "FROM" | "WHERE" | "ORDER" | "GROUP" | "HAVING" | "LIMIT" | "INNER" | "LEFT" | "RIGHT" | "JOIN"
        ) {
            scores[LanguageMode::Sql as usize] += 2;
        }

        // JS / TS
        if matches!(
            first_word,
            "const" | "let" | "var" | "export" | "function" | "interface" | "type"
        ) && (line.contains('=') || line.contains('(') || line.contains('{') || line.contains(':'))
        {
            scores[LanguageMode::Web as usize] += 4;
        }
        if first_word == "import" && (line.contains(" from ") || line.contains('{')) {
            scores[LanguageMode::Web as usize] += 6;
        }
        if line.contains("=>") || line.contains("console.log(") || line.contains("===") {
            scores[LanguageMode::Web as usize] += 3;
        }

        // Python
        if first_word == "def" && line.contains('(') && (line.contains("):") || line.contains("->")) {
            scores[LanguageMode::Python as usize] += 6;
        }
        if first_word == "async" && line.contains("def ") {
            scores[LanguageMode::Python as usize] += 6;
        }
        if first_word == "from" && line.contains(" import ") {
            scores[LanguageMode::Python as usize] += 6;
        }
        if matches!(first_word, "elif" | "except" | "pass" | "raise" | "lambda") {
            scores[LanguageMode::Python as usize] += 4;
        }
        if first_word == "print" && line.starts_with("print(") {
            scores[LanguageMode::Python as usize] += 4;
        }
        if matches!(first_word, "if" | "for" | "while" | "class" | "with") {
            let without_comment = line.split('#').next().unwrap_or(line).trim_end();
            if without_comment.ends_with(':') {
                scores[LanguageMode::Python as usize] += 4;
            }
        }
        if first_word == "import" && !line.contains(" from ") && !line.contains('{') && !line.contains('"') {
            scores[LanguageMode::Python as usize] += 3;
        }

        // Rust
        if matches!(first_word, "fn" | "impl" | "pub" | "mod" | "trait" | "match" | "use")
            && (line.contains("::")
                || line.contains("->")
                || line.contains('{')
                || line.contains(';')
                || first_word == "fn")
        {
            scores[LanguageMode::Rust as usize] += 5;
        }
        if line.contains("println!(") || line.contains("let mut ") || line.contains("&'") {
            scores[LanguageMode::Rust as usize] += 5;
        }

        // Go
        if matches!(first_word, "package" | "defer" | "go") && !is_mostly_cjk(line) {
            if first_word == "package" && line.split_whitespace().count() == 2 {
                scores[LanguageMode::Go as usize] += 6;
            } else if first_word == "defer" {
                scores[LanguageMode::Go as usize] += 4;
            }
        }
        if first_word == "func" && line.contains('(') {
            if line.contains("->") || line.contains("throws") || line.contains("async ") {
                scores[LanguageMode::Swift as usize] += 6;
            } else {
                scores[LanguageMode::Go as usize] += 5;
            }
        }
        if line.contains(":=") || line.contains("fmt.Print") {
            scores[LanguageMode::Go as usize] += 5;
        }

        // Swift
        if matches!(first_word, "guard" | "protocol" | "extension" | "actor" | "typealias") {
            scores[LanguageMode::Swift as usize] += 5;
        }
        if line.contains("throws ->") || line.contains("guard let ") {
            scores[LanguageMode::Swift as usize] += 5;
        }

        // C / C++
        if matches!(
            first_word,
            "int" | "void" | "unsigned" | "struct" | "typedef" | "template" | "constexpr"
        ) && (line.contains('(') || line.contains('{') || line.contains(';') || line.contains("std::"))
        {
            scores[LanguageMode::Cpp as usize] += 4;
        }
        if line.contains("std::") || line.contains("printf(") {
            scores[LanguageMode::Cpp as usize] += 4;
        }

        // Java / C#
        if matches!(first_word, "public" | "private" | "protected" | "namespace")
            && (line.contains('{') || line.contains(';') || line.contains("class ") || line.contains("void "))
        {
            scores[LanguageMode::Java as usize] += 4;
            if first_word == "namespace" || line.contains("Console.Write") || line.contains("using System") {
                is_csharp = true;
                scores[LanguageMode::Java as usize] += 3;
            }
        }

        // Shell
        if matches!(
            first_word,
            "echo" | "cd" | "sudo" | "curl" | "git" | "npm" | "pnpm" | "yarn" | "docker" | "pip"
                | "mkdir" | "chmod" | "grep" | "ls" | "cat" | "export" | "source"
        ) && (line.contains(' ') || line.contains('|') || line.contains('$'))
        {
            // Avoid mistaking English prose starting with "git" or "export".
            if line.contains("--") || line.contains('$') || line.contains('|') || line.contains('/') || line.contains('"') || matches!(first_word, "npm" | "pnpm" | "yarn" | "docker" | "git" | "curl" | "sudo" | "chmod" | "mkdir" | "echo" | "cd" | "pip" | "export") {
                scores[LanguageMode::Shell as usize] += 4;
            }
        }

        // YAML key: value (exclude URLs and natural language "Note: see https://...")
        if !line.starts_with("http://") && !line.starts_with("https://") && !is_mostly_cjk(line) {
            if let Some(colon) = line.find(':') {
                let key = &line[..colon];
                let after = &line[colon + 1..];
                let valid_key = !key.is_empty()
                    && !key.contains(' ')
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
                if valid_key
                    && (after.is_empty() || after.starts_with(' '))
                    && !after.contains("http://")
                    && !after.contains("https://")
                    && !line.ends_with(';')
                {
                    scores[LanguageMode::Yaml as usize] += 3;
                }
            }
        }
    }

    let mut best_lang = LanguageMode::Auto;
    let mut best_score = 0i32;
    for (mode_idx, &score) in scores.iter().enumerate().take(LanguageMode::COUNT).skip(2) {
        if score > best_score {
            best_score = score;
            best_lang = LanguageMode::from_u8(mode_idx as u8);
        }
    }

    if best_score >= 3 && best_lang != LanguageMode::Auto {
        Some((best_lang, is_tsx, is_csharp))
    } else {
        None
    }
}

/// Segments a document into ordered non-overlapping `Block`s.
/// In `Auto` mode, fenced code blocks AND unfenced code paragraphs coexist freely.
pub fn segment_document(text: &str, mode: LanguageMode) -> Vec<Block> {
    let len = text.len();
    if len == 0 {
        return Vec::new();
    }
    if mode == LanguageMode::Plain {
        return vec![Block {
            kind: BlockKind::Prose,
            range: 0..len,
            is_tsx: false,
            is_csharp: false,
        }];
    }
    if mode != LanguageMode::Auto {
        return vec![Block {
            kind: BlockKind::FencedCode(mode),
            range: 0..len,
            is_tsx: mode == LanguageMode::Web,
            is_csharp: false,
        }];
    }

    let mut blocks = Vec::new();
    let mut offset = 0usize;
    let mut open_fence: Option<(u8, usize, usize, LanguageMode, bool, bool)> = None;
    let mut para_start: Option<usize> = None;
    let mut para_end = 0usize;

    let flush_para = |blocks: &mut Vec<Block>, start: &mut Option<usize>, end: usize| {
        if let Some(s) = start.take() {
            if s < end {
                let slice = &text[s..end];
                if let Some((lang, is_tsx, is_csharp)) = score_unfenced_block(slice) {
                    blocks.push(Block {
                        kind: BlockKind::UnfencedCode(lang),
                        range: s..end,
                        is_tsx,
                        is_csharp,
                    });
                } else {
                    blocks.push(Block {
                        kind: BlockKind::Prose,
                        range: s..end,
                        is_tsx: false,
                        is_csharp: false,
                    });
                }
            }
        }
    };

    for raw_line in text.split_inclusive('\n') {
        let line_start = offset;
        let line_end = offset + raw_line.len();
        offset = line_end;
        let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);

        if let Some((f_char, f_len, content_start, lang, is_tsx, is_csharp)) = open_fence {
            if is_closing_fence(line, f_char, f_len) {
                // Record fence header/footer as Prose(mark) handled by caller, and inner code as FencedCode.
                if content_start < line_start {
                    blocks.push(Block {
                        kind: BlockKind::FencedCode(lang),
                        range: content_start..line_start,
                        is_tsx,
                        is_csharp,
                    });
                }
                blocks.push(Block {
                    kind: BlockKind::Prose,
                    range: line_start..line_end,
                    is_tsx: false,
                    is_csharp: false,
                });
                open_fence = None;
            }
            continue;
        }

        if let Some((f_char, f_len, info_rel)) = parse_fence(line) {
            flush_para(&mut blocks, &mut para_start, para_end);
            let info = line[info_rel..].trim();
            let raw_alias = info
                .split(|c: char| c.is_whitespace() || c == '{' || c == ',')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let lang = LanguageMode::from_alias(info);
            let is_tsx = matches!(raw_alias.as_str(), "tsx" | "jsx");
            let is_csharp = matches!(raw_alias.as_str(), "cs" | "csharp" | "c#");
            blocks.push(Block {
                kind: BlockKind::Prose,
                range: line_start..line_end,
                is_tsx: false,
                is_csharp: false,
            });
            open_fence = Some((f_char, f_len, line_end, lang, is_tsx, is_csharp));
            continue;
        }

        if line.trim().is_empty() {
            flush_para(&mut blocks, &mut para_start, para_end);
            blocks.push(Block {
                kind: BlockKind::Prose,
                range: line_start..line_end,
                is_tsx: false,
                is_csharp: false,
            });
        } else {
            if para_start.is_none() {
                para_start = Some(line_start);
            }
            para_end = line_end;
        }
    }

    if let Some((_, _, content_start, lang, is_tsx, is_csharp)) = open_fence {
        if content_start < len {
            blocks.push(Block {
                kind: BlockKind::FencedCode(lang),
                range: content_start..len,
                is_tsx,
                is_csharp,
            });
        }
    } else {
        flush_para(&mut blocks, &mut para_start, para_end);
    }

    // For fenced blocks whose info string was empty (LanguageMode::Auto), infer from body.
    for block in &mut blocks {
        if let BlockKind::FencedCode(LanguageMode::Auto) = block.kind {
            if let Some((inferred, is_tsx, is_csharp)) =
                score_unfenced_block(&text[block.range.clone()])
            {
                block.kind = BlockKind::FencedCode(inferred);
                block.is_tsx = is_tsx;
                block.is_csharp = is_csharp;
            }
        }
    }

    blocks
}

/// Scans a `Prose` block line for Markdown fence markers, headings, list/quote markers,
/// and multi-backtick inline code spans (marked `FontClass::Mono`).
pub fn scan_prose_line(line: &str, base_offset: usize, out: &mut Vec<ByteSpan>) {
    let trimmed_start = line.len() - line.trim_start_matches([' ', '\t']).len();
    let trimmed = &line[trimmed_start..];
    if trimmed.is_empty() {
        return;
    }

    // Fence line styling (e.g. ```ts / ``` / ~~~)
    if parse_fence(line).is_some() {
        out.push(ByteSpan {
            start: base_offset + trimmed_start,
            end: base_offset + line.len(),
            style: StyleId::Mark,
            font: FontClass::Mono,
            flags: 0,
        });
        return;
    }

    // Heading
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        out.push(ByteSpan {
            start: base_offset + trimmed_start,
            end: base_offset + line.len(),
            style: StyleId::Heading,
            font: FontClass::Prose,
            flags: RUN_FLAG_BOLD,
        });
        return;
    }

    // Blockquote marker
    if trimmed.starts_with("> ") || trimmed == ">" {
        out.push(ByteSpan {
            start: base_offset + trimmed_start,
            end: base_offset + trimmed_start + 1,
            style: StyleId::Mark,
            font: FontClass::Prose,
            flags: 0,
        });
    }

    // Multi-backtick inline code spans: ``a ` b``
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let open = i;
        while i < bytes.len() && bytes[i] == b'`' {
            i += 1;
        }
        let tick_len = i - open;
        let mut j = i;
        let mut closed = None;
        while j < bytes.len() {
            if bytes[j] == b'`' {
                let close_start = j;
                while j < bytes.len() && bytes[j] == b'`' {
                    j += 1;
                }
                if j - close_start == tick_len {
                    closed = Some(j);
                    break;
                }
            } else {
                j += 1;
            }
        }
        if let Some(close_end) = closed {
            out.push(ByteSpan {
                start: base_offset + open,
                end: base_offset + close_end,
                style: StyleId::InlineCode,
                font: FontClass::Mono,
                flags: RUN_FLAG_INLINE_CODE_BG,
            });
            i = close_end;
        }
    }
}
