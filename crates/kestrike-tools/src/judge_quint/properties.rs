//! Each passing `join` case resolves property names within its projection module in `joins.qnt`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::LazyLock;

use regex::Regex;

use super::read_bounded;
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::fixtures::close;
use crate::genmc::refusal::Error;
use crate::json::{Object, Value};
use crate::quint_check::forms::is_copy;
use crate::quint_check::{Command, DISPATCH, Expected, join};
use crate::text::{is_space, strip_str};

const SOURCE_BYTES: u64 = 8 << 20;

pub(super) fn read(top: &Path, admits: &dyn Fn(&str) -> bool, model: &str) -> Result<Value, Error> {
    let path = Path::new(model);
    let mut parts = path.components();
    if !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || path.extension().and_then(|part| part.to_str()) != Some("qnt")
    {
        return Err(Error::Value(format!(
            "{model:?} is no Quint model file name"
        )));
    }
    let source = top.join("quint");
    let invalid = |refusal: crate::quint_check::Refusal| Error::Value(refusal.to_string());
    let cases = DISPATCH.cases(&source).map_err(invalid)?;
    let (text, digest) = match read_text(&source, path) {
        Ok(pair) => pair,
        Err(error) => return Ok(unreadable(&source, path, &error)),
    };
    let stem = path
        .file_stem()
        .and_then(|part| part.to_str())
        .unwrap_or_default();
    let code = quint_code(&text);
    let mut found = BTreeSet::new();
    let mut copies = HashMap::from([(model.to_owned(), Some(text))]);
    for case in cases {
        let f = case.fields();
        if !admits(&f.name)
            || f.expected != Expected::Ok
            || !f.mutations.is_empty()
            || !matches!(f.command, Command::Tlc | Command::Simulate)
            || !(f.family == stem || (f.family == "join" && model == "joins.qnt"))
        {
            continue;
        }
        let Some(name) = f
            .invariant
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(f.temporal.as_deref())
        else {
            continue;
        };
        let inputs = DISPATCH.inputs(&case, &source).map_err(invalid)?;
        match unchanged(&inputs, &source, &mut copies) {
            Ok(true) => (),
            Ok(false) => continue,
            Err((name, error)) => return Ok(unreadable(&source, Path::new(name), &error)),
        }
        let projection;
        let scope = if f.family == "join" {
            let module = join::projection_module(&case).map_err(invalid)?;
            projection = join::module_text(&code, module).map_err(invalid)?;
            &projection
        } else {
            &code
        };
        let defined: HashSet<_> = QUINT_DEFINITION
            .captures_iter(scope)
            .filter_map(|found| found.get(1))
            .map(|found| found.as_str())
            .collect();
        found.extend(
            quint_reached(scope, &quint_code(&f.extra), name)
                .into_iter()
                .filter(|name| defined.contains(name.as_str())),
        );
    }
    let mut result = Object::new();
    result.insert(
        "properties",
        Value::Array(
            found
                .into_iter()
                .map(|name| Value::String(name.into()))
                .collect(),
        ),
    );
    result.insert("sha256", Value::String(digest.into()));
    Ok(Value::Object(result))
}

fn read_text(source: &Path, path: &Path) -> Result<(String, String), Error> {
    let raw = read_bounded(source, path, SOURCE_BYTES, close)?;
    let digest = raw.digest().to_owned();
    let text =
        String::from_utf8(raw.into_bytes()).map_err(|error| Error::Value(error.to_string()))?;
    Ok((text, digest))
}

fn unreadable(source: &Path, path: &Path, error: &Error) -> Value {
    let mut result = Object::new();
    let reason = format!("{} cannot be read: {error}", source.join(path).display());
    result.insert("unreadable", Value::String(reason.into()));
    Value::Object(result)
}

fn unchanged<'a>(
    inputs: &'a [(String, String)],
    source: &Path,
    copies: &mut HashMap<String, Option<String>>,
) -> Result<bool, (&'a str, Error)> {
    use std::collections::hash_map::Entry;
    for (name, text) in inputs {
        let held = match copies.entry(name.clone()) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(entry) => {
                let opened = match read_text(source, Path::new(name)) {
                    Ok((text, _)) => Some(text),
                    Err(Error::Os(error))
                        if name == "case.qnt" && error.kind() == std::io::ErrorKind::NotFound =>
                    {
                        None
                    }
                    Err(error) => return Err((name, error)),
                };
                entry.insert(opened)
            }
        };
        if held.as_ref().is_some_and(|file| !is_copy(text, file)) {
            return Ok(false);
        }
    }
    Ok(true)
}
static QUINT_LEXEME: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"(?s)"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?(?:\*/|\z)"#));

static QUINT_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^ {{2}}(?:pure )?(?:val|temporal) ({WORD}+)(?:{SPACE}*:[^=\n]*)? = "
    ))
});

