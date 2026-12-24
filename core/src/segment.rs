use std::ops::Range;

use ropey::Rope;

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

    #[inline]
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
            .unwrap_or("");
        if token.eq_ignore_ascii_case("text")
            || token.eq_ignore_ascii_case("txt")
            || token.eq_ignore_ascii_case("plain")
            || token.eq_ignore_ascii_case("plaintext")
            || token.eq_ignore_ascii_case("md")
            || token.eq_ignore_ascii_case("markdown")
        {
            Self::Plain
        } else if token.eq_ignore_ascii_case("js")
            || token.eq_ignore_ascii_case("javascript")
            || token.eq_ignore_ascii_case("ts")
            || token.eq_ignore_ascii_case("typescript")
            || token.eq_ignore_ascii_case("tsx")
            || token.eq_ignore_ascii_case("jsx")
            || token.eq_ignore_ascii_case("mjs")
            || token.eq_ignore_ascii_case("cjs")
            || token.eq_ignore_ascii_case("vue")
            || token.eq_ignore_ascii_case("svelte")
        {
            Self::Web
        } else if token.eq_ignore_ascii_case("python")
            || token.eq_ignore_ascii_case("py")
            || token.eq_ignore_ascii_case("python3")
            || token.eq_ignore_ascii_case("py3")
        {
            Self::Python
        } else if token.eq_ignore_ascii_case("go") || token.eq_ignore_ascii_case("golang") {
            Self::Go
        } else if token.eq_ignore_ascii_case("rs") || token.eq_ignore_ascii_case("rust") {
            Self::Rust
        } else if token.eq_ignore_ascii_case("swift") {
            Self::Swift
        } else if token.eq_ignore_ascii_case("c")
            || token.eq_ignore_ascii_case("cpp")
            || token.eq_ignore_ascii_case("c++")
            || token.eq_ignore_ascii_case("cxx")
            || token.eq_ignore_ascii_case("h")
            || token.eq_ignore_ascii_case("hpp")
            || token.eq_ignore_ascii_case("cc")
            || token.eq_ignore_ascii_case("objc")
            || token.eq_ignore_ascii_case("objective-c")
        {
            Self::Cpp
        } else if token.eq_ignore_ascii_case("java")
            || token.eq_ignore_ascii_case("cs")
            || token.eq_ignore_ascii_case("csharp")
            || token.eq_ignore_ascii_case("c#")
            || token.eq_ignore_ascii_case("kotlin")
            || token.eq_ignore_ascii_case("kt")
        {
            Self::Java
        } else if token.eq_ignore_ascii_case("sh")
            || token.eq_ignore_ascii_case("bash")
            || token.eq_ignore_ascii_case("shell")
            || token.eq_ignore_ascii_case("zsh")
            || token.eq_ignore_ascii_case("console")
            || token.eq_ignore_ascii_case("fish")
        {
            Self::Shell
        } else if token.eq_ignore_ascii_case("sql")
            || token.eq_ignore_ascii_case("mysql")
            || token.eq_ignore_ascii_case("sqlite")
            || token.eq_ignore_ascii_case("postgres")
            || token.eq_ignore_ascii_case("postgresql")
        {
            Self::Sql
        } else if token.eq_ignore_ascii_case("json")
            || token.eq_ignore_ascii_case("jsonc")
            || token.eq_ignore_ascii_case("json5")
        {
            Self::Json
        } else if token.eq_ignore_ascii_case("yaml") || token.eq_ignore_ascii_case("yml") {
            Self::Yaml
        } else if token.eq_ignore_ascii_case("html")
            || token.eq_ignore_ascii_case("htm")
            || token.eq_ignore_ascii_case("xml")
            || token.eq_ignore_ascii_case("svg")
        {
            Self::Html
        } else if token.eq_ignore_ascii_case("css")
            || token.eq_ignore_ascii_case("scss")
            || token.eq_ignore_ascii_case("less")
        {
            Self::Css
        } else {
            Self::Auto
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub style: StyleId,
    pub font: FontClass,
    pub flags: u8,
}

