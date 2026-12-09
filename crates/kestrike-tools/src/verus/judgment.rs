//! [`judge`] judges a Verus lane run's evidence directory against a declaration and an identity
//! record, and [`dep_paths`] reads the paths of a dependency file that rustc writes. The evidence files
//! stand under fixed names: `verus.argv`, `verus.exit`, `verus.txt`, `verus.d`, `cargo.d`, `tree.txt`
//! and `pins.txt`. The sources, the inventory and the package are those under the caller's top.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::check_identity;
use super::declaration::{check_declaration, source_names};
use super::inventory::{
    Given, INVENTORY, check_held, joined, os, read_document, scanned_sources, source_digests,
};
use crate::classes::compiled;
use crate::genmc::evidence::resolved as genmc_resolved;
use crate::genmc::refusal::{
    Code, Error, INTERRUPTED, Refusal, lines, read_replaced, tool_failure,
};
use crate::json::{Integer, Value};
use crate::paths::{pure_os, resolve_spelled_text};
use crate::python::{self, DIGIT, WORD, ascii_digits, hexdigest};
use crate::rust_text::{Unreadable, utf8_text};
use crate::text::{Text, newlines, strip_str, words};

const PACKAGE: &str = "verification/verus";
const ROOT: &str = "verification/verus/src/lib.rs";

/// `RESULTS` reads the results line over the decimal digits of Python 3.9's `\d`, so a count in
/// digits outside ASCII matches and then differs from the declared count as text.
static RESULTS: LazyLock<Regex> = LazyLock::new(|| {
    let digit = &*DIGIT;
    compiled(&format!(
        r"\Averification results:: ({digit}+) verified, ({digit}+) errors\z"
    ))
});

static CRATE: LazyLock<Regex> = LazyLock::new(|| {
    let word = &*WORD;
    compiled(&format!(r"\A(?:vstd|verus_{word}+) "))
});

/// The credit of a run: the declared `verified` count and the keys of the declared `tests`, sorted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    verified: Integer,
    items: Vec<Text>,
}

impl Judged {
    pub fn verified(&self) -> &Integer {
        &self.verified
    }

    pub fn items(&self) -> &[Text] {
        &self.items
    }
}

fn failed(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::Mismatch, reason))
}

/// `judge` checks, in order: the declaration by [`check_declaration`] and the record by
/// [`check_identity`]; `verus.argv` read as UTF-8 against the declared command, one argument and a
/// line feed each; the exit `verus.exit` records; the lines of `verus.txt`; each declared source's
/// digest; the paths `verus.d` and `cargo.d` list; `tree.txt` and `pins.txt` read as UTF-8, refusing a
/// line of `tree.txt` that names `vstd` or a `verus_` crate; and the inventory by [`check_held`]. It
/// reads each evidence file and the inventory once, and gives [`check_held`] the bytes of each declared
/// source that the digest step read from a regular file.
///
/// # Errors
///
/// `judge` returns the refusal of the first check that fails: a mismatch for the run's exit and
/// results, an incomplete run with the completion `timeout` for the exits of [`INTERRUPTED`], and a
/// tool failure for the rest, a failed read of `verus.exit` or of the inventory among them. A failed
/// read of `verus.argv`, `verus.txt`, a declared source, `verus.d`, `cargo.d`, `tree.txt` or
/// `pins.txt` passes on as [`Error::Os`], a missing key as [`Error::Key`], a link loop at a resolved
/// path as [`Error::Loop`] from a dependency file's name and as [`Error::Runtime`] from the inventory's
/// check, and a dependency name that holds a NUL or a declared source name that
/// encodes to no bytes as [`Error::Value`].
pub fn judge(
    top: &Path,
    evidence: &Path,
    expected: &Value,
    record: &Value,
) -> Result<Judged, Error> {
    judge_held(top, evidence, expected, record, Given::new())
}

