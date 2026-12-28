//! Reads the predicate of a `cfg` attribute into a [`Formula`] and evaluates a formula under the
//! caller's answer for each option. The NFC form of an identifier names its option, and a raw
//! identifier names the option of its word. Both functions take every input from their arguments.

use std::fmt;

use unicode_normalization::UnicodeNormalization;

use crate::python::{continues_identifier, starts_identifier};
use crate::text::{is_space, words};

/// The deepest nesting of parentheses that [`cfg_formula`] reads.
const CFG_DEPTH: isize = 64;

/// The words that rustc 1.99.0 refuses as an option's name in edition 2024: its keywords and
/// reserved words other than `true` and `false`.
const CFG_KEYWORDS: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "try", "type", "typeof", "unsafe",
    "unsized", "use", "virtual", "where", "while", "yield", "_",
];

/// The words that [`cfg_formula`] refuses behind `r#`.
const NEVER_RAW: &[&str] = &["Self", "crate", "self", "super", "_"];

/// A `cfg` predicate as [`cfg_formula`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formula(pub(super) Node);

/// A node of a [`Formula`]. `true` is the `All` of an empty list and `false` the `Any` of an
/// empty list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    /// An option by its word, with the value of a key-value pair, or `None` for a bare option.
    Is {
        word: String,
        value: Option<String>,
    },
}