static QUINT_DEFINITION: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?m)^ {{2}}(?:pure )?(?:val|temporal) ({WORD}+)")));

static CONNECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(r"\A(?:or|implies|iff|xor|if|else|match|val|def|nondet|pure|all|any)\z")
});

fn quint_code(source: &str) -> String {
    QUINT_LEXEME
        .replace_all(source, |token: &regex::Captures<'_>| {
            let token = &token[0];
            if token.starts_with('"') {
                return token.to_owned();
            }
            let blank = |c: char| if c == '\n' { c } else { ' ' };
            token.chars().map(blank).collect()
        })
        .into_owned()
}

/// `ends_body` holds where `rest`, the text from a line's start, opens with `}`, or with zero, one
/// or two spaces before a character other than whitespace or `}`.
fn ends_body(rest: &str) -> bool {
    let opens = |rest: &str| {
        rest.chars()
            .next()
            .is_some_and(|c| !is_space(u32::from(c)) && c != '}')
    };
    rest.starts_with('}')
        || opens(rest)
        || rest.strip_prefix(' ').is_some_and(opens)
        || rest.strip_prefix("  ").is_some_and(opens)
}

/// `quint_bodies` pairs each name captured by `QUINT_HEAD` with its body: the text after the
/// matched head up to the next line start for which `ends_body` holds, or to the end of `text`,
/// with each run of white space written as one space and none at either end. The search for the
/// next head goes on where the body ends.
fn quint_bodies(text: &str) -> Vec<(String, String)> {
    let (mut bodies, mut at) = (Vec::new(), 0);
    while let Some(head) = QUINT_HEAD.captures_at(text, at) {
        let start = head.get_match().end();
        let end = text[start..]
            .match_indices('\n')
            .map(|(line, _)| start + line + 1)
            .find(|&line| ends_body(&text[line..]))
            .unwrap_or(text.len());
        let body: Vec<&str> = crate::text::words(&text[start..end]).collect();
        bodies.push((head[1].to_owned(), body.join(" ")));
        at = end;
    }
    bodies
}

/// `top_level` splits `text` at each `separator` that stands outside parentheses, brackets and
/// braces, where a bracket at the separator's first byte counts before the test, and strips each
/// piece.
fn top_level<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let (mut pieces, mut depth, mut start, mut at) = (Vec::new(), 0isize, 0, 0);
    while let Some(c) = text[at..].chars().next() {
        depth += match c {
            '(' | '[' | '{' => 1,
            ')' | ']' | '}' => -1,
            _ => 0,
        };
        if depth == 0 && text[at..].starts_with(separator) {
            pieces.push(strip_str(&text[start..at]));
            at += separator.len();
            start = at;
        } else {
            at += c.len_utf8();
        }
    }
    pieces.push(strip_str(&text[start..]));
    pieces
}

fn outside(text: &str) -> String {
    let (mut kept, mut depth) = (String::new(), 0isize);
    for c in text.chars() {
        depth += isize::from(matches!(c, '(' | '[' | '{'));
        if depth == 0 {
            kept.push(c);
        }
        depth -= isize::from(matches!(c, ')' | ']' | '}'));
    }
    kept
}

fn is_name(piece: &str) -> bool {
    let mut chars = piece.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(is_word)
}

/// `quint_conjuncts` returns the operands of `body` that are bare names where `body` is a block
/// `and { a, b, ... }` or a chain `a and b and ...` whose pieces hold none of the `CONNECTIVE`
/// words outside their brackets.
fn quint_conjuncts(body: &str) -> Vec<&str> {
    let block = body
        .strip_prefix("and {")
        .and_then(|rest| rest.strip_suffix('}'));
    let pieces = match block {
        Some(inner) => top_level(inner, ","),
        None => {
            let pieces = top_level(body, " and ");
            let connected = |piece: &&str| {
                outside(piece)
                    .split(|c| !is_word(c))
                    .any(|word| CONNECTIVE.is_match(word))
            };
            if pieces.iter().any(connected) {
                return Vec::new();
            }
            pieces
        }
    };
    pieces.into_iter().filter(|piece| is_name(piece)).collect()
}

fn quint_reached(scope: &str, extra: &str, name: &str) -> HashSet<String> {
    let bodies: HashMap<String, String> = quint_bodies(scope)
        .into_iter()
        .chain(quint_bodies(extra))
        .collect();
    let (mut found, mut pending) = (HashSet::new(), vec![name.to_owned()]);
    while let Some(name) = pending.pop() {
        if found.insert(name.clone()) {
            let body = bodies.get(&name).map_or("", String::as_str);
            pending.extend(quint_conjuncts(body).into_iter().map(str::to_owned));
        }
    }
    found
}
