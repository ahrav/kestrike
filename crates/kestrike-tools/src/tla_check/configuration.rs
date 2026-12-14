//! The TLC runner reads a configuration and generates each case's configuration from a base file.
//! [`uncommented`] keeps every line feed and code-point offset, so a word cut from its text keeps the
//! line, counted by line feeds, and the column it has in the configuration.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{NoExpand, Regex};

use super::{Case, Error};
use crate::classes::{self, SPACE};
use crate::fixtures;
use crate::json::Value;
use crate::paths;
use crate::python;
use crate::text::{self, Text};

/// The keywords of TLC's configuration grammar; each starts a statement and ends the one before it. They
/// stand in ascending byte order because [`statements`] finds a word among them by binary search.
pub const CONFIG_KEYWORDS: [&str; 22] = [
    "ACTION_CONSTRAINT",
    "ACTION_CONSTRAINTS",
    "ALIAS",
    "CHECK_DEADLOCK",
    "CONSTANT",
    "CONSTANTS",
    "CONSTRAINT",
    "CONSTRAINTS",
    "INIT",
    "INVARIANT",
    "INVARIANTS",
    "NEXT",
    "POSTCONDITION",
    "POSTCONDITIONS",
    "PROPERTIES",
    "PROPERTY",
    "SPECIFICATION",
    "SYMMETRY",
    "VIEW",
    "_PERIODIC",
    "_POSSIBLE",
    "_RL_REWARD",
];

/// The invariant and property keywords whose operands [`checked`] collects, each with the member of
/// [`Checked`] that holds them; [`unchecked`] keeps every other statement.
pub const CHECKED: [(&str, &str); 4] = [
    ("INVARIANT", "invariants"),
    ("INVARIANTS", "invariants"),
    ("PROPERTY", "properties"),
    ("PROPERTIES", "properties"),
];

/// The constraint, view and deadlock-override keywords that [`configuration`] refuses in every generated
/// configuration. A `SYMMETRY` statement in the result requires `case.symmetry`. The [`PRUNING`] keywords
/// stand in ascending byte order, the order in which the refusal lists those it finds.
pub const PRUNING: [&str; 6] = [
    "ACTION_CONSTRAINT",
    "ACTION_CONSTRAINTS",
    "CHECK_DEADLOCK",
    "CONSTRAINT",
    "CONSTRAINTS",
    "VIEW",
];

/// A statement's keyword with the words behind it up to the next keyword.
pub type Statement = (String, Vec<String>);

/// The operands of a configuration's invariant and property statements, each list in the configuration's
/// order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub invariants: Vec<String>,
    pub properties: Vec<String>,
}

static SYMMETRY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"(?m)^SYMMETRY .*\n"));

/// `(?s)` lets `.*` take every line to the text's end.
static INVARIANTS: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"(?s)INVARIANTS{SPACE}+.*")));

fn refused(sentence: String) -> Error {
    Error::Refused(Text::from(sentence))
}

/// `uncommented` returns `text` with each TLA+ comment, `\*` to its line's end and a nested `(* *)`,
/// blanked to one space for each code point and each line feed kept. A string literal stays whole with the
/// comment openers inside it, and a `"` inside a comment is comment text. A string or a block comment that
/// the text's end leaves open runs to that end, a `*)` outside a comment stays as text, and `(*)` opens a
/// block comment whose `*` belongs to the opener.
pub fn uncommented(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut depth, mut at) = (0_usize, 0);
    while at < text.len() {
        let rest = &text[at..];
        if depth > 0 {
            let found = nesting(rest);
            let end = found.map_or(text.len(), |(offset, _)| at + offset + 2);
            blank(&text[at..end], &mut out);
            match found {
                Some((_, true)) => depth += 1,
                Some((_, false)) => depth -= 1,
                None => {}
            }
            at = end;
            continue;
        }
        let Some(start) = opener(rest) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let opened = &rest[start..];
        if opened.starts_with("(*") {
            out.push_str("  ");
            depth = 1;
            at += start + 2;
        } else if opened.starts_with('"') {
            let length = literal(opened).unwrap_or(opened.len());
            out.push_str(&opened[..length]);
            at += start + length;
        } else {
            let length = opened.find('\n').unwrap_or(opened.len());
            blank(&opened[..length], &mut out);
            at += start + length;
        }
    }
    out
}

fn blank(chunk: &str, out: &mut String) {
    out.extend(chunk.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
}

fn nesting(text: &str) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    bytes
        .windows(2)
        .position(|pair| pair == b"(*" || pair == b"*)")
        .map(|at| (at, bytes[at] == b'('))
}