/// Why [`cfg_formula`] refuses a predicate. Each variant holds the predicate's words joined by one
/// space, the text its sentence quotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The predicate is outside the grammar that [`cfg_formula`] reads.
    Unparsed(String),
    /// The running count of `(` tokens less `)` tokens passes 64 at some token.
    Depth(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unparsed(text) => write!(f, "cfg({text}) does not parse"),
            Self::Depth(text) => {
                write!(f, "cfg({text}) nests deeper than {CFG_DEPTH} parentheses")
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// Returns the formula of the `cfg` predicate `predicate`, the text between the attribute's
/// parentheses. A list of `all`, `any` or `not`, and the predicate itself, may end with one `,`;
/// a key-value pair's value is the string token behind `=` with each escape taken, so two
/// spellings of one value give one formula.
///
/// # Errors
///
/// [`Refusal::Depth`] where the running count of `(` tokens less `)` tokens passes 64, checked
/// ahead of the parse, and [`Refusal::Unparsed`] for every other predicate outside the grammar.
pub fn cfg_formula(predicate: &str) -> Result<Formula, Refusal> {
    let tokens = tokens(predicate);
    let text = || words(predicate).collect::<Vec<_>>().join(" ");
    let mut open = 0;
    let mut deepest = 0;
    for &token in &tokens {
        open += isize::from(token == "(") - isize::from(token == ")");
        deepest = deepest.max(open);
    }
    if deepest > CFG_DEPTH {
        return Err(Refusal::Depth(text()));
    }
    parse(&tokens, 0)
        .filter(|&(_, at)| matches!(tokens[at..], [] | [","]))
        .map(|(node, _)| Formula(node))
        .ok_or_else(|| Refusal::Unparsed(text()))
}

/// Returns whether `formula` holds where `held` answers for each option by its word and value.
///
/// # Errors
///
/// The first error that `held` returns.
pub fn cfg_truth<E>(
    formula: &Formula,
    mut held: impl FnMut(&str, Option<&str>) -> Result<bool, E>,
) -> Result<bool, E> {
    truth(&formula.0, &mut held)
}

/// Returns whether `formula` holds where `held` answers each option by its word and value with
/// `Some`, and with `None` for an option the caller holds no value for. An option with no value
/// leaves the formula undecided unless the rest decides it: a list of `all` with a part that
/// does not hold does not hold, a list of `any` with a part that holds holds, and every other
/// formula that reaches such an option is `None`.
pub fn cfg_weigh(
    formula: &Formula,
    mut held: impl FnMut(&str, Option<&str>) -> Option<bool>,
) -> Option<bool> {
    weigh(&formula.0, &mut held)
}

fn weigh<F>(node: &Node, held: &mut F) -> Option<bool>
where
    F: FnMut(&str, Option<&str>) -> Option<bool>,
{
    match node {
        Node::Is { word, value } => held(word, value.as_deref()),
        Node::Not(part) => weigh(part, held).map(|answer| !answer),
        Node::All(parts) => weigh_list(parts, false, held),
        Node::Any(parts) => weigh_list(parts, true, held),
    }
}

/// The answer of a list whose one part with the answer `decides` settles it, whatever its
/// other parts are: `false` for `all` and `true` for `any`.
fn weigh_list<F>(parts: &[Node], decides: bool, held: &mut F) -> Option<bool>
where
    F: FnMut(&str, Option<&str>) -> Option<bool>,
{
    let mut undecided = false;
    for part in parts {
        match weigh(part, held) {
            Some(answer) if answer == decides => return Some(decides),
            Some(_) => {}
            None => undecided = true,
        }
    }
    (!undecided).then_some(!decides)
}

fn truth<E, F>(node: &Node, held: &mut F) -> Result<bool, E>
where
    F: FnMut(&str, Option<&str>) -> Result<bool, E>,
{
    match node {
        Node::Is { word, value } => held(word, value.as_deref()),
        Node::Not(part) => Ok(!truth(part, held)?),
        Node::All(parts) => parts.iter().try_fold(true, |all, part| {
            let holds = truth(part, held)?;
            Ok(all && holds)
        }),
        Node::Any(parts) => parts.iter().try_fold(false, |any, part| {
            let holds = truth(part, held)?;
            Ok(any || holds)
        }),
    }
}

fn parse(tokens: &[&str], at: usize) -> Option<(Node, usize)> {
    let name = *tokens.get(at)?;
    if matches!(name, "all" | "any" | "not") && tokens.get(at + 1) == Some(&"(") {
        let mut parts = Vec::new();
        let mut at = at + 2;
        while *tokens.get(at)? != ")" {
            let (part, next) = parse(tokens, at)?;
            parts.push(part);
            at = next;
            match *tokens.get(at)? {
                "," => at += 1,
                ")" => {}
                _ => return None,
            }
        }
        let node = match name {
            "all" => Node::All(parts),
            "any" => Node::Any(parts),
            _ => {
                let [part] = <[Node; 1]>::try_from(parts).ok()?;
                Node::Not(Box::new(part))
            }
        };
        return Some((node, at + 1));
    }
    match name {
        "true" => return Some((Node::All(Vec::new()), at + 1)),
        "false" => return Some((Node::Any(Vec::new()), at + 1)),
        _ => {}
    }
    let named = name_of(name);
    let word = word_of(&named);
    let reserved = if name.starts_with("r#") {
        NEVER_RAW
    } else {
        CFG_KEYWORDS
    };
    if !is_identifier(word) || reserved.contains(&word) {
        return None;
    }
    let (value, next) = if tokens.get(at + 1) == Some(&"=") {
        (Some(cfg_value(tokens.get(at + 2)?)?), at + 3)
    } else {
        (None, at + 1)
    };
    let word = word.to_owned();
    Some((Node::Is { word, value }, next))
}

pub(super) fn name_of(written: &str) -> String {
    written.nfc().collect()
}

pub(super) fn word_of(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(starts_identifier) && chars.all(continues_identifier)
}

/// Splits `predicate` into tokens, which blanks separate. At any other character the token is the
/// first form that fits: a string, a raw string, a name, or that one character.
fn tokens(predicate: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(c) = predicate[at..].chars().next() {
        let width = c.len_utf8();
        if is_space(u32::from(c)) {
            at += width;
            continue;
        }
        let end = match c {
            '"' => string_end(predicate, at),
            'r' => raw_end(predicate, at),
            _ => None,
        }
        .or_else(|| name_end(predicate, at))
        .unwrap_or(at + width);
        tokens.push(&predicate[at..end]);
        at = end;
    }
    tokens
}

fn string_end(text: &str, at: usize) -> Option<usize> {
    let mut chars = text[at + 1..].char_indices();
    while let Some((offset, c)) = chars.next() {
        match c {
            '"' => return Some(at + 2 + offset),
            '\\' => {
                chars.next()?;
            }
            _ => {}
        }
    }
    None
}

/// Returns the end of the raw string that opens at `at`: `r`, k marks `#` and `"`, then the
/// shortest text that a `"` with k marks behind it ends.
fn raw_end(text: &str, at: usize) -> Option<usize> {
    let (marks, body) = raw_open(&text[at..])?;
    let open = text.len() - body.len();
    let close = format!("\"{marks}");
    body.find(&close).map(|offset| open + offset + close.len())
}

const RAW_MARKS: usize = 255;

fn raw_open(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('r')?;
    let marks = &rest[..rest.bytes().take_while(|&byte| byte == b'#').count()];
    if marks.len() > RAW_MARKS {
        return None;
    }
    Some((marks, rest[marks.len()..].strip_prefix('"')?))
}

fn name_end(text: &str, at: usize) -> Option<usize> {
    let from = if text[at..].starts_with("r#") {
        at + 2
    } else {
        at
    };
    let end = text[from..]
        .find(|c| !is_name_character(c))
        .map_or(text.len(), |offset| from + offset);
    (end > from).then_some(end)
}

fn is_name_character(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        !is_space(u32::from(c)) && !matches!(c, '\u{200e}' | '\u{200f}')
    }
}

/// Returns the value of the string token `token`: a raw string's text, or a string's text with
/// each escape taken. A `\r\n` of the token reads as a line feed.
pub(super) fn cfg_value(token: &str) -> Option<String> {
    let token = token.replace("\r\n", "\n");
    if let Some(text) = raw_text(&token) {
        return (!text.contains('\r')).then(|| text.to_owned());
    }
    let mut chars = token.strip_prefix('"')?.chars();
    chars.next_back()?;
    let mut value = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\r' => return None,
            '\\' => escape(&mut chars, &mut value)?,
            _ => value.push(c),
        }
    }
    Some(value)
}

