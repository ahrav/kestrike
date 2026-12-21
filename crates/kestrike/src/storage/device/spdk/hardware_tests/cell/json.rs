//! The reader accepts one UTF-8 JSON value with at most eight levels of array or object nesting.

use std::collections::HashSet;

const DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Integer(u64),
    Decimal(String),
    Text(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// `parse` accepts one UTF-8 JSON value with optional surrounding JSON whitespace. It returns `Err` for invalid UTF-8, trailing non-whitespace bytes, or more than eight levels of array or object nesting.
pub(crate) fn parse(bytes: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("byte {}: invalid UTF-8", error.valid_up_to()))?;
    let mut reader = Reader { text, at: 0 };
    let value = reader.value(0)?;
    reader.space();
    if reader.at < text.len() {
        return Err(reader.fault("bytes behind the value"));
    }
    Ok(value)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn fault(&self, what: &str) -> String {
        format!("byte {}: {what}", self.at)
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn unexpected(&self) -> String {
        match self.peek() {
            Some(found) => self.fault(&format!("unexpected byte 0x{found:02x}")),
            None => self.fault("the input ends before a whole value"),
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek() != Some(byte) {
            return Err(self.unexpected());
        }
        self.at += 1;
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        self.space();
        match self.peek() {
            Some(b'{' | b'[') if depth == DEPTH => Err(self.fault("nesting deeper than 8")),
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

    fn word(&mut self, word: &str, value: Value) -> Result<Value, String> {
        for &byte in word.as_bytes() {
            self.expect(byte)?;
        }
        Ok(value)
    }

    fn items<T>(
        &mut self,
        close: u8,
        mut item: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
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

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        let mut keys: HashSet<String> = HashSet::new();
        let members = self.items(b'}', |reader| {
            reader.space();
            let start = reader.at;
            if reader.peek() != Some(b'"') {
                return Err(reader.unexpected());
            }
            let key = reader.string()?;
            if !keys.insert(key.clone()) {
                reader.at = start;
                return Err(reader.fault(&format!("the key {key:?} repeats")));
            }
            reader.space();
            reader.expect(b':')?;
            Ok((key, reader.value(depth)?))
        })?;
        Ok(Value::Object(members))
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.items(b']', |reader| reader.value(depth))
            .map(Value::Array)
    }

    fn digits(&mut self) -> Result<usize, String> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        match self.at - start {
            0 => Err(self.fault("malformed number")),
            count => Ok(count),
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.at;
        self.at += usize::from(self.peek() == Some(b'-'));
        let leading_zero = self.peek() == Some(b'0');
        if self.digits()? > 1 && leading_zero {
            self.at = start;
            return Err(self.fault("malformed number"));
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            self.at += usize::from(matches!(self.peek(), Some(b'+' | b'-')));
            self.digits()?;
        }
        let token = &self.text[start..self.at];
        if !token.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(Value::Decimal(token.to_owned()));
        }
        token.parse().map(Value::Integer).map_err(|_| {
            self.at = start;
            self.fault("an integer above 2^64 - 1")
        })
    }

    fn string(&mut self) -> Result<String, String> {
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
                None => return Err(self.fault("the input ends before a whole value")),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err(self.fault("a control character inside a string")),
            }
        }
    }

    fn escape(&mut self) -> Result<char, String> {
        let refused = self.fault("invalid escape");
        self.at += 1;
        let Some(byte) = self.peek() else {
            return Err(self.fault("the input ends before a whole value"));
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

    fn unit(&mut self) -> Option<u32> {
        let digits = self.text.get(self.at..self.at + 4)?;
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        self.at += 4;
        u32::from_str_radix(digits, 16).ok()
    }
}

/// A `Field` pairs a value with the path of keys and indexes that leads to it. Each `Err` of its methods starts with that path.
pub(crate) struct Field<'v> {
    value: &'v Value,
    path: String,
}

impl<'v> Field<'v> {
    pub(crate) fn root(value: &'v Value) -> Self {
        let path = String::new();
        Self { value, path }
    }

    pub(crate) fn value(&self) -> &'v Value {
        self.value
    }

    pub(crate) fn refuse(&self, what: &str) -> String {
        match self.path.is_empty() {
            true => what.to_owned(),
            false => format!("{}: {what}", self.path),
        }
    }

    fn child(&self, key: &str) -> String {
        match self.path.is_empty() {
            true => key.to_owned(),
            false => format!("{}.{key}", self.path),
        }
    }

    /// `members` returns the object's members in the order of `keys`. It returns `Err` for a value of another type, then for the first member whose key is outside `keys`, then for the first of `keys` the object lacks.
    pub(crate) fn members<const N: usize>(&self, keys: [&str; N]) -> Result<[Self; N], String> {
        self.members_with(keys, []).map(|(members, [])| members)
    }

    /// `members_with` returns required members in `keys` order and one `Option` per key in `optional` order.
    /// Absent optional keys yield `None`. `members_with` returns `Err` if `self.value` is not a `Value::Object`. For
    /// an object, the first key outside `keys` and `optional` takes precedence over the first missing key in `keys`
    /// order.
    pub(crate) fn members_with<const N: usize, const M: usize>(
        &self,
        keys: [&str; N],
        optional: [&str; M],
    ) -> Result<([Self; N], [Option<Self>; M]), String> {
        debug_assert!(optional.iter().all(|key| !keys.contains(key)));
        let Value::Object(members) = self.value else {
            return Err(self.refuse("is not an object"));
        };
        let plain = |key: &str| {
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        let known = |key: &str| keys.contains(&key) || optional.contains(&key);
        let unknown = (members.iter()).find(|(key, _)| !known(key));
        if let Some((key, _)) = unknown {
            let shown = match plain(key) {
                true => key.clone(),
                false => format!("{key:?}"),
            };
            return Err(format!("{}: the key is unknown", self.child(&shown)));
        }
        let member = |key: &str| members.iter().find(|(name, _)| name == key);
        if let Some(key) = keys.iter().find(|key| member(key).is_none()) {
            return Err(format!("{}: the key is missing", self.child(key)));
        }
        Ok((
            keys.map(|key| Self {
                value: member(key).map_or(&Value::Null, |(_, value)| value),
                path: self.child(key),
            }),
            optional.map(|key| {
                member(key).map(|(_, value)| Self {
                    value,
                    path: self.child(key),
                })
            }),
        ))
    }

    pub(crate) fn items(&self) -> Result<Vec<Self>, String> {
        let Value::Array(items) = self.value else {
            return Err(self.refuse("is not an array"));
        };
        let item = |(at, value)| Self {
            value,
            path: format!("{}[{at}]", self.path),
        };
        Ok(items.iter().enumerate().map(item).collect())
    }

    pub(crate) fn integer(&self, low: u64, high: u64) -> Result<u64, String> {
        match self.value {
            Value::Integer(value) if (low..=high).contains(value) => Ok(*value),
            _ => Err(self.refuse(&format!("is not an integer from {low} to {high}"))),
        }
    }

    pub(crate) fn text(&self) -> Result<&'v str, String> {
        match self.value {
            Value::Text(text) => Ok(text),
            _ => Err(self.refuse("is not a string")),
        }
    }

    pub(crate) fn boolean(&self) -> Result<bool, String> {
        match self.value {
            Value::Bool(value) => Ok(*value),
            _ => Err(self.refuse("is not a boolean")),
        }
    }
}
