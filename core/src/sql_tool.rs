//! Deterministic, lossless, zero-token-allocation SQL formatter and minifier.
//! Preserves string literals, quoted identifiers, comments, numbers, and identifier casing.

const MAX_OUTPUT: usize = 16 * 1024 * 1024;
const INDENT_SPACES: usize = 2;
const LF_INDENT_TABLE: &str = "\n                                                                                                                                ";
const SPACES_TABLE: &str = "                                                                                                                                ";

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlOp {
    Pretty = 0,
    Compact = 1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlOutcome {
    Formatted(String),
    AlreadyFormatted,
    Empty,
    OutputTooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokKind {
    Word,
    String,      // '...'
    QuotedIdent, // "..." or `...`
    Number,
    LineComment,  // -- ...
    BlockComment, // /* ... */
    LParen,
    RParen,
    Comma,
    Semicolon,
    Dot,
    Operator,
}

#[derive(Debug, Clone, Copy)]
struct Token<'a> {
    kind: TokKind,
    text: &'a str,
    upper: Option<&'static str>,
}

/// Zero-allocation stack uppercase helper for short ASCII words (all SQL keywords <= 10 bytes).
#[inline]
fn stack_upper<'b>(word: &str, buf: &'b mut [u8; 16]) -> Option<&'b str> {
    let bytes = word.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 || !word.is_ascii() {
        return None;
    }
    for (dst, &src) in buf.iter_mut().zip(bytes.iter()) {
        *dst = src.to_ascii_uppercase();
    }
    // SAFETY: input was verified ASCII, so uppercased bytes are valid UTF-8.
    Some(unsafe { std::str::from_utf8_unchecked(&buf[..bytes.len()]) })
}

#[inline]
fn lookup_sql_keyword(up: &str) -> Option<&'static str> {
    match up {
        "ALL" => Some("ALL"),
        "ALTER" => Some("ALTER"),
        "AND" => Some("AND"),
        "AS" => Some("AS"),
        "ASC" => Some("ASC"),
        "BEGIN" => Some("BEGIN"),
        "BETWEEN" => Some("BETWEEN"),
        "BY" => Some("BY"),
        "CASE" => Some("CASE"),
        "COMMIT" => Some("COMMIT"),
        "CONSTRAINT" => Some("CONSTRAINT"),
        "CREATE" => Some("CREATE"),
        "CROSS" => Some("CROSS"),
        "DEFAULT" => Some("DEFAULT"),
        "DELETE" => Some("DELETE"),
        "DESC" => Some("DESC"),
        "DISTINCT" => Some("DISTINCT"),
        "DROP" => Some("DROP"),
        "ELSE" => Some("ELSE"),
        "END" => Some("END"),
        "EXCEPT" => Some("EXCEPT"),
        "EXISTS" => Some("EXISTS"),
        "EXPLAIN" => Some("EXPLAIN"),
        "FALSE" => Some("FALSE"),
        "FOREIGN" => Some("FOREIGN"),
        "FROM" => Some("FROM"),
        "FULL" => Some("FULL"),
        "GROUP" => Some("GROUP"),
        "HAVING" => Some("HAVING"),
        "IF" => Some("IF"),
        "ILIKE" => Some("ILIKE"),
        "IN" => Some("IN"),
        "INNER" => Some("INNER"),
        "INSERT" => Some("INSERT"),
        "INTERSECT" => Some("INTERSECT"),
        "INTO" => Some("INTO"),
        "IS" => Some("IS"),
        "JOIN" => Some("JOIN"),
        "LEFT" => Some("LEFT"),
        "LIKE" => Some("LIKE"),
        "LIMIT" => Some("LIMIT"),
        "NATURAL" => Some("NATURAL"),
        "NOT" => Some("NOT"),
        "NULL" => Some("NULL"),
        "OFFSET" => Some("OFFSET"),
        "ON" => Some("ON"),
        "OR" => Some("OR"),
        "ORDER" => Some("ORDER"),
        "OUTER" => Some("OUTER"),
        "OVER" => Some("OVER"),
        "PARTITION" => Some("PARTITION"),
        "PRIMARY" => Some("PRIMARY"),
        "REFERENCES" => Some("REFERENCES"),
        "RETURNING" => Some("RETURNING"),
        "RIGHT" => Some("RIGHT"),
        "ROLLBACK" => Some("ROLLBACK"),
        "SELECT" => Some("SELECT"),
        "SET" => Some("SET"),
        "TABLE" => Some("TABLE"),
        "THEN" => Some("THEN"),
        "TRUE" => Some("TRUE"),
        "UNION" => Some("UNION"),
        "UNIQUE" => Some("UNIQUE"),
        "UPDATE" => Some("UPDATE"),
        "USING" => Some("USING"),
        "VALUES" => Some("VALUES"),
        "WHEN" => Some("WHEN"),
        "WHERE" => Some("WHERE"),
        "WINDOW" => Some("WINDOW"),
        "WITH" => Some("WITH"),
        _ => None,
    }
}