fn opener(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    (0..bytes.len()).find(|&at| {
        bytes[at] == b'"' || bytes[at..].starts_with(b"(*") || bytes[at..].starts_with(b"\\*")
    })
}

/// Given an opening `"`, `literal` returns the byte length of the string literal when a closing quote
/// ends it. A backslash escapes the next code point.
fn literal(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some(at + 1),
            '\\' => {
                chars.next();
            }
            _ => {}
        }
    }
    None
}

fn run(text: &str, member: impl Fn(char) -> bool) -> usize {
    text.find(|c: char| !member(c)).unwrap_or(text.len())
}

fn is_space(c: char) -> bool {
    text::is_space(u32::from(c))
}

/// `words` cuts the words of `uncommented(config)` from the left, each the longest of: a run of white
/// space, which it drops; a string literal that closes, with its backslash escapes; `<-`; a run of word
/// characters; or one other code point. White space and word characters are the members of `\s` and `\w`
/// in a `str` pattern of Python 3.9.
///
/// # Errors
///
/// [`Error::Refused`] for an unterminated string. The sentence holds up to 20 code points of the blanked
/// text, starting at the opening `"`, in `repr` format.
pub fn words(config: &str) -> Result<Vec<String>, Error> {
    let text = uncommented(config);
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        let rest = &text[at..];
        let length = if is_space(first) {
            run(rest, is_space)
        } else if first == '"' {
            match literal(rest) {
                Some(length) => length,
                None => {
                    return Err(refused(format!(
                        "configuration text {} opens a string it does not close",
                        Text::from(rest.chars().take(20).collect::<String>()).repr()
                    )));
                }
            }
        } else if rest.starts_with("<-") {
            2
        } else if python::is_word(first) {
            run(rest, python::is_word)
        } else {
            first.len_utf8()
        };
        if !is_space(first) {
            found.push(rest[..length].to_owned());
        }
        at += length;
    }
    Ok(found)
}

/// `statements` returns the statements of `config` in order: a word of [`CONFIG_KEYWORDS`] starts one,
/// and every other word joins the last one. A string literal forms one word, including any keyword inside
/// the quotes.
///
/// # Errors
///
/// [`Error::Refused`] for a refusal of [`words`], for a keyword right behind `=` or `<-`, and for a word
/// ahead of every keyword.
pub fn statements(config: &str) -> Result<Vec<Statement>, Error> {
    let mut found: Vec<Statement> = Vec::new();
    let mut binding: Option<&'static str> = None;
    for word in words(config)? {
        let keyword = CONFIG_KEYWORDS.binary_search(&word.as_str()).is_ok();
        if keyword && let Some(previous) = binding {
            return Err(refused(format!(
                "configuration keyword {word} stands where {previous} needs a value"
            )));
        }
        binding = match word.as_str() {
            "=" => Some("="),
            "<-" => Some("<-"),
            _ => None,
        };
        if keyword {
            found.push((word, Vec::new()));
        } else if let Some((_, operands)) = found.last_mut() {
            operands.push(word);
        } else {
            return Err(refused(format!(
                "configuration text {} precedes every keyword",
                Text::from(word.as_str()).repr()
            )));
        }
    }
    Ok(found)
}

/// The operands of the invariant and property statements of `config`, each list in the configuration's
/// order.
///
/// # Errors
///
/// Each refusal of [`statements`].
pub fn checked(config: &str) -> Result<Checked, Error> {
    let mut found = Checked::default();
    for (keyword, operands) in statements(config)? {
        match CHECKED.iter().find(|&&(held, _)| held == keyword) {
            Some(&(_, "invariants")) => found.invariants.extend(operands),
            Some(&(_, "properties")) => found.properties.extend(operands),
            Some(&(_, member)) => {
                unreachable!("CHECKED names the member {member}, which Checked lacks")
            }
            None => {}
        }
    }
    Ok(found)
}

/// Every statement of `config` whose keyword is outside [`CHECKED`], in order.
///
/// # Errors
///
/// Each refusal of [`statements`].
pub fn unchecked(config: &str) -> Result<Vec<Statement>, Error> {
    let mut found = statements(config)?;
    found.retain(|(keyword, _)| CHECKED.iter().all(|&(held, _)| held != keyword));
    Ok(found)
}