/// `judge_held` is [`judge`] with `held`, the bytes its caller read for a joined path, which
/// [`check_held`] takes with the bytes of each declared source the digest step read.
pub(super) fn judge_held(
    top: &Path,
    evidence: &Path,
    expected: &Value,
    record: &Value,
    mut held: Given<'_>,
) -> Result<Judged, Error> {
    let command = check_declaration(expected)?;
    check_identity(expected, record)?;
    let Value::Object(declared) = expected else {
        unreachable!("check_declaration admits an object alone");
    };
    let (Some(argv), Some(Value::Integer(verified)), Some(Value::Object(tests))) = (
        declared.get("command"),
        declared.get("verified"),
        declared.get("tests"),
    ) else {
        unreachable!("check_declaration admits a command, an integer count and an object of tests");
    };
    let recorded = strict(&evidence.join("verus.argv"))?;
    if recorded
        != command
            .iter()
            .map(|arg| format!("{arg}\n"))
            .collect::<String>()
    {
        return Err(tool_failure(format!(
            "the lane ran {}, declared {}",
            Text::from(recorded.as_str()).repr(),
            python::repr(argv)
        )));
    }
    let exit = exit_code(&evidence.join("verus.exit"))?;
    if INTERRUPTED.iter().any(|&code| exit == Integer::from(code)) {
        let reason = format!("the run was interrupted (exit {exit})");
        return Err(Refusal::with_completion(Code::Incomplete, reason, "timeout").into());
    }
    let printed = read_replaced(&evidence.join("verus.txt")).map_err(Error::Os)?;
    check_results(&printed, &exit, verified)?;
    let inventory = read_document(&top.join(INVENTORY))?;
    let digests = source_digests(&inventory)?;
    let mut names = source_names(expected).unwrap_or_default();
    names.sort();
    let mut hashed: HashMap<OsString, String> = HashMap::new();
    for name in &names {
        let encoded = name
            .to_os()
            .ok_or_else(|| Error::Value(format!("{} names no file", name.repr())))?;
        let path = joined(top, &encoded).into_os_string();
        let digest = match hashed.get(&path) {
            Some(digest) => digest.clone(),
            None => {
                let (regular, bytes) = read_once(Path::new(&path)).map_err(Error::Os)?;
                let digest = hexdigest(&bytes);
                hashed.insert(path.clone(), digest.clone());
                if regular {
                    held.insert(path, Cow::Owned(bytes));
                }
                digest
            }
        };
        if !matches!(digests.get_text(name), Some(Value::String(found)) if *found == digest.as_str())
        {
            return Err(tool_failure(format!(
                "{name} differs from its inventoried digest"
            )));
        }
    }
    let verus = dep_paths(&evidence.join("verus.d"), &top.join(PACKAGE))?;
    let cargo = dep_paths(&evidence.join("cargo.d"), top)?;
    let top_text = Text::from_os(top.as_os_str());
    if !verus.contains(&resolved(&top_text, &Text::from(ROOT))?) {
        return Err(tool_failure(
            "verus.d does not list the package root src/lib.rs, so Verus compiled another crate"
                .to_owned(),
        ));
    }
    let mut sources: HashMap<&Text, Text> = HashMap::new();
    for (file, paths) in [("verus.d", &verus), ("cargo.d", &cargo)] {
        for name in &names {
            let source = match sources.get(*name) {
                Some(source) => source.clone(),
                None => {
                    let source = resolved(&top_text, name)?;
                    sources.insert(*name, source.clone());
                    source
                }
            };
            if !paths.contains(&source) {
                return Err(tool_failure(format!(
                    "{file} does not list {name}, so that build compiled another file"
                )));
            }
        }
    }
    let scanned = scanned_sources(top, expected)?
        .iter()
        .map(|(_, spelled)| resolve_spelled_text(spelled).map_err(os))
        .collect::<Result<HashSet<Text>, Error>>()?;
    if let Some(outside) = verus.difference(&scanned).min() {
        return Err(tool_failure(format!(
            "verus.d lists {outside}, outside the scanned sources the trust inventory covers"
        )));
    }
    let tree = strict(&evidence.join("tree.txt"))?;
    if let Some(line) = lines(&tree).into_iter().find(|line| CRATE.is_match(line)) {
        return Err(tool_failure(format!(
            "the ordinary kestrike build depends on {line}"
        )));
    }
    strict(&evidence.join("pins.txt"))?;
    check_held(top, expected, &inventory, held)?;
    let mut items: Vec<Text> = tests.iter().map(|(name, _)| name.clone()).collect();
    items.sort();
    Ok(Judged {
        verified: verified.clone(),
        items,
    })
}

/// `check_results` reads `printed` as lines, each stripped, and refuses in order: a line that opens with
/// `verification results` and is no whole match of [`RESULTS`]; an `exit` other than 0, a line that
/// opens with `error` or a second number other than the text `0`; more than one results line; and a
/// missing results line or a first number whose text, leading zeros removed, differs from `verified`.
/// An all-zero count reads `0`, and the refusal reports `0` for a missing results line.
///
/// # Errors
///
/// `check_results` returns a mismatch for each of those refusals.
fn check_results(printed: &str, exit: &Integer, verified: &Integer) -> Result<(), Error> {
    let lines: Vec<String> = lines(printed)
        .iter()
        .map(|line| strip_str(line).to_owned())
        .collect();
    let error = lines.iter().find(|line| line.starts_with("error"));
    let results: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with("verification results"))
        .map(|line| RESULTS.captures(line))
        .collect();
    let Some(results) = results.into_iter().collect::<Option<Vec<_>>>() else {
        return Err(failed(
            "the run prints a malformed verification results line".to_owned(),
        ));
    };
    if *exit != Integer::from(0_u64)
        || error.is_some()
        || results.iter().any(|found| &found[2] != "0")
    {
        return Err(failed(format!(
            "the run exited {exit}: {}",
            error.map_or("None", String::as_str)
        )));
    }
    if results.len() > 1 {
        return Err(failed(format!(
            "the run prints {} verification results lines, expected one",
            results.len()
        )));
    }
    let count = results.first().map_or("0", |found| {
        let count = found[1].trim_start_matches('0');
        if count.is_empty() { "0" } else { count }
    });
    if results.is_empty() || count != verified.to_string() {
        return Err(failed(format!(
            "the package reports {count} verified items, declared {verified}"
        )));
    }
    Ok(())
}