fn raw_text(token: &str) -> Option<&str> {
    let (marks, body) = raw_open(token)?;
    body.strip_suffix(marks)?.strip_suffix('"')
}

/// Reads the escape behind a `\` from `chars` and appends the character it names to `value`; a
/// line continuation appends nothing.
fn escape(chars: &mut std::str::Chars<'_>, value: &mut String) -> Option<()> {
    let letter = chars.next()?;
    let rest = chars.as_str();
    match letter {
        'n' => value.push('\n'),
        'r' => value.push('\r'),
        't' => value.push('\t'),
        '0' => value.push('\0'),
        '\\' | '\'' | '"' => value.push(letter),
        'x' => {
            let &[b'0'..=b'7', low, ..] = rest.as_bytes() else {
                return None;
            };
            if !low.is_ascii_hexdigit() {
                return None;
            }
            value.push(char::from(u8::from_str_radix(&rest[..2], 16).ok()?));
            *chars = rest[2..].chars();
        }
        'u' => {
            let written = rest.strip_prefix('{')?;
            let length = written
                .find(|c: char| !(c.is_ascii_hexdigit() || c == '_'))
                .unwrap_or(written.len());
            let (point, after) = written.split_at(length);
            let after = after.strip_prefix('}')?;
            if !point.starts_with(|c: char| c.is_ascii_hexdigit()) {
                return None;
            }
            let digits: String = point.chars().filter(|&c| c != '_').collect();
            if digits.len() > 6 {
                return None;
            }
            value.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
            *chars = after.chars();
        }
        '\n' => *chars = rest.trim_start_matches([' ', '\t', '\r', '\n']).chars(),
        _ => return None,
    }
    Some(())
}