/// `configuration` returns the transformed text of `source/<case.base>` after validating the resulting
/// statements. It takes a case that passed [`Case::checked`]. The base's path joins as pathlib joins it:
/// an absolute `case.base` replaces `source`, empty and `.` components drop out, `..` stays for the
/// kernel, exactly two leading slashes stay as `//`, and an empty path reads as `.`. `configuration`
/// decodes the file as strict UTF-8 and converts each `\r\n` or lone `\r` to a line feed.
///
/// Each setting, in order and on the text the one before it left, replaces the rest of the line that
/// opens with its name and `=` or `<-`; white space ahead of, between and behind them may cross lines.
/// When `case.symmetry` is false, `configuration` removes each LF-terminated line starting with
/// `SYMMETRY `, including its line feed. Each `SPECIFICATION Spec` becomes `SPECIFICATION <spec>`, and a
/// nonempty invariant replaces the text from the first `INVARIANTS` that white space follows to the end
/// with `INVARIANTS TypeOK`, the invariant unless it is `TypeOK`, and a line feed. Each of these steps
/// matches the raw text, comments included, so a match can fall inside a comment or a longer word, and a
/// text with no `INVARIANTS` that white space follows keeps its own list. `extra` goes last, joined to the
/// text with no separator.
///
/// # Errors
///
/// - [`Error::Os`] for a failed open, read or close of the base, and [`Error::Refused`] for a NUL in the
///   path or invalid UTF-8.
/// - [`Error::Refused`] for a setting
///   that has zero or multiple matches, `symmetry` with `liveness`, a refusal of [`statements`] on the
///   result, a statement of [`PRUNING`], a `SYMMETRY` statement without `symmetry`, and selectors other
///   than the one `SPECIFICATION <spec>`.
/// - [`Error::Pattern`] for a setting's name or a nonempty invariant outside `[A-Za-z_][A-Za-z0-9_]*`, at
///   its turn.
pub fn configuration(case: &Case, source: &Path) -> Result<String, Error> {
    from_text(case, read_under(source, &case.base)?)
}

pub(crate) fn configuration_from_text(case: &Case, base: String) -> Result<String, Error> {
    from_text(case, text::newlines(base))
}