/// `exit_code` reads `path` as UTF-8 with `\r\n` and `\r` as `\n`, strips it and reads the text as
/// Python's `int` does through [`ascii_digits`]. It opens `path` once and reads it through that
/// descriptor only where the descriptor names a regular file.
///
/// # Errors
///
/// `exit_code` returns the tool failure `the run records no exit code: <words>` for a failed open or
/// read, an entry that is no regular file, invalid UTF-8 or an integer parse error. Where the parser's
/// message starts with `invalid literal`, the words quote the stripped text; otherwise they are the
/// parser's message.
fn exit_code(path: &Path) -> Result<Integer, Error> {
    let none = |words: String| tool_failure(format!("the run records no exit code: {words}"));
    let mut file = File::open(path).map_err(|error| none(error.to_string()))?;
    if !file
        .metadata()
        .map_err(|error| none(error.to_string()))?
        .is_file()
    {
        return Err(none("verus.exit is not a regular file".to_owned()));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| none(error.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|error| none(error.utf8_error().to_string()))?;
    let text = newlines(text);
    let stripped = strip_str(&text);
    python::int(&Value::String(Text::from(ascii_digits(stripped).as_str()))).map_err(|words| {
        if words.starts_with("invalid literal") {
            none(format!(
                "invalid literal for int() with base 10: {}",
                Text::from(stripped).repr()
            ))
        } else {
            none(words)
        }
    })
}

/// `strict` reads `path` whole as UTF-8.
///
/// # Errors
///
/// `strict` returns the tool failure `<path> is not UTF-8: <words>` for bytes outside UTF-8, with the
/// path in its pure form, and [`Error::Os`] for a failed open or read.
fn strict(path: &Path) -> Result<String, Error> {
    utf8_text(path).map_err(|error| match error {
        Unreadable::Io(error) => Error::Os(error.into_error()),
        Unreadable::NotUtf8(refusal) => tool_failure(format!(
            "{} is not UTF-8: {}",
            Text::from_os(OsStr::from_bytes(&pure_os(path.as_os_str().as_bytes()))),
            refusal.error()
        )),
    })
}

/// `read_once` opens `path`, following links, and reads it whole through that descriptor, with whether
/// the descriptor names a regular file.
fn read_once(path: &Path) -> io::Result<(bool, Vec<u8>)> {
    let mut file = File::open(path)?;
    let regular = file.metadata()?.is_file();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((regular, bytes))
}

/// `resolved` joins `name` to `base` as a POSIX path, an absolute `name` standing for itself, and
/// resolves the join by [`resolve_spelled_text`], each component spelled as `name` and `base` spell it.
fn resolved(base: &Text, name: &Text) -> Result<Text, Error> {
    let mut path = Text::new();
    if !name.starts_with(&Text::from("/")) && !base.is_empty() {
        path.push_text(base);
        path.push_str("/");
    }
    path.push_text(name);
    resolve_spelled_text(&path).map_err(os)
}

/// `dep_paths` reads the dependency file at `path` as UTF-8 with each ill-formed sequence as U+FFFD and
/// splits it into lines as `str.splitlines` does. It skips lines starting with `#`. For each remaining
/// line containing `:`, it takes the whitespace-separated parts ending in `.rs` after the first `:` as
/// names. `dep_paths` joins `base` and each name and resolves the join by `genmc_resolved`, which refuses
/// a NUL where `Path.resolve()` refuses it, in sorted name order, and collects the resulting paths into
/// a set.
///
/// # Errors
///
/// `dep_paths` returns [`Error::Os`] if the read fails, and otherwise the first error of
/// `genmc_resolved` in sorted name order.
pub fn dep_paths(path: &Path, base: &Path) -> Result<HashSet<Text>, Error> {
    let text = read_replaced(path).map_err(Error::Os)?;
    let mut names = BTreeSet::new();
    for line in lines(&text) {
        if line.starts_with('#') {
            continue;
        }
        if let Some((_, rest)) = line.split_once(':') {
            names.extend(
                words(rest)
                    .filter(|part| part.ends_with(".rs"))
                    .map(str::to_owned),
            );
        }
    }
    names
        .iter()
        .map(|name| genmc_resolved(&base.join(name)).map(|path| Text::from_os(path.as_os_str())))
        .collect()
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
pub(in crate::verus) mod tests;
