//! [`Models::gap`] reads a row's model file once through [`bounded_text`] and asks the runner of
//! the model's directory which properties a passing case checks on the committed text. The
//! runners are [`tla_check`] for `tla/` and the Quint runner's cases of a [`Runner`] for `quint/`.
//! A passing case of the family `join` checks its projection's module of `joins.qnt`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::fault::Fault;
use super::quint_cases::{Listed, Passing, Runner};
use super::rows::{repo_file, repo_relative};
use super::source::{SOURCE_BYTES, bounded_text};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::json::{Text, Value};
use crate::text::{is_space, strip_str, text};
use crate::{ownership, python, tla_check};

const NO_FILE: &str = " is no file under tla/ or quint/ that its runner reads: a .tla file of tla/ or a .qnt file of quint/";

fn listing(root: &str, file: &Path, error: impl std::fmt::Display) -> Fault {
    let name = file.file_name().map(Text::from_os).unwrap_or_default();
    Fault::new(
        "Crash",
        text!(
            root,
            "/check.py cannot list the properties of ",
            name,
            ": ",
            error.to_string()
        ),
    )
}

fn tla_properties(file: &Path, text: &str) -> Result<HashSet<String>, Fault> {
    tla_properties_with(file, text, bounded_text)
}

pub(super) fn tla_properties_with(
    file: &Path,
    text: &str,
    mut read: impl FnMut(&Path, &Path, u64) -> Result<(String, PathBuf), Fault>,
) -> Result<HashSet<String>, Fault> {
    let failed = |error: tla_check::Error| listing("tla", file, error);
    let source = file.parent().unwrap_or(Path::new("/"));
    let name = file.file_name().unwrap_or_default();
    let defined = tla_check::definitions(text).map_err(failed)?;
    let (mut found, mut conjuncts) = (HashSet::new(), None);
    for case in tla_check::cases() {
        let module = format!("{}.tla", case.module);
        if case.mutation.is_some()
            || !tla_check::completes(&case).map_err(failed)?
            || (name != case.target.as_str() && name != module.as_str())
        {
            continue;
        }
        let (base, _) = read(&source.join(&case.base), source, SOURCE_BYTES)?;
        let config = tla_check::configuration_from_text(&case, base).map_err(failed)?;
        let checked = tla_check::checked(&config).map_err(failed)?;
        let mut rebound = HashSet::new();
        for (keyword, operands) in tla_check::statements(&config).map_err(failed)? {
            if keyword == "CONSTANT" || keyword == "CONSTANTS" {
                let bound = operands.windows(2).filter(|pair| pair[1] == "<-");
                rebound.extend(bound.map(|pair| pair[0].clone()));
            }
        }
        let mut names: HashSet<String> = checked
            .invariants
            .into_iter()
            .chain(checked.properties)
            .filter(|name| !rebound.contains(name))
            .collect();
        if names.contains("Safety") && defined.get("Safety").is_some() {
            if conjuncts.is_none() {
                conjuncts = Some(tla_check::safety(text).map_err(failed)?.unwrap_or_default());
            }
            let safety = conjuncts.iter().flatten();
            names.extend(safety.filter(|name| !rebound.contains(*name)).cloned());
        }
        found.extend(names);
    }
    found.retain(|name| defined.get(name).is_some());
    Ok(found)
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

/// `unmutated` holds where each input of `case` that names a file of `source` equals that file's
/// committed text.
fn unmutated(case: &Passing, source: &Path) -> Result<bool, Fault> {
    for (name, text) in &case.inputs {
        let path = source.join(name);
        if ownership::is_file(&path)? && *text != bounded_text(&path, source, SOURCE_BYTES)?.0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `module_text` returns the text of `module` in `joins`: from the first line that is
/// `module <module> {` through the first line behind it that is `}`, each with its line feed.
/// It searches for the name as plain text, so a name of any length and with any character is
/// read. The search goes on one byte behind the start of a header that opens no line, so a
/// header that overlaps it is found.
fn module_text<'a>(joins: &'a str, module: &str) -> Option<&'a str> {
    let head = format!("module {module} {{\n");
    let mut from = 0;
    let at = loop {
        let at = from + joins[from..].find(&head)?;
        if at == 0 || joins.as_bytes()[at - 1] == b'\n' {
            break at;
        }
        // The header starts with the one byte of `m`, so the next byte starts a character.
        from = at + 1;
    };
    let body = at + head.len();
    let end = if joins[body..].starts_with("}\n") {
        body
    } else {
        body + joins[body..].find("\n}\n")? + 1
    };
    Some(&joins[at..end + 2])
}

fn quint_properties(file: &Path, text: &str, quint: &Runner) -> Result<HashSet<String>, Fault> {
    let source = file.parent().unwrap_or(Path::new("/"));
    let stem = file.file_stem().and_then(OsStr::to_str).unwrap_or_default();
    let joins = file.file_name() == Some(OsStr::new("joins.qnt"));
    let code = quint_code(text);
    let mut found = HashSet::new();
    let reads =
        |case: &&Listed| case.passes && (case.family == stem || (joins && case.family == "join"));
    let chosen: Vec<&Listed> = quint.cases()?.iter().filter(reads).collect();
    for (case, passing) in chosen.iter().zip(quint.passing(&chosen)?) {
        if !unmutated(&passing, source)? {
            continue;
        }
        let scope = if case.family == "join" {
            let module = passing.module.as_deref().unwrap_or_default();
            module_text(&code, module).ok_or_else(|| {
                listing(
                    "quint",
                    file,
                    format!("joins.qnt declares no module {module}"),
                )
            })?
        } else {
            code.as_str()
        };
        let Some(name) = case.property.as_deref() else {
            continue;
        };
        let defined: HashSet<&str> = QUINT_DEFINITION
            .captures_iter(scope)
            .filter_map(|found| found.get(1))
            .map(|name| name.as_str())
            .collect();
        let reached = quint_reached(scope, &quint_code(&passing.extra), name);
        found.extend(
            reached
                .into_iter()
                .filter(|name| defined.contains(name.as_str())),
        );
    }
    Ok(found)
}

fn model_properties(
    top: &Path,
    model: &Text,
    quint: &Runner,
) -> Result<Option<HashSet<String>>, Fault> {
    let written = Value::String(model.clone());
    let (true, Some(spelled)) = (repo_relative(&written), model.to_os()) else {
        return Ok(None);
    };
    let names: Vec<&[u8]> = spelled
        .as_bytes()
        .split(|&byte| byte == b'/')
        .filter(|name| !name.is_empty() && *name != b".")
        .collect();
    let (root, suffix, name) = match names.as_slice() {
        [b"tla", name] => ("tla", &b".tla"[..], *name),
        [b"quint", name] => ("quint", &b".qnt"[..], *name),
        _ => return Ok(None),
    };
    if name.len() <= suffix.len()
        || !name.ends_with(suffix)
        || repo_file(top, &written, &[root]).is_none()
    {
        return Ok(None);
    }
    let directory = top.join(root);
    let (text, file) = bounded_text(
        &directory.join(OsStr::from_bytes(name)),
        &directory,
        SOURCE_BYTES,
    )?;
    if file.parent() != directory.canonicalize().ok().as_deref() {
        return Ok(None);
    }
    let properties = if root == "tla" {
        tla_properties(&file, &text)?
    } else {
        quint_properties(&file, &text, quint)?
    };
    Ok(Some(properties))
}

/// `Models` answers [`Models::gap`] for one checkout and keeps each model's property set once it
/// reads it, since the committed models stay unchanged for one judgment.
pub(super) struct Models<'a> {
    top: &'a Path,
    quint: &'a Runner,
    read: HashMap<Text, Option<HashSet<String>>>,
}