fn from_text(case: &Case, mut text: String) -> Result<String, Error> {
    for (name, value) in &case.settings {
        plain(case, "setting's name", name)?;
        let found = bindings(&text, name);
        let [(value_at, close)] = found[..] else {
            return Err(refused(format!(
                "{}: expected one setting for {name}, got {}",
                case.name,
                found.len()
            )));
        };
        text.replace_range(value_at..close, value);
    }
    if !case.symmetry {
        text = SYMMETRY.replace_all(&text, NoExpand("")).into_owned();
    } else if case.liveness {
        return Err(refused(format!(
            "{}: a liveness check under symmetry can miss a violating cycle",
            case.name
        )));
    }
    text = text.replace(
        "SPECIFICATION Spec",
        &format!("SPECIFICATION {}", case.spec),
    );
    if let Some(invariant) = case.invariant.as_deref().filter(|held| !held.is_empty()) {
        plain(case, "invariant", invariant)?;
        let replacement = if invariant == "TypeOK" {
            "INVARIANTS TypeOK\n".to_owned()
        } else {
            format!("INVARIANTS TypeOK {invariant}\n")
        };
        text = INVARIANTS
            .replace(&text, NoExpand(&replacement))
            .into_owned();
    }
    text.push_str(&case.extra);
    let found = statements(&text).map_err(|error| match error {
        Error::Refused(sentence) => refused(format!(
            "{}: the configuration from {}: {sentence}",
            case.name, case.base
        )),
        other => other,
    })?;
    let keywords: BTreeSet<&str> = found.iter().map(|(keyword, _)| keyword.as_str()).collect();
    let pruning: Vec<&str> = PRUNING
        .into_iter()
        .filter(|keyword| keywords.contains(keyword))
        .collect();
    if !pruning.is_empty() {
        return Err(refused(format!(
            "{}: search pruning, a view or a deadlock override is not allowed: {}",
            case.name,
            listed(&pruning)
        )));
    }
    if keywords.contains("SYMMETRY") && !case.symmetry {
        return Err(refused(format!(
            "{}: the configuration holds a SYMMETRY statement the case does not declare",
            case.name
        )));
    }
    let selectors: Vec<String> = found
        .iter()
        .filter(|(keyword, _)| matches!(keyword.as_str(), "SPECIFICATION" | "INIT" | "NEXT"))
        .map(|(keyword, operands)| {
            std::iter::once(keyword)
                .chain(operands)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    if selectors != [format!("SPECIFICATION {}", case.spec)] {
        return Err(refused(format!(
            "{}: the configuration selects {}, not SPECIFICATION {} alone",
            case.name,
            listed(&selectors),
            case.spec
        )));
    }
    Ok(text)
}

/// `bindings` returns, in order, the value's start and the line's end of each binding of `name`: a match of
/// `(?m)^\s*<name>\s*(?:=|<-)\s*.*$` with Python 3.9's `\s`, each search starting behind the match before.
/// `bindings` consumes each white space run in full because `name`, `=` and `<` contain no white space, so a
/// failed start skips to the first line start behind its run.
fn bindings(text: &str, name: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    loop {
        let line = if at == 0 || text.as_bytes()[at - 1] == b'\n' {
            at
        } else {
            match text[at..].find('\n') {
                Some(feed) => at + feed + 1,
                None => return found,
            }
        };
        let named = line + run(&text[line..], is_space);
        let bound = text[named..].strip_prefix(name).and_then(|rest| {
            let operator = named + name.len() + run(rest, is_space);
            let after = &text[operator..];
            let operand = if after.starts_with('=') {
                operator + 1
            } else if after.starts_with("<-") {
                operator + 2
            } else {
                return None;
            };
            Some(operand + run(&text[operand..], is_space))
        });
        at = match bound {
            Some(value_at) => {
                let close = text[value_at..]
                    .find('\n')
                    .map_or(text.len(), |feed| value_at + feed);
                found.push((value_at, close));
                close
            }
            None => match text[named..].find('\n') {
                Some(feed) => named + feed + 1,
                None => return found,
            },
        };
    }
}

/// `read_under` reads `name` relative to `source` and converts `\r\n` and lone `\r` characters to line
/// feeds. An absolute `name` replaces `source`. The joined path drops empty and `.` components, keeps
/// `..`, keeps exactly two leading slashes as `//` and stands as `.` where no component is left. A read
/// that reports `WouldBlock` after bytes arrived ends there, and those bytes go on to the decoder.
///
/// # Errors
///
/// - [`Error::Os`] with the joined path where the open, the read or the close fails, a `WouldBlock`
///   with no bytes read included; a failed close outranks the read's error and the decoder's.
/// - [`Error::Refused`] for a path that holds a NUL byte and for bytes that are no UTF-8.
pub(super) fn read_under(source: &Path, name: &str) -> Result<String, Error> {
    read_closing(source, name, File::read_to_end, fixtures::close)
}

fn read_closing(
    source: &Path,
    name: &str,
    read: impl FnOnce(&mut File, &mut Vec<u8>) -> io::Result<usize>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<String, Error> {
    let path = joined(source, name);
    let shown = Text::from_os(path.as_os_str());
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(refused(format!(
            "the path {} holds a NUL byte",
            shown.repr()
        )));
    }
    let failed = |error| Error::Os {
        path: path.clone(),
        error,
    };
    let mut file = File::open(&path).map_err(failed)?;
    let mut bytes = Vec::new();
    let read = read(&mut file, &mut bytes);
    close(file).map_err(failed)?;
    if let Err(error) = read
        && (error.kind() != io::ErrorKind::WouldBlock || bytes.is_empty())
    {
        return Err(failed(error));
    }
    let decoded = String::from_utf8(bytes)
        .map_err(|error| refused(format!("{shown} is not UTF-8: {}", error.utf8_error())))?;
    Ok(text::newlines(decoded))
}

fn joined(source: &Path, name: &str) -> PathBuf {
    let whole = paths::join(source.as_os_str().as_bytes(), name.as_bytes());
    PathBuf::from(OsString::from_vec(paths::pure_bytes(&whole)))
}

/// `plain` admits the names of `[A-Za-z_][A-Za-z0-9_]*` and returns [`Error::Pattern`] for every other
/// name.
fn plain(case: &Case, kind: &str, name: &str) -> Result<(), Error> {
    let mut chars = name.chars();
    let first = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if first && chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Ok(());
    }
    Err(Error::Pattern(Text::from(format!(
        "{}: the {kind} {} is no name of the class [A-Za-z_][A-Za-z0-9_]*",
        case.name,
        Text::from(name).repr()
    ))))
}

fn listed<S: AsRef<str>>(items: &[S]) -> String {
    python::repr(&Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(item.as_ref())))
            .collect(),
    ))
}

#[cfg(test)]
#[path = "configuration_tests.rs"]
mod tests;
