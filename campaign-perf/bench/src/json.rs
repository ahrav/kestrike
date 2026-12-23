/// [`Reader::value`] refuses an array or an object nested deeper than `DEPTH` levels.
pub(crate) const DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// `members` requires an object with `N` entries and a match for every requested name. It returns
    /// the first match for each name in request order.
    pub(crate) fn members<const N: usize>(&self, names: [&str; N]) -> Result<[&Value; N], String> {
        let Value::Object(held) = self else {
            return Err("a value that is no object".to_owned());
        };
        let found: Vec<&Value> = names.iter().filter_map(|name| self.member(name)).collect();
        match <[&Value; N]>::try_from(found) {
            Ok(found) if held.len() == N => Ok(found),
            _ => Err(format!("an object whose members are not exactly {names:?}")),
        }
    }

    pub(crate) fn member(&self, name: &str) -> Option<&Value> {
        let Value::Object(held) = self else {
            return None;
        };
        (held.iter().find(|(known, _)| known == name)).map(|(_, value)| value)
    }

    /// `whole` accepts `Number` text matching `0` or `[1-9][0-9]*` in full when the value fits in `u64`.
    pub(crate) fn whole(&self) -> Option<u64> {
        let Value::Number(text) = self else {
            return None;
        };
        whole(text)
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn items(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }
}

pub(crate) fn whole(text: &str) -> Option<u64> {
    let canonical = text == "0" || (!text.starts_with('0') && !text.is_empty());
    (canonical && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// `parse` requires exactly one JSON value with optional surrounding JSON whitespace.
pub(crate) fn parse(text: &str) -> Result<Value, String> {
    let mut reader = Reader {
        bytes: text.as_bytes(),
        at: 0,
    };
    let value = reader.value(0)?;
    reader.space();
    if reader.at == reader.bytes.len() {
        Ok(value)
    } else {
        Err(reader.fault("a byte behind the value"))
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn fault(&self, what: &str) -> String {
        format!("byte {} of the JSON text: {what}", self.at)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn take(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str, value: Value) -> Result<Value, String> {
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        if rest.starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(self.fault("a word that is no JSON literal"))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        self.space();
        match self.peek() {
            Some(b'{' | b'[') if depth == DEPTH => Err(self.fault("a value nested past the limit")),
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => self.string().map(Value::Text),
            Some(b'n') => self.word("null", Value::Null),
            Some(b't') => self.word("true", Value::Bool(true)),
            Some(b'f') => self.word("false", Value::Bool(false)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.fault("a value of no JSON form")),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        self.at += 1;
        let mut members: Vec<(String, Value)> = Vec::new();
        self.space();
        if self.take(b'}') {
            return Ok(Value::Object(members));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err(self.fault("a member with no name"));
            }
            let name = self.string()?;
            if members.iter().any(|(known, _)| *known == name) {
                return Err(self.fault("a member name that stands twice"));
            }
            self.space();
            if !self.take(b':') {
                return Err(self.fault("a member name with no colon behind it"));
            }
            members.push((name, self.value(depth)?));
            self.space();
            if self.take(b'}') {
                return Ok(Value::Object(members));
            }
            if !self.take(b',') {
                return Err(self.fault("an object that is not closed"));
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.take(b']') {
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.space();
            if self.take(b']') {
                return Ok(Value::Array(items));
            }
            if !self.take(b',') {
                return Err(self.fault("an array that is not closed"));
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1;
        let begun = self.at;
        loop {
            match self.peek() {
                Some(b'"') => break,
                Some(b'\\') => return Err(self.fault("a string with an escape")),
                Some(byte) if byte < 0x20 => {
                    return Err(self.fault("a string with a control character"));
                }
                Some(_) => self.at += 1,
                None => return Err(self.fault("a string that is not closed")),
            }
        }
        let held = self.bytes.get(begun..self.at).unwrap_or_default();
        let text =
            std::str::from_utf8(held).map_err(|_| self.fault("a string that is not UTF-8"))?;
        self.at += 1;
        Ok(text.to_owned())
    }

    fn digits(&mut self) -> usize {
        let begun = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - begun
    }

    fn number(&mut self) -> Result<Value, String> {
        let begun = self.at;
        self.take(b'-');
        let leading_zero = self.peek() == Some(b'0');
        let whole = self.digits();
        let mut formed = whole > 0 && !(leading_zero && whole > 1);
        if self.take(b'.') {
            formed &= self.digits() > 0;
        }
        if self.take(b'e') || self.take(b'E') {
            let _ = self.take(b'+') || self.take(b'-');
            formed &= self.digits() > 0;
        }
        let held = self.bytes.get(begun..self.at).unwrap_or_default();
        match std::str::from_utf8(held) {
            Ok(text) if formed => Ok(Value::Number(text.to_owned())),
            _ => Err(self.fault("a number of no JSON form")),
        }
    }
}