impl<'a> Models<'a> {
    pub(super) fn new(top: &'a Path, quint: &'a Runner) -> Self {
        Self {
            top,
            quint,
            read: HashMap::new(),
        }
    }

    /// `gap` returns a diagnostic when `name` does not qualify as a property of `model`, or
    /// `None` for a property. A `model` that is no text, or that names no `.tla` file directly
    /// in `tla/` and no `.qnt` file directly in `quint/` under the checkout, gives the sentence
    /// with `NO_FILE`. An `Unreadable` [`Fault`] of the model's read or of a case's base gives
    /// the sentence `model <repr> cannot be read: <reason>`.
    ///
    /// A property of a TLA model is a name the model defines that a completing case with no
    /// mutation checks as an invariant or a property, where the model is the case's target or
    /// root module; a case that checks `Safety` also checks the conjuncts of the model's
    /// `Safety`; a name that a `CONSTANT` statement of the case's configuration rebinds with
    /// `<-` falls outside the property set. A property of a Quint model is a definition that a
    /// passing `tlc` or `simulate` case reaches from its invariant or temporal property through
    /// conjunctions, where the case applies no mutation and each input copy equals the
    /// committed file of its name. A case of the model's family reads the whole model, and a
    /// case of the family `join` reads its projection's module of `joins.qnt`.
    ///
    /// # Errors
    ///
    /// `gap` returns a `Crash` [`Fault`] `<tla|quint>/check.py cannot list the properties of
    /// <file>: <error>` for an error of the TLA runner and for a join case whose module
    /// `joins.qnt` does not declare, the faults of [`Runner::cases`] and [`Runner::passing`], and
    /// each other [`Fault`] of [`bounded_text`] and [`ownership::is_file`] outside the class
    /// `Unreadable`.
    pub(super) fn gap(&mut self, model: &Value, name: &Text) -> Result<Option<Text>, Fault> {
        let quoted = python::repr_3_9(model);
        let Value::String(path) = model else {
            return Ok(Some(text!("model ", quoted, NO_FILE)));
        };
        if !self.read.contains_key(path) {
            match model_properties(self.top, path, self.quint) {
                Err(fault) if fault.class() == "Unreadable" => {
                    return Ok(Some(text!(
                        "model ",
                        quoted,
                        " cannot be read: ",
                        fault.reason()
                    )));
                }
                Err(fault) => return Err(fault),
                Ok(properties) => {
                    self.read.insert(path.clone(), properties);
                }
            }
        }
        let Some(properties) = &self.read[path] else {
            return Ok(Some(text!("model ", quoted, NO_FILE)));
        };
        let held = name.to_str().is_some_and(|name| properties.contains(name));
        Ok((!held).then(|| {
            let name = python::repr_3_9(&Value::String(name.clone()));
            text!(name, " is no invariant of the model ", quoted)
        }))
    }
}
