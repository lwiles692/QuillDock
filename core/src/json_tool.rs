//! Lossless single-pass JSON formatter, minifier, and validator.
//! Preserves key order, duplicate keys, raw numbers, and string escapes.

const MAX_DEPTH: usize = 512;
const MAX_OUTPUT: usize = 16 * 1024 * 1024;
const LF_INDENT_TABLE: &str = "\n                                                                                                                                ";
const CRLF_INDENT_TABLE: &str = "\r\n                                                                                                                                ";
const SPACES_TABLE: &str = "                                                                                                                                ";

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonOp {
    Pretty = 0,
    Compact = 1,
    Validate = 2,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonErrorKind {
    None = 0,
    OutputTooLarge = 1,
    ExpectedDigit = 2,
    LeadingZero = 3,
    ExpectedStringKey = 4,
    ControlCharInString = 5,
    InvalidUnicodeEscape = 6,
    InvalidEscape = 7,
    UnterminatedString = 8,
    MaxDepthExceeded = 9,
    ExpectedColon = 10,
    ExpectedCommaOrBrace = 11,
    ExpectedCommaOrBracket = 12,
    TrailingComma = 13,
    ExpectedValue = 14,
    InvalidLiteral = 15,
    TrailingContent = 16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonError {
    pub kind: JsonErrorKind,
    pub byte_offset: usize,
    /// 1-based line relative to input.
    pub line: usize,
    /// 1-based Unicode scalar column relative to input.
    pub column: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonOutcome {
    Formatted(String),
    AlreadyFormatted,
    Valid,
    Error(JsonError),
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    op: JsonOp,
    crlf: bool,
    out: String,
    error: Option<JsonError>,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str, op: JsonOp, crlf: bool) -> Self {
        let cap = match op {
            JsonOp::Validate => 0,
            JsonOp::Compact => input.len(),
            JsonOp::Pretty => (input.len() + (input.len() >> 2) + 32).min(MAX_OUTPUT),
        };
        Self {
            src: input.as_bytes(),
            pos: 0,
            op,
            crlf,
            out: String::with_capacity(cap),
            error: None,
        }
    }

    #[cold]
    fn fail(&mut self, kind: JsonErrorKind) -> bool {
        let mut line = 1usize;
        let mut col = 1usize;
        let prefix = std::str::from_utf8(&self.src[..self.pos]).unwrap_or("");
        let mut chars = prefix.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' || c == '\n' {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        self.error = Some(JsonError {
            kind,
            byte_offset: self.pos,
            line,
            column: col,
        });
        false
    }

    #[inline(always)]
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    #[inline(always)]
    fn take(&mut self, b: u8) -> bool {
        if self.peek() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    #[inline(always)]
    fn spaces(&mut self) {
        let src = self.src;
        let len = src.len();
        while self.pos < len && matches!(src[self.pos], b' ' | b'\t' | b'\r' | b'\n') {
            self.pos += 1;
        }
    }

    #[inline(always)]
    fn emit_slice(&mut self, start: usize, end: usize) -> bool {
        if self.op == JsonOp::Validate {
            return true;
        }
        let n = end - start;
        if n > MAX_OUTPUT.saturating_sub(self.out.len()) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        // SAFETY: caller ensures start..end are valid UTF-8 token bounds from `&str`.
        let seg = unsafe { std::str::from_utf8_unchecked(&self.src[start..end]) };
        self.out.push_str(seg);
        true
    }

    #[inline(always)]
    fn emit_byte(&mut self, ch: char) -> bool {
        if self.op == JsonOp::Validate {
            return true;
        }
        if 1 > MAX_OUTPUT.saturating_sub(self.out.len()) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        self.out.push(ch);
        true
    }

    #[inline(always)]
    fn emit_spaces(&mut self, mut n: usize) -> bool {
        if self.op == JsonOp::Validate || n == 0 {
            return true;
        }
        if n > MAX_OUTPUT.saturating_sub(self.out.len()) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        while n > 0 {
            let chunk = n.min(SPACES_TABLE.len());
            self.out.push_str(&SPACES_TABLE[..chunk]);
            n -= chunk;
        }
        true
    }

    #[inline(always)]
    fn emit_newline(&mut self, depth: usize) -> bool {
        if self.op != JsonOp::Pretty {
            return true;
        }
        let spaces = depth * 2;
        if !self.crlf && spaces <= 128 {
            let total = 1 + spaces;
            if total > MAX_OUTPUT.saturating_sub(self.out.len()) {
                return self.fail(JsonErrorKind::OutputTooLarge);
            }
            self.out.push_str(&LF_INDENT_TABLE[..total]);
            return true;
        }
        if self.crlf && spaces <= 128 {
            let total = 2 + spaces;
            if total > MAX_OUTPUT.saturating_sub(self.out.len()) {
                return self.fail(JsonErrorKind::OutputTooLarge);
            }
            self.out.push_str(&CRLF_INDENT_TABLE[..total]);
            return true;
        }
        let nl = if self.crlf { "\r\n" } else { "\n" };
        if nl.len() > MAX_OUTPUT.saturating_sub(self.out.len()) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        self.out.push_str(nl);
        self.emit_spaces(spaces)
    }

    #[inline(always)]
    fn punct(&mut self) -> bool {
        let b = self.src[self.pos] as char;
        self.pos += 1;
        self.emit_byte(b)
    }

    #[inline(always)]
    fn digits(&mut self) -> bool {
        let src = self.src;
        let len = src.len();
        if self.pos >= len || !src[self.pos].is_ascii_digit() {
            return self.fail(JsonErrorKind::ExpectedDigit);
        }
        self.pos += 1;
        while self.pos < len && src[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        true
    }

    fn number(&mut self) -> bool {
        self.take(b'-');
        if self.take(b'0') {
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                return self.fail(JsonErrorKind::LeadingZero);
            }
        } else if !self.digits() {
            return false;
        }
        if self.take(b'.') && !self.digits() {
            return false;
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') {
                self.take(b'-');
            }
            return self.digits();
        }
        true
    }

    fn string_token(&mut self) -> bool {
        let first = self.pos;
        let src = self.src;
        let len = src.len();
        if self.pos >= len || src[self.pos] != b'"' {
            return self.fail(JsonErrorKind::ExpectedStringKey);
        }
        self.pos += 1;
        while self.pos < len {
            // Auto-vectorizable tight scan over unescaped non-control string body bytes.
            while self.pos < len {
                let b = src[self.pos];
                if b >= 0x20 && b != b'"' && b != b'\\' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos >= len {
                break;
            }
            let b = src[self.pos];
            if b == b'"' {
                self.pos += 1;
                return self.emit_slice(first, self.pos);
            }
            if b < 0x20 {
                return self.fail(JsonErrorKind::ControlCharInString);
            }
            // Escape sequence (`b == b'\\'`)
            self.pos += 1;
            if self.take(b'u') {
                for _ in 0..4 {
                    match self.peek() {
                        Some(b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F') => self.pos += 1,
                        _ => return self.fail(JsonErrorKind::InvalidUnicodeEscape),
                    }
                }
            } else {
                match self.peek() {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => self.pos += 1,
                    _ => return self.fail(JsonErrorKind::InvalidEscape),
                }
            }
        }
        self.fail(JsonErrorKind::UnterminatedString)
    }

    fn container(&mut self, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            return self.fail(JsonErrorKind::MaxDepthExceeded);
        }
        let object = self.src[self.pos] == b'{';
        let close = if object { b'}' } else { b']' };
        if !self.punct() {
            return false;
        }
        self.spaces();
        if self.peek() == Some(close) {
            return self.punct();
        }
        loop {
            if !self.emit_newline(depth + 1) {
                return false;
            }
            if object {
                if !self.string_token() {
                    return false;
                }
                self.spaces();
                if self.peek() != Some(b':') {
                    return self.fail(JsonErrorKind::ExpectedColon);
                }
                self.pos += 1;
                if self.op == JsonOp::Pretty {
                    if 2 > MAX_OUTPUT.saturating_sub(self.out.len()) {
                        return self.fail(JsonErrorKind::OutputTooLarge);
                    }
                    self.out.push_str(": ");
                } else if self.op == JsonOp::Compact && !self.emit_byte(':') {
                    return false;
                }
                self.spaces();
            }
            if !self.value(depth + 1) {
                return false;
            }
            self.spaces();
            if self.peek() == Some(close) {
                return self.emit_newline(depth) && self.punct();
            }
            if self.peek() != Some(b',') {
                return self.fail(if object {
                    JsonErrorKind::ExpectedCommaOrBrace
                } else {
                    JsonErrorKind::ExpectedCommaOrBracket
                });
            }
            if !self.punct() {
                return false;
            }
            self.spaces();
            if self.peek() == Some(close) {
                return self.fail(JsonErrorKind::TrailingComma);
            }
        }
    }

    fn value(&mut self, depth: usize) -> bool {
        let start = self.pos;
        match self.peek() {
            Some(b'{' | b'[') => self.container(depth),
            Some(b'"') => self.string_token(),
            Some(b'-' | b'0'..=b'9') => {
                if !self.number() {
                    return false;
                }
                self.emit_slice(start, self.pos)
            }
            Some(b'n') => self.literal(b"null", start),
            Some(b't') => self.literal(b"true", start),
            Some(b'f') => self.literal(b"false", start),
            _ => self.fail(JsonErrorKind::ExpectedValue),
        }
    }

    #[inline(always)]
    fn literal(&mut self, lit: &[u8], start: usize) -> bool {
        if self.src[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            return self.emit_slice(start, self.pos);
        }
        for &b in lit {
            if !self.take(b) {
                return self.fail(JsonErrorKind::InvalidLiteral);
            }
        }
        self.emit_slice(start, self.pos)
    }

    fn parse(&mut self) -> bool {
        self.spaces();
        if !self.value(0) {
            return false;
        }
        self.spaces();
        if self.pos != self.src.len() {
            return self.fail(JsonErrorKind::TrailingContent);
        }
        true
    }
}

pub fn process_json(input: &str, op: JsonOp, crlf: bool) -> JsonOutcome {
    let mut parser = Parser::new(input, op, crlf);
    if !parser.parse() {
        return JsonOutcome::Error(parser.error.unwrap());
    }
    if op == JsonOp::Validate {
        return JsonOutcome::Valid;
    }
    if parser.out == input {
        JsonOutcome::AlreadyFormatted
    } else {
        JsonOutcome::Formatted(parser.out)
    }
}
