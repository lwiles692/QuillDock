//! Lossless two-pass JSON formatter, minifier, and validator.
//! Preserves key order, duplicate keys, raw numbers, and string escapes.

const MAX_DEPTH: usize = 512;
const MAX_OUTPUT: usize = 16 * 1024 * 1024;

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
    out_len: usize,
    out: Option<String>,
    error: Option<JsonError>,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str, op: JsonOp, crlf: bool, out: Option<String>) -> Self {
        Self {
            src: input.as_bytes(),
            pos: 0,
            op,
            crlf,
            out_len: 0,
            out,
            error: None,
        }
    }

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

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    #[inline]
    fn take(&mut self, b: u8) -> bool {
        if self.peek() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn emit_slice(&mut self, start: usize, end: usize) -> bool {
        if self.op == JsonOp::Validate {
            return true;
        }
        let n = end - start;
        if n > MAX_OUTPUT.saturating_sub(self.out_len) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        if let Some(ref mut out) = self.out {
            // SAFETY: caller ensures start..end are valid UTF-8 token bounds from `&str`.
            let seg = unsafe { std::str::from_utf8_unchecked(&self.src[start..end]) };
            out.push_str(seg);
        }
        self.out_len += n;
        true
    }

    fn emit_spaces(&mut self, n: usize) -> bool {
        if self.op == JsonOp::Validate {
            return true;
        }
        if n > MAX_OUTPUT.saturating_sub(self.out_len) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        if let Some(ref mut out) = self.out {
            for _ in 0..n {
                out.push(' ');
            }
        }
        self.out_len += n;
        true
    }

    fn emit_newline(&mut self, depth: usize) -> bool {
        if self.op != JsonOp::Pretty {
            return true;
        }
        let nl = if self.crlf { "\r\n" } else { "\n" };
        if nl.len() > MAX_OUTPUT.saturating_sub(self.out_len) {
            return self.fail(JsonErrorKind::OutputTooLarge);
        }
        if let Some(ref mut out) = self.out {
            out.push_str(nl);
        }
        self.out_len += nl.len();
        self.emit_spaces(depth * 2)
    }

    fn punct(&mut self) -> bool {
        let s = self.pos;
        self.pos += 1;
        self.emit_slice(s, self.pos)
    }

    fn digits(&mut self) -> bool {
        if !matches!(self.peek(), Some(b'0'..=b'9')) {
            return self.fail(JsonErrorKind::ExpectedDigit);
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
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
        if !self.take(b'"') {
            return self.fail(JsonErrorKind::ExpectedStringKey);
        }
        while let Some(b) = self.peek() {
            if b == b'"' {
                self.pos += 1;
                return self.emit_slice(first, self.pos);
            }
            if b < 0x20 {
                return self.fail(JsonErrorKind::ControlCharInString);
            }
            if b != b'\\' {
                self.pos += 1;
                continue;
            }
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
        let object = self.peek() == Some(b'{');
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
                if !self.punct() || (self.op == JsonOp::Pretty && !self.emit_spaces(1)) {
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

    fn literal(&mut self, lit: &[u8], start: usize) -> bool {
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
    let mut pass1 = Parser::new(input, op, crlf, None);
    if !pass1.parse() {
        return JsonOutcome::Error(pass1.error.unwrap());
    }
    if op == JsonOp::Validate {
        return JsonOutcome::Valid;
    }
    let out = String::with_capacity(pass1.out_len);
    let mut pass2 = Parser::new(input, op, crlf, Some(out));
    if !pass2.parse() {
        return JsonOutcome::Error(pass2.error.unwrap());
    }
    let formatted = pass2.out.unwrap();
    if formatted == input {
        JsonOutcome::AlreadyFormatted
    } else {
        JsonOutcome::Formatted(formatted)
    }
}
