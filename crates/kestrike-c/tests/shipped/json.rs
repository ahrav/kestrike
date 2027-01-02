//! The values of JSON that one of Cargo's messages is, read strictly: a
//! line that is no value of JSON is none.

/// A value of JSON as this module reads one of Cargo's messages: a string,
/// a list, a record of named members in their order, or another value, a
/// number, a truth value or `null`, which it keeps as the word written.
#[derive(Debug, PartialEq)]
pub enum Json {
    Text(String),
    List(Vec<Json>),
    Record(Vec<(String, Json)>),
    Word(String),
}

impl Json {
    /// The member `name` of a record, and nothing of another value or of a
    /// record that holds the name twice or not at all.
    pub fn member(&self, name: &str) -> Option<&Json> {
        let Json::Record(members) = self else {
            return None;
        };
        let mut named = members.iter().filter(|(member, _)| member == name);
        let (_, value) = named.next()?;
        named.next().is_none().then_some(value)
    }

    /// The text of a record's member `name` that is a string.
    pub fn text(&self, name: &str) -> Option<&str> {
        match self.member(name)? {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// The value of JSON that `line` is from its first byte to its last, and
/// nothing where it is none: a value that does not close, as a list cut
/// short of its `]`, a second value behind the first, a string that
/// [`decoded`] does not read, or a bare word that is neither `true`,
/// `false` or `null` nor a [`number`].
pub fn parsed(line: &str) -> Option<Json> {
    let (value, rest) = value(line)?;
    spaced(rest).is_empty().then_some(value)
}

/// `rest` behind the white space JSON allows between its tokens.
fn spaced(rest: &str) -> &str {
    rest.trim_start_matches([' ', '\t', '\n', '\r'])
}

/// Whether `word` is a number as JSON writes one: an optional `-`, a zero
/// or digits that open with none, and then, each optional, a point with
/// digits behind it and an exponent's letter with digits behind a sign.
fn number(word: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|digit| digit.is_ascii_digit());
    let (stated, power) = word.split_once(['e', 'E']).unwrap_or((word, "0"));
    let (whole, part) = stated.split_once('.').unwrap_or((stated, "0"));
    let whole = whole.strip_prefix('-').unwrap_or(whole);
    let plain = digits(whole) && (whole == "0" || !whole.starts_with('0'));
    plain && digits(part) && digits(power.strip_prefix(['+', '-']).unwrap_or(power))
}

/// The value of JSON at the head of `rest` and what stands behind it.
fn value(rest: &str) -> Option<(Json, &str)> {
    let rest = spaced(rest);
    if let Some(text) = rest.strip_prefix('"') {
        return decoded(text).map(|(text, rest)| (Json::Text(text), rest));
    }
    let (close, listed) = match rest.chars().next()? {
        '[' => (']', true),
        '{' => ('}', false),
        _ => {
            let end = rest.find([',', ']', '}', ' ', '\t', '\n', '\r']);
            let (word, rest) = rest.split_at(end.unwrap_or(rest.len()));
            let stated = ["true", "false", "null"].contains(&word) || number(word);
            return stated.then(|| (Json::Word(word.to_owned()), rest));
        }
    };
    let (mut items, mut members) = (Vec::new(), Vec::new());
    let whole = |items, members| match listed {
        true => Json::List(items),
        false => Json::Record(members),
    };
    let mut rest = spaced(&rest[1..]);
    if let Some(rest) = rest.strip_prefix(close) {
        return Some((whole(items, members), rest));
    }
    loop {
        if listed {
            let (item, behind) = value(rest)?;
            items.push(item);
            rest = spaced(behind);
        } else {
            let (name, behind) = decoded(rest.strip_prefix('"')?)?;
            let (member, behind) = value(spaced(behind).strip_prefix(':')?)?;
            members.push((name, member));
            rest = spaced(behind);
        }
        if let Some(rest) = rest.strip_prefix(close) {
            return Some((whole(items, members), rest));
        }
        rest = spaced(rest.strip_prefix(',')?);
    }
}

/// The number of the four hexadecimal digits at the head of `letters`,
/// which it passes; nothing where four such digits do not stand there.
fn unit(letters: &mut std::str::Chars) -> Option<u32> {
    let digits = letters.as_str().get(..4)?;
    let number = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    let number = number.then(|| u32::from_str_radix(digits, 16).ok())??;
    *letters = letters.as_str()[4..].chars();
    Some(number)
}

/// The text of the JSON string that `rest` continues behind its opening
/// quote, and what stands behind its closing quote. A `\u` names its
/// character by itself or, where it is the first half of a surrogate pair,
/// with the second half's `\u` directly behind it: such a pair is read as
/// the one character it names. Gives nothing where the string does not
/// close, holds an escape that JSON does not define, holds a control
/// character as itself, which JSON writes as an escape alone, or holds a
/// half of a pair with no other half beside it: the reader guesses no
/// character.
fn decoded(rest: &str) -> Option<(String, &str)> {
    let (mut text, mut letters) = (String::new(), rest.chars());
    loop {
        let letter = match letters.next()? {
            '"' => return Some((text, letters.as_str())),
            '\\' => match letters.next()? {
                'b' => '\u{8}',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'u' => match unit(&mut letters)? {
                    first @ 0xD800..0xDC00 => {
                        let paired = letters.next()? == '\\' && letters.next()? == 'u';
                        let second = paired.then(|| unit(&mut letters))??;
                        let second = (0xDC00..0xE000).contains(&second).then_some(second)?;
                        char::from_u32(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00))?
                    }
                    alone => char::from_u32(alone)?,
                },
                plain @ ('"' | '\\' | '/') => plain,
                _ => return None,
            },
            control if control < ' ' => return None,
            plain => plain,
        };
        text.push(letter);
    }
}
