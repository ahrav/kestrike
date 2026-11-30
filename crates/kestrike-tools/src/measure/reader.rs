//! The reader parses one JSON value per input. Faults include invalid UTF-8, a repeated key,
//! trailing non-whitespace bytes, a digits-only integer above 2^64 - 1, and nesting deeper than
//! [`DEPTH`]. A digits-only number reads as [`Value::Integer`]; every other number keeps its token.

use std::fmt;

/// The deepest nesting of objects and arrays the reader takes; the outermost one is at depth 1.
pub const DEPTH: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Integer(u64),
    /// A number token with a sign, a fraction or an exponent, as written.
    Decimal(String),
    Text(String),
    Array(Vec<Value>),
    /// Members in input order, each key once.
    Object(Vec<(String, Value)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaultKind {
    NotUtf8,
    /// The input ends inside a value, or holds no value.
    End,
    /// The byte violates JSON syntax at `Fault::at()`.
    Unexpected(u8),
    Number,
    /// A digits-only integer above 2^64 - 1.
    Range,
    /// An unknown escape, a malformed `\u` escape or a lone surrogate.
    Escape,
    /// A control character below U+0020 inside a string.
    Control,
    Depth,
    RepeatedKey(String),
    /// Non-whitespace bytes behind the value.
    Trailing,
}

/// A refused input: the fault and the byte offset at which the reader found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    at: usize,
    kind: FaultKind,
}

impl Fault {
    accessors!(copied { at: usize } borrowed { kind: FaultKind });
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}: ", self.at)?;
        match &self.kind {
            FaultKind::NotUtf8 => write!(f, "invalid UTF-8"),
            FaultKind::End => write!(f, "the input ends inside a value"),
            FaultKind::Unexpected(byte) => write!(f, "unexpected byte 0x{byte:02x}"),
            FaultKind::Number => write!(f, "malformed number"),
            FaultKind::Range => write!(f, "an integer above 2^64 - 1"),
            FaultKind::Escape => write!(f, "invalid escape"),
            FaultKind::Control => write!(f, "a control character inside a string"),
            FaultKind::Depth => write!(f, "nesting deeper than {DEPTH}"),
            FaultKind::RepeatedKey(key) => write!(f, "the key {key:?} repeats"),
            FaultKind::Trailing => write!(f, "bytes behind the value"),
        }
    }
}

impl std::error::Error for Fault {}

/// Reads `bytes` as one JSON value, with white space allowed around it.
pub fn parse(bytes: &[u8]) -> Result<Value, Fault> {
    let text = std::str::from_utf8(bytes).map_err(|error| Fault {
        at: error.valid_up_to(),
        kind: FaultKind::NotUtf8,
    })?;
    let mut reader = Reader { text, at: 0 };
    let value = reader.value(0)?;
    reader.space();
    if reader.at < text.len() {
        return Err(reader.fault(FaultKind::Trailing));
    }
    Ok(value)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn fault(&self, kind: FaultKind) -> Fault {
        Fault { at: self.at, kind }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn unexpected(&self) -> Fault {
        match self.peek() {
            Some(found) => self.fault(FaultKind::Unexpected(found)),
            None => self.fault(FaultKind::End),
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), Fault> {
        if self.peek() != Some(byte) {
            return Err(self.unexpected());
        }
        self.at += 1;
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value, Fault> {
        self.space();
        match self.peek() {
            Some(b'{' | b'[') if depth == DEPTH => Err(self.fault(FaultKind::Depth)),
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => self.string().map(Value::Text),
            Some(b't') => self.word("true", Value::Bool(true)),
            Some(b'f') => self.word("false", Value::Bool(false)),
            Some(b'n') => self.word("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.unexpected()),
        }
    }

    fn word(&mut self, word: &str, value: Value) -> Result<Value, Fault> {
        for &byte in word.as_bytes() {
            self.expect(byte)?;
        }
        Ok(value)
    }

    /// Reads the items of an object or an array up to `close`; `item` reads one item.
    fn items<T>(
        &mut self,
        close: u8,
        mut item: impl FnMut(&mut Self) -> Result<T, Fault>,
    ) -> Result<Vec<T>, Fault> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(close) {
            self.at += 1;
            return Ok(items);
        }
        loop {
            items.push(item(self)?);
            self.space();
            if self.peek() == Some(close) {
                self.at += 1;
                return Ok(items);
            }
            self.expect(b',')?;
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, Fault> {
        let mut keys: Vec<String> = Vec::new();
        let members = self.items(b'}', |reader| {
            reader.space();
            let start = reader.at;
            if reader.peek() != Some(b'"') {
                return Err(reader.unexpected());
            }
            let key = reader.string()?;
            if keys.contains(&key) {
                return Err(Fault {
                    at: start,
                    kind: FaultKind::RepeatedKey(key),
                });
            }
            keys.push(key.clone());
            reader.space();
            reader.expect(b':')?;
            Ok((key, reader.value(depth)?))
        })?;
        Ok(Value::Object(members))
    }

    fn array(&mut self, depth: usize) -> Result<Value, Fault> {
        self.items(b']', |reader| reader.value(depth))
            .map(Value::Array)
    }

    fn digits(&mut self) -> Result<usize, Fault> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        match self.at - start {
            0 => Err(self.fault(FaultKind::Number)),
            count => Ok(count),
        }
    }

    fn number(&mut self) -> Result<Value, Fault> {
        let start = self.at;
        let negative = self.peek() == Some(b'-');
        self.at += usize::from(negative);
        let leading_zero = self.peek() == Some(b'0');
        if self.digits()? > 1 && leading_zero {
            return Err(Fault {
                at: start,
                kind: FaultKind::Number,
            });
        }
        let mut plain = !negative;
        if self.peek() == Some(b'.') {
            self.at += 1;
            plain = false;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            plain = false;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        let token = &self.text[start..self.at];
        if !plain {
            return Ok(Value::Decimal(token.to_owned()));
        }
        token.parse().map(Value::Integer).map_err(|_| Fault {
            at: start,
            kind: FaultKind::Range,
        })
    }

    fn string(&mut self) -> Result<String, Fault> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let start = self.at;
            while matches!(self.peek(), Some(byte) if byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.at += 1;
            }
            out.push_str(&self.text[start..self.at]);
            match self.peek() {
                None => return Err(self.fault(FaultKind::End)),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err(self.fault(FaultKind::Control)),
            }
        }
    }

    fn escape(&mut self) -> Result<char, Fault> {
        let refused = Fault {
            at: self.at,
            kind: FaultKind::Escape,
        };
        self.at += 1;
        let Some(byte) = self.peek() else {
            return Err(self.fault(FaultKind::End));
        };
        self.at += 1;
        Ok(match byte {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let high = self.unit().ok_or(refused.clone())?;
                let code = match high {
                    0xd800..0xdc00 if self.text[self.at..].starts_with("\\u") => {
                        self.at += 2;
                        match self.unit() {
                            Some(low @ 0xdc00..0xe000) => {
                                0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
                            }
                            _ => return Err(refused),
                        }
                    }
                    code => code,
                };
                char::from_u32(code).ok_or(refused)?
            }
            _ => return Err(refused),
        })
    }

    /// Reads the four hexadecimal digits of one `\u` escape.
    fn unit(&mut self) -> Option<u32> {
        let digits = self.text.get(self.at..self.at + 4)?;
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        self.at += 4;
        u32::from_str_radix(digits, 16).ok()
    }
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