/// Returns `(fence_char, fence_len, info_string_start_rel)` if `line` starts a fence.
#[inline]
pub fn parse_fence(line: &str) -> Option<(u8, usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i + 3 > bytes.len() || (bytes[i] != b'`' && bytes[i] != b'~') {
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

#[inline]
fn is_closing_fence(line: &str, open_char: u8, open_len: usize) -> bool {
    let Some((ch, len, after)) = parse_fence(line) else {
        return false;
    };
    ch == open_char && len >= open_len && line[after..].trim().is_empty()
}

#[inline]
fn is_mostly_cjk(s: &str) -> bool {
    if s.is_ascii() {
        return false;
    }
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

/// Zero-allocation case-insensitive ASCII substring search (`needle_upper` must be uppercase ASCII).
#[inline]
fn contains_ascii_icase(haystack: &str, needle_upper: &[u8]) -> bool {
    let h = haystack.as_bytes();
    let n = needle_upper.len();
    if n == 0 || h.len() < n {
        return false;
    }
    let first_u = needle_upper[0];
    let first_l = first_u.to_ascii_lowercase();
    let end = h.len() - n;
    let mut i = 0usize;
    while i <= end {
        let b = h[i];
        if (b == first_u || b == first_l) && h[i..i + n].eq_ignore_ascii_case(needle_upper) {
            return true;
        }
        i += 1;
    }
    false
}

/// Scores a non-fenced paragraph to decide whether it is a bare code snippet
/// and which language fits best as a whole block (zero heap allocations).
pub fn score_unfenced_block(text: &str) -> Option<(LanguageMode, bool, bool)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut non_empty_lines = trimmed.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = non_empty_lines.next()?;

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
            || trimmed.bytes().any(|b| b.is_ascii_digit()))
    {
        let json_like = first.starts_with('{')
            || first
                .chars()
                .nth(1)
                .map(|c| {
                    matches!(
                        c,
                        '"' | '{' | '[' | '0'..='9' | 't' | 'f' | 'n' | ']' | ' ' | '\t' | '\n'
                    )
                })
                .unwrap_or(true);
        let sample = if trimmed.len() > 2048 {
            let mut e = 2048;
            while !trimmed.is_char_boundary(e) {
                e -= 1;
            }
            &trimmed[..e]
        } else {
            trimmed
        };
        if json_like && !is_mostly_cjk(sample) {
            return Some((LanguageMode::Json, false, false));
        }
    }

    let mut scores = [0i32; LanguageMode::COUNT];
    let mut is_tsx = false;
    let mut is_csharp = false;

    for line in std::iter::once(first).chain(non_empty_lines).take(64) {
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
        if line.starts_with("#include") || line.starts_with("#define") || line.starts_with("#pragma")
        {
            scores[LanguageMode::Cpp as usize] += 6;
            continue;
        }
        if line.starts_with("```") {
            continue;
        }

        let line_cjk = is_mostly_cjk(line);
        if line_cjk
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
        if line.ends_with(';')
            && line.contains(':')
            && !line.contains("::")
            && !line.contains("https://")
            && !line.contains("http://")
        {
            let prop = line.split(':').next().unwrap_or("").trim();
            if !prop.is_empty()
                && prop.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                && prop.contains('-')
            {
                scores[LanguageMode::Css as usize] += 3;
            }
        }

        let lb = line.as_bytes();
        let mut fw_end = 0usize;
        while fw_end < lb.len()
            && (lb[fw_end].is_ascii_alphanumeric() || lb[fw_end] == b'_' || lb[fw_end] == b'$')
        {
            fw_end += 1;
        }
        let first_word = &line[..fw_end];

        // SQL (zero heap allocation)
        let is_sql_lead = first_word.eq_ignore_ascii_case("SELECT")
            || first_word.eq_ignore_ascii_case("INSERT")
            || first_word.eq_ignore_ascii_case("UPDATE")
            || first_word.eq_ignore_ascii_case("DELETE")
            || first_word.eq_ignore_ascii_case("ALTER")
            || first_word.eq_ignore_ascii_case("CREATE")
            || first_word.eq_ignore_ascii_case("DROP")
            || first_word.eq_ignore_ascii_case("EXPLAIN")
            || first_word.eq_ignore_ascii_case("WITH");
        if is_sql_lead
            && line.contains(' ')
            && (contains_ascii_icase(line, b"FROM ")
                || contains_ascii_icase(line, b"INTO ")
                || contains_ascii_icase(line, b"TABLE ")
                || contains_ascii_icase(line, b"WHERE ")
                || contains_ascii_icase(line, b"VALUES ")
                || contains_ascii_icase(line, b"SET "))
        {
            scores[LanguageMode::Sql as usize] += 6;
        } else if first_word.eq_ignore_ascii_case("FROM")
            || first_word.eq_ignore_ascii_case("WHERE")
            || first_word.eq_ignore_ascii_case("ORDER")
            || first_word.eq_ignore_ascii_case("GROUP")
            || first_word.eq_ignore_ascii_case("HAVING")
            || first_word.eq_ignore_ascii_case("LIMIT")
            || first_word.eq_ignore_ascii_case("INNER")
            || first_word.eq_ignore_ascii_case("LEFT")
            || first_word.eq_ignore_ascii_case("RIGHT")
            || first_word.eq_ignore_ascii_case("JOIN")
        {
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
        if first_word == "def" && line.contains('(') && (line.contains("):") || line.contains("->"))
        {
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
        if first_word == "import"
            && !line.contains(" from ")
            && !line.contains('{')
            && !line.contains('"')
        {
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
        if matches!(first_word, "package" | "defer" | "go") && !line_cjk {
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
        ) && (line.contains('(')
            || line.contains('{')
            || line.contains(';')
            || line.contains("std::"))
        {
            scores[LanguageMode::Cpp as usize] += 4;
        }
        if line.contains("std::") || line.contains("printf(") {
            scores[LanguageMode::Cpp as usize] += 4;
        }

        // Java / C#
        if matches!(first_word, "public" | "private" | "protected" | "namespace")
            && (line.contains('{')
                || line.contains(';')
                || line.contains("class ")
                || line.contains("void "))
        {
            scores[LanguageMode::Java as usize] += 4;
            if first_word == "namespace"
                || line.contains("Console.Write")
                || line.contains("using System")
            {
                is_csharp = true;
                scores[LanguageMode::Java as usize] += 3;
            }
        }

        // Shell
        if matches!(
            first_word,
            "echo"
                | "cd"
                | "sudo"
                | "curl"
                | "git"
                | "npm"
                | "pnpm"
                | "yarn"
                | "docker"
                | "pip"
                | "mkdir"
                | "chmod"
                | "grep"
                | "ls"
                | "cat"
                | "export"
                | "source"
        ) && (line.contains(' ') || line.contains('|') || line.contains('$'))
            && (line.contains("--")
                || line.contains('$')
                || line.contains('|')
                || line.contains('/')
                || line.contains('"')
                || matches!(
                    first_word,
                    "npm"
                        | "pnpm"
                        | "yarn"
                        | "docker"
                        | "git"
                        | "curl"
                        | "sudo"
                        | "chmod"
                        | "mkdir"
                        | "echo"
                        | "cd"
                        | "pip"
                        | "export"
                ))
        {
            scores[LanguageMode::Shell as usize] += 4;
        }

        // YAML key: value (exclude URLs and natural language "Note: see https://...")
        if !line.starts_with("http://") && !line.starts_with("https://") && !line_cjk {
            if let Some(colon) = memchr::memchr(b':', lb) {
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

/// Segments a `Rope` directly into ordered non-overlapping `Block`s without allocating a full-document `String`.
pub fn segment_document_rope(rope: &Rope, mode: LanguageMode) -> Vec<Block> {
    let len = rope.len_bytes();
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

    if let Some(full) = rope.slice(..).as_str() {
        return segment_document(full, mode);
    }

    let mut blocks = Vec::new();
    let mut offset = 0usize;
    let mut open_fence: Option<(u8, usize, usize, LanguageMode, bool, bool)> = None;
    let mut para_start: Option<usize> = None;
    let mut para_end = 0usize;
    let mut line_scratch = String::new();
    let mut para_scratch = String::new();

    let score_rope_range = |range: Range<usize>, scratch: &mut String| -> Option<(LanguageMode, bool, bool)> {
        let slice = rope.byte_slice(range);
        if let Some(s) = slice.as_str() {
            score_unfenced_block(s)
        } else {
            scratch.clear();
            // Cap copy for huge unfenced paragraphs while keeping head + tail check for JSON braces.
            let total = slice.len_bytes();
            if total <= 8192 {
                for chunk in slice.chunks() {
                    scratch.push_str(chunk);
                }
            } else {
                let mut head_rem = 6144usize;
                for chunk in slice.chunks() {
                    if head_rem == 0 {
                        break;
                    }
                    let take = chunk.len().min(head_rem);
                    let mut end = take;
                    while !chunk.is_char_boundary(end) {
                        end -= 1;
                    }
                    scratch.push_str(&chunk[..end]);
                    head_rem = head_rem.saturating_sub(end);
                }
                scratch.push('\n');
                let tail_start = {
                    let mut b = total.saturating_sub(512);
                    while b < total && (rope.byte(b) & 0xC0) == 0x80 {
                        b += 1;
                    }
                    b
                };
                for chunk in slice.byte_slice(tail_start..total).chunks() {
                    scratch.push_str(chunk);
                }
            }
            score_unfenced_block(scratch)
        }
    };

    let flush_para = |blocks: &mut Vec<Block>,
                      start: &mut Option<usize>,
                      end: usize,
                      scratch: &mut String| {
        if let Some(s) = start.take() {
            if s < end {
                if let Some((lang, is_tsx, is_csharp)) = score_rope_range(s..end, scratch) {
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

    for raw_line_slice in rope.lines() {
        let raw_len = raw_line_slice.len_bytes();
        if raw_len == 0 {
            continue;
        }
        let line_start = offset;
        let line_end = offset + raw_len;
        offset = line_end;

        let raw_line: &str = if let Some(s) = raw_line_slice.as_str() {
            s
        } else {
            line_scratch.clear();
            for c in raw_line_slice.chunks() {
                line_scratch.push_str(c);
            }
            &line_scratch
        };
        let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);

        if let Some((f_char, f_len, content_start, lang, is_tsx, is_csharp)) = open_fence {
            if is_closing_fence(line, f_char, f_len) {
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
            flush_para(&mut blocks, &mut para_start, para_end, &mut para_scratch);
            let info = line[info_rel..].trim();
            let raw_alias = info
                .split(|c: char| c.is_whitespace() || c == '{' || c == ',')
                .next()
                .unwrap_or("");
            let lang = LanguageMode::from_alias(info);
            let is_tsx = raw_alias.eq_ignore_ascii_case("tsx") || raw_alias.eq_ignore_ascii_case("jsx");
            let is_csharp = raw_alias.eq_ignore_ascii_case("cs")
                || raw_alias.eq_ignore_ascii_case("csharp")
                || raw_alias.eq_ignore_ascii_case("c#");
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
            flush_para(&mut blocks, &mut para_start, para_end, &mut para_scratch);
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
        flush_para(&mut blocks, &mut para_start, para_end, &mut para_scratch);
    }

    for block in &mut blocks {
        if let BlockKind::FencedCode(LanguageMode::Auto) = block.kind {
            if let Some((inferred, is_tsx, is_csharp)) =
                score_rope_range(block.range.clone(), &mut para_scratch)
            {
                block.kind = BlockKind::FencedCode(inferred);
                block.is_tsx = is_tsx;
                block.is_csharp = is_csharp;
            }
        }
    }

    blocks
}

/// Segments a document string into ordered non-overlapping `Block`s.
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
                .unwrap_or("");
            let lang = LanguageMode::from_alias(info);
            let is_tsx = raw_alias.eq_ignore_ascii_case("tsx") || raw_alias.eq_ignore_ascii_case("jsx");
            let is_csharp = raw_alias.eq_ignore_ascii_case("cs")
                || raw_alias.eq_ignore_ascii_case("csharp")
                || raw_alias.eq_ignore_ascii_case("c#");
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
    let bytes = line.as_bytes();
    let mut trimmed_start = 0usize;
    while trimmed_start < bytes.len() && (bytes[trimmed_start] == b' ' || bytes[trimmed_start] == b'\t') {
        trimmed_start += 1;
    }
    if trimmed_start >= bytes.len() {
        return;
    }
    let trimmed = &line[trimmed_start..];
    let tb = trimmed.as_bytes();

    // Fence line styling (e.g. ```ts / ``` / ~~~)
    if (tb[0] == b'`' || tb[0] == b'~') && parse_fence(line).is_some() {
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
    if tb[0] == b'#' {
        let hashes = tb.iter().take_while(|&&b| b == b'#').count();
        if (1..=6).contains(&hashes) && tb.get(hashes) == Some(&b' ') {
            out.push(ByteSpan {
                start: base_offset + trimmed_start,
                end: base_offset + line.len(),
                style: StyleId::Heading,
                font: FontClass::Prose,
                flags: RUN_FLAG_BOLD,
            });
            return;
        }
    }

    // Blockquote marker
    if tb[0] == b'>' && (tb.len() == 1 || tb[1] == b' ') {
        out.push(ByteSpan {
            start: base_offset + trimmed_start,
            end: base_offset + trimmed_start + 1,
            style: StyleId::Mark,
            font: FontClass::Prose,
            flags: 0,
        });
    }

    // Multi-backtick inline code spans: SIMD `memchr` skips lines without backticks immediately!
    let Some(mut i) = memchr::memchr(b'`', bytes) else {
        return;
    };
    while i < bytes.len() {
        let open = i;
        while i < bytes.len() && bytes[i] == b'`' {
            i += 1;
        }
        let tick_len = i - open;
        let mut j = i;
        let mut closed = None;
        while let Some(rel) = memchr::memchr(b'`', &bytes[j..]) {
            let close_start = j + rel;
            j = close_start;
            while j < bytes.len() && bytes[j] == b'`' {
                j += 1;
            }
            if j - close_start == tick_len {
                closed = Some(j);
                break;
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
        match memchr::memchr(b'`', &bytes[i..]) {
            Some(rel) => i += rel,
            None => break,
        }
    }
}