#[inline]
fn lookup_sql_function(up: &str) -> Option<&'static str> {
    match up {
        "AVG" => Some("AVG"),
        "CAST" => Some("CAST"),
        "COALESCE" => Some("COALESCE"),
        "COUNT" => Some("COUNT"),
        "MAX" => Some("MAX"),
        "MIN" => Some("MIN"),
        "SUM" => Some("SUM"),
        _ => None,
    }
}

fn tokenize(src: &str) -> Vec<Token<'_>> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::with_capacity(n / 4 + 8);
    let mut up_buf = [0u8; 16];

    while i < n {
        let b = bytes[i];
        // Skip whitespace in tight loop
        if b.is_ascii_whitespace() {
            i += 1;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        // Fast ASCII word path (identifiers / keywords — >95% of SQL tokens!)
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < n {
                let nb = bytes[i];
                if nb.is_ascii_alphanumeric() || nb == b'_' || nb == b'$' {
                    i += 1;
                } else if nb >= 0x80 {
                    let next = src[i..].chars().next().unwrap();
                    if next.is_alphanumeric() {
                        i += next.len_utf8();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            let text = &src[start..i];
            let upper = stack_upper(text, &mut up_buf).and_then(lookup_sql_keyword);
            tokens.push(Token {
                kind: TokKind::Word,
                text,
                upper,
            });
            continue;
        }
        // Single-character punctuation
        match b {
            b'(' => {
                tokens.push(Token { kind: TokKind::LParen, text: "(", upper: None });
                i += 1;
                continue;
            }
            b')' => {
                tokens.push(Token { kind: TokKind::RParen, text: ")", upper: None });
                i += 1;
                continue;
            }
            b',' => {
                tokens.push(Token { kind: TokKind::Comma, text: ",", upper: None });
                i += 1;
                continue;
            }
            b';' => {
                tokens.push(Token { kind: TokKind::Semicolon, text: ";", upper: None });
                i += 1;
                continue;
            }
            b'.' => {
                tokens.push(Token { kind: TokKind::Dot, text: ".", upper: None });
                i += 1;
                continue;
            }
            _ => {}
        }
        // Numbers
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i < n && (bytes[i] == b'e' || bytes[i] == b'E') {
                let mut j = i + 1;
                if j < n && (bytes[j] == b'+' || bytes[j] == b'-') {
                    j += 1;
                }
                if j < n && bytes[j].is_ascii_digit() {
                    i = j + 1;
                    while i < n && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            tokens.push(Token {
                kind: TokKind::Number,
                text: &src[start..i],
                upper: None,
            });
            continue;
        }
        // Single-quoted string literal (handles '' escape)
        if b == b'\'' {
            let start = i;
            i += 1;
            let mut closed = false;
            while let Some(rel) = memchr::memchr(b'\'', &bytes[i..]) {
                i += rel + 1;
                if i < n && bytes[i] == b'\'' {
                    i += 1;
                    continue;
                }
                closed = true;
                break;
            }
            if !closed {
                i = n;
            }
            tokens.push(Token {
                kind: TokKind::String,
                text: &src[start..i],
                upper: None,
            });
            continue;
        }
        // Quoted identifier: "..." or `...`
        if b == b'"' || b == b'`' {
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
            tokens.push(Token {
                kind: TokKind::QuotedIdent,
                text: &src[start..i],
                upper: None,
            });
            continue;
        }
        // Line comment: -- ...
        if b == b'-' && i + 1 < n && bytes[i + 1] == b'-' {
            let start = i;
            i += 2;
            match memchr::memchr(b'\n', &bytes[i..]) {
                Some(rel) => i += rel,
                None => i = n,
            }
            let text = src[start..i].trim_end_matches('\r');
            tokens.push(Token {
                kind: TokKind::LineComment,
                text,
                upper: None,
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
            tokens.push(Token {
                kind: TokKind::BlockComment,
                text: &src[start..i],
                upper: None,
            });
            continue;
        }
        // Non-ASCII Unicode words
        if b >= 0x80 {
            let ch = src[i..].chars().next().unwrap();
            if ch.is_alphabetic() {
                let start = i;
                i += ch.len_utf8();
                while i < n {
                    let next = src[i..].chars().next().unwrap();
                    if next.is_alphanumeric() || next == '_' || next == '$' {
                        i += next.len_utf8();
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    kind: TokKind::Word,
                    text: &src[start..i],
                    upper: None,
                });
                continue;
            }
            let start = i;
            i += ch.len_utf8();
            tokens.push(Token {
                kind: TokKind::Operator,
                text: &src[start..i],
                upper: None,
            });
            continue;
        }
        // Multi-char ASCII operators: <=, >=, <>, !=, ||, ::, ->, ->>
        let start = i;
        if i + 1 < n {
            let pair = &bytes[i..i + 2];
            if matches!(pair, b"<=" | b">=" | b"<>" | b"!=" | b"||" | b"::") {
                i += 2;
                tokens.push(Token {
                    kind: TokKind::Operator,
                    text: &src[start..i],
                    upper: None,
                });
                continue;
            }
            if pair == b"->" {
                i += if i + 2 < n && bytes[i + 2] == b'>' { 3 } else { 2 };
                tokens.push(Token {
                    kind: TokKind::Operator,
                    text: &src[start..i],
                    upper: None,
                });
                continue;
            }
        }
        i += 1;
        tokens.push(Token {
            kind: TokKind::Operator,
            text: &src[start..i],
            upper: None,
        });
    }

    tokens
}

#[inline]
fn word_upper<'a>(tok: &Token<'a>) -> Option<&'static str> {
    if tok.kind == TokKind::Word {
        tok.upper
    } else {
        None
    }
}

/// Zero-allocation contextual keyword uppercasing.
#[inline]
fn should_uppercase_token(tokens: &[Token<'_>], i: usize) -> Option<&'static str> {
    let tok = &tokens[i];
    if tok.kind != TokKind::Word || !tok.text.is_ascii() {
        return None;
    }
    if i > 0 && tokens[i - 1].kind == TokKind::Dot {
        return None;
    }
    if i > 0 && word_upper(&tokens[i - 1]) == Some("AS") {
        return None;
    }
    if let Some(kw) = tok.upper {
        return Some(kw);
    }
    let mut up_buf = [0u8; 16];
    let up = stack_upper(tok.text, &mut up_buf)?;
    if let Some(fn_kw) = lookup_sql_function(up) {
        return if tokens.get(i + 1).is_some_and(|t| t.kind == TokKind::LParen) {
            Some(fn_kw)
        } else {
            None
        };
    }
    if up == "KEY" {
        return if i > 0 && matches!(word_upper(&tokens[i - 1]), Some("PRIMARY" | "FOREIGN")) {
            Some("KEY")
        } else {
            None
        };
    }
    match up {
        "INDEX" if i > 0 && matches!(word_upper(&tokens[i - 1]), Some("CREATE" | "ALTER" | "DROP")) => {
            Some("INDEX")
        }
        "VIEW" if i > 0 && matches!(word_upper(&tokens[i - 1]), Some("CREATE" | "ALTER" | "DROP")) => {
            Some("VIEW")
        }
        "DATABASE"
            if i > 0 && matches!(word_upper(&tokens[i - 1]), Some("CREATE" | "ALTER" | "DROP")) =>
        {
            Some("DATABASE")
        }
        _ => None,
    }
}

/// Checks if tokens starting at `i` form a compound top-level clause keyword.
/// Returns `(consumed_token_count, is_list_clause, is_cond_clause)`.
#[inline]
fn match_clause(tokens: &[Token<'_>], i: usize) -> Option<(usize, bool, bool)> {
    if i > 0 && (tokens[i - 1].kind == TokKind::Dot || word_upper(&tokens[i - 1]) == Some("AS")) {
        return None;
    }
    let w0 = word_upper(tokens.get(i)?)?;
    let w1 = tokens.get(i + 1).and_then(word_upper);
    let w2 = tokens.get(i + 2).and_then(word_upper);

    if matches!((w0, w1, w2), ("LEFT" | "RIGHT" | "FULL", Some("OUTER"), Some("JOIN"))) {
        return Some((3, false, false));
    }
    match (w0, w1) {
        ("LEFT" | "RIGHT" | "INNER" | "FULL" | "CROSS" | "NATURAL", Some("JOIN")) => {
            return Some((2, false, false));
        }
        ("GROUP" | "ORDER", Some("BY")) => return Some((2, false, false)),
        ("UNION", Some("ALL")) => return Some((2, false, false)),
        ("INSERT", Some("INTO")) => return Some((2, false, false)),
        ("DELETE", Some("FROM")) => return Some((2, false, false)),
        ("CREATE" | "ALTER" | "DROP", Some("TABLE")) => return Some((2, false, false)),
        _ => {}
    }
    match w0 {
        "SELECT" => Some((1, true, false)),
        "SET" => Some((1, true, false)),
        "WHERE" | "HAVING" | "ON" => Some((1, false, true)),
        "FROM" | "JOIN" | "LIMIT" | "OFFSET" | "UNION" | "INTERSECT" | "EXCEPT" | "VALUES"
        | "UPDATE" | "RETURNING" | "WITH" | "USING" => Some((1, false, false)),
        _ => None,
    }
}

#[inline(always)]
fn push_checked(out: &mut String, s: &str) -> bool {
    if s.len() > MAX_OUTPUT.saturating_sub(out.len()) {
        return false;
    }
    out.push_str(s);
    true
}

#[inline(always)]
fn push_indent(out: &mut String, depth: usize) -> bool {
    let mut n = depth.saturating_mul(INDENT_SPACES);
    if n > MAX_OUTPUT.saturating_sub(out.len()) {
        return false;
    }
    while n > 0 {
        let chunk = n.min(SPACES_TABLE.len());
        out.push_str(&SPACES_TABLE[..chunk]);
        n -= chunk;
    }
    true
}

#[inline(always)]
fn push_newline_indent(out: &mut String, depth: usize) -> bool {
    while out.ends_with(' ') {
        out.pop();
    }
    let spaces = depth.saturating_mul(INDENT_SPACES);
    if !out.is_empty() && !out.ends_with('\n') {
        if spaces <= 128 {
            let total = 1 + spaces;
            if total > MAX_OUTPUT.saturating_sub(out.len()) {
                return false;
            }
            out.push_str(&LF_INDENT_TABLE[..total]);
            return true;
        }
        if !push_checked(out, "\n") {
            return false;
        }
    }
    push_indent(out, depth)
}

#[inline]
fn needs_space_between(prev: Option<&Token<'_>>, cur: &Token<'_>) -> bool {
    let Some(p) = prev else { return false };
    match (p.kind, cur.kind) {
        (TokKind::LParen, _) | (_, TokKind::RParen) => false,
        (_, TokKind::Comma) | (_, TokKind::Semicolon) => false,
        (TokKind::Dot, _) | (_, TokKind::Dot) => false,
        (TokKind::Word, TokKind::LParen) => {
            matches!(
                word_upper(p),
                Some(
                    "AND" | "OR" | "NOT" | "IN" | "EXISTS" | "ON" | "AS" | "FROM" | "WHERE"
                        | "SELECT" | "VALUES" | "SET" | "USING" | "WHEN" | "THEN" | "ELSE"
                        | "CASE" | "LIKE" | "ILIKE" | "WITH" | "OVER"
                )
            )
        }
        (TokKind::LineComment, _) => false,
        _ => true,
    }
}

fn format_pretty(tokens: &[Token<'_>], cap_hint: usize) -> Result<String, ()> {
    #[derive(Clone, Copy)]
    struct ParenFrame {
        is_subquery: bool,
        base_indent: usize,
    }

    let mut out = String::with_capacity((cap_hint + (cap_hint >> 2) + 32).min(MAX_OUTPUT));
    let mut paren_stack: Vec<ParenFrame> = Vec::new();
    let mut query_indent: usize = 0;
    let mut in_list_clause = false;
    let mut in_cond_clause = false;
    let mut between_pending_and = false;
    let mut prev: Option<&Token<'_>> = None;
    let mut at_line_start = true;
    let mut i = 0usize;

    let emit_tok = |out: &mut String, idx: usize| -> Result<(), ()> {
        let s = should_uppercase_token(tokens, idx).unwrap_or(tokens[idx].text);
        if push_checked(out, s) {
            Ok(())
        } else {
            Err(())
        }
    };

    while i < tokens.len() {
        let tok = &tokens[i];
        let in_expr_paren = paren_stack.last().is_some_and(|f| !f.is_subquery);

        if tok.kind == TokKind::Semicolon {
            if !push_checked(&mut out, ";") {
                return Err(());
            }
            paren_stack.clear();
            query_indent = 0;
            in_list_clause = false;
            in_cond_clause = false;
            between_pending_and = false;
            prev = Some(tok);
            i += 1;
            if i < tokens.len() {
                if tokens[i].kind != TokKind::LineComment {
                    if !push_checked(&mut out, "\n\n") {
                        return Err(());
                    }
                    at_line_start = true;
                } else {
                    at_line_start = false;
                }
            }
            continue;
        }

        if tok.kind == TokKind::LineComment {
            if !at_line_start && !push_checked(&mut out, " ") {
                return Err(());
            }
            emit_tok(&mut out, i)?;
            if i + 1 < tokens.len() {
                if !push_newline_indent(
                    &mut out,
                    query_indent + usize::from(in_list_clause || in_cond_clause),
                ) {
                    return Err(());
                }
                at_line_start = true;
            } else {
                at_line_start = false;
            }
            prev = Some(tok);
            i += 1;
            continue;
        }

        if tok.kind == TokKind::BlockComment {
            if !at_line_start && needs_space_between(prev, tok) && !push_checked(&mut out, " ") {
                return Err(());
            }
            emit_tok(&mut out, i)?;
            at_line_start = false;
            prev = Some(tok);
            i += 1;
            continue;
        }

        if tok.kind == TokKind::LParen {
            let is_subquery = tokens
                .get(i + 1)
                .and_then(word_upper)
                .is_some_and(|w| matches!(w, "SELECT" | "WITH"));
            if !at_line_start && needs_space_between(prev, tok) && !push_checked(&mut out, " ") {
                return Err(());
            }
            if !push_checked(&mut out, "(") {
                return Err(());
            }
            paren_stack.push(ParenFrame {
                is_subquery,
                base_indent: query_indent,
            });
            if is_subquery {
                query_indent += 1;
                if !push_newline_indent(&mut out, query_indent) {
                    return Err(());
                }
                at_line_start = true;
                in_list_clause = false;
                in_cond_clause = false;
                between_pending_and = false;
            } else {
                at_line_start = false;
            }
            prev = Some(tok);
            i += 1;
            continue;
        }

        if tok.kind == TokKind::RParen {
            if let Some(frame) = paren_stack.pop() {
                if frame.is_subquery {
                    query_indent = frame.base_indent;
                    if !push_newline_indent(&mut out, query_indent) {
                        return Err(());
                    }
                    in_list_clause = false;
                    in_cond_clause = false;
                    between_pending_and = false;
                }
            }
            if !push_checked(&mut out, ")") {
                return Err(());
            }
            at_line_start = false;
            prev = Some(tok);
            i += 1;
            continue;
        }

        if !in_expr_paren {
            if let Some((span, list_clause, cond_clause)) = match_clause(tokens, i) {
                if !out.is_empty() && !at_line_start && !push_newline_indent(&mut out, query_indent)
                {
                    return Err(());
                }
                for k in 0..span {
                    if k > 0 && !push_checked(&mut out, " ") {
                        return Err(());
                    }
                    emit_tok(&mut out, i + k)?;
                }
                in_list_clause = list_clause;
                in_cond_clause = cond_clause;
                between_pending_and = false;
                at_line_start = false;
                prev = Some(&tokens[i + span - 1]);
                i += span;
                continue;
            }
        }

        if tok.kind == TokKind::Comma {
            if !push_checked(&mut out, ",") {
                return Err(());
            }
            if !in_expr_paren && in_list_clause {
                if !push_newline_indent(&mut out, query_indent + 1) {
                    return Err(());
                }
                at_line_start = true;
            } else {
                at_line_start = false;
            }
            prev = Some(tok);
            i += 1;
            continue;
        }

        if !in_expr_paren && in_cond_clause {
            if let Some(w) = word_upper(tok) {
                if w == "BETWEEN" {
                    between_pending_and = true;
                } else if (w == "AND" || w == "OR") && !(w == "AND" && between_pending_and) {
                    if !push_newline_indent(&mut out, query_indent + 1) {
                        return Err(());
                    }
                    emit_tok(&mut out, i)?;
                    at_line_start = false;
                    prev = Some(tok);
                    i += 1;
                    continue;
                } else if w == "AND" && between_pending_and {
                    between_pending_and = false;
                }
            }
        }

        if !at_line_start && needs_space_between(prev, tok) && !push_checked(&mut out, " ") {
            return Err(());
        }
        emit_tok(&mut out, i)?;
        at_line_start = false;
        prev = Some(tok);
        i += 1;
    }

    Ok(out)
}

fn format_compact(tokens: &[Token<'_>], cap_hint: usize) -> Result<String, ()> {
    let mut out = String::with_capacity(cap_hint.min(MAX_OUTPUT));
    let mut prev: Option<&Token<'_>> = None;
    let mut at_line_start = true;

    for (idx, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::LineComment {
            if !at_line_start && !push_checked(&mut out, " ") {
                return Err(());
            }
            if !push_checked(&mut out, tok.text) {
                return Err(());
            }
            if idx + 1 < tokens.len() {
                if !push_checked(&mut out, "\n") {
                    return Err(());
                }
                at_line_start = true;
            } else {
                at_line_start = false;
            }
            prev = Some(tok);
            continue;
        }
        if !at_line_start && needs_space_between(prev, tok) && !push_checked(&mut out, " ") {
            return Err(());
        }
        if !push_checked(&mut out, tok.text) {
            return Err(());
        }
        at_line_start = false;
        prev = Some(tok);
    }

    Ok(out)
}

pub fn process_sql(input: &str, op: SqlOp) -> SqlOutcome {
    let tokens = tokenize(input);
    if tokens.is_empty() {
        return SqlOutcome::Empty;
    }
    let res = match op {
        SqlOp::Pretty => format_pretty(&tokens, input.len()),
        SqlOp::Compact => format_compact(&tokens, input.len()),
    };
    match res {
        Err(()) => SqlOutcome::OutputTooLarge,
        Ok(formatted) if formatted == input => SqlOutcome::AlreadyFormatted,
        Ok(formatted) => SqlOutcome::Formatted(formatted),
    }
}
