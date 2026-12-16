//! The receipt of a row's run: its outcome, its `key`, which is equal across two runs of one row
//! at one commit, its `run`, which differs by design, and the one place a run writes it.
//!
//! Invariants: a `key` holds the judge's words, the tool with the verifier's source digest and
//! the digests of the row's statement file and mutant target, and no time, host, evidence path
//! or absolute path. A receipt's place lies outside the checkout, its Git directories and the
//! lane's evidence, and a run that ends without a receipt leaves no file there.

use std::fs;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::report::TOOL;
use crate::json::{self, Object, Text, Value};
use crate::paths::realpath;
use crate::{hit_gate, judges};

/// `refusal` is the fault of a request the command refuses, which leaves no receipt.
pub(super) fn refusal(reason: impl Into<Text>) -> Fault {
    Fault::new("Refusal", reason)
}

/// What a run says of its row. Each outcome has one exit code and one word of a receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The lane judged the selection and no refusal stands, or the mutant survived.
    Credited,
    /// A test or a control of the selection has no `ok` outcome, or the row's own check
    /// rejected the mutant with the row's expected text.
    Mismatch,
    /// The run gave no verdict on the row. It leaves no receipt.
    Failure,
    /// The run stopped ahead of a verdict.
    Incomplete,
}

impl Outcome {
    pub(super) const fn exit(self) -> u8 {
        self as u8
    }

    pub(super) const fn word(self) -> &'static str {
        ["credited", "mismatch", "tool-failure", "incomplete"][self as usize]
    }
}

/// Whether `text` names a place outside the tree: a `/` ahead of a character of a name that
/// stands at the text's start or behind a character no name holds, as in `/tmp/x`, `"/home"`
/// and `//host`. A `/` between two names, as in `crates/kestrike`, and one behind a dot are
/// parts of a relative path.
pub(super) fn absolute(text: &str) -> bool {
    let named = |character: char| character.is_alphanumeric() || "_.-".contains(character);
    let mut before = None;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let opens = !before.is_some_and(named) && characters.peek().copied().is_some_and(named);
        if character == '/' && opens {
            return true;
        }
        before = Some(character);
    }
    false
}

/// `placed` resolves the path of a receipt to write and removes a file that stands there, so
/// that behind the run a file at the place is the run's own receipt.
///
/// # Errors
///
/// The path names no file in a directory that stands, or its place lies inside one of
/// `closed`: the checkout's top, its Git directories and the lane's evidence. A refused path is
/// not removed.
pub(super) fn placed(receipt: &Path, closed: &[PathBuf]) -> Result<PathBuf, Fault> {
    let shown = receipt.display();
    let unplaced = || refusal(format!("--receipt {shown} names no file in a directory"));
    let parent = receipt.parent().filter(|parent| *parent != Path::new(""));
    let parent = realpath(parent.unwrap_or_else(|| Path::new("."))).map_err(|_| unplaced())?;
    let place = parent.join(receipt.file_name().ok_or_else(unplaced)?);
    if !parent.is_dir() {
        return Err(unplaced());
    }
    for inside in closed {
        let inside = realpath(inside).map_err(|error| Fault::system(inside, &error))?;
        if place.starts_with(&inside) {
            let inside = inside.display();
            return Err(refusal(format!(
                "--receipt {shown} lies inside {inside}: a receipt is written outside the tree, its Git directories and the lane's evidence"
            )));
        }
    }
    match fs::remove_file(&place) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(Fault::system(&place, &error))
        }
        _ => Ok(place),
    }
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (name, value) in members {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// `written` writes a receipt at `place`: one JSON object of `key` and `run`, indented by two
/// spaces, and a line feed. The `key` holds the row's id, the `mode`, the judge's words as
/// `command`, the digest of each of `inputs` by its path below the top, the tool and the
/// `outcome` with its `detail` line; the `run` holds the start as a UTC stamp, the run's
/// `seconds` and the judged `commit`.
///
/// # Errors
///
/// The row's id or the detail holds an absolute path, which a second run would hold under
/// another name, or the file cannot be written.
pub(super) fn written(
    place: &Path,
    [row, mode, detail, commit, started]: [&str; 5],
    command: &[&str],
    inputs: &[(&str, String)],
    outcome: Outcome,
    seconds: f64,
) -> Result<(), Fault> {
    if let Some(text) = [row, detail].into_iter().find(|text| absolute(text)) {
        return Err(refusal(format!(
            "no receipt's key holds an absolute path, as this text does: {text}"
        )));
    }
    let digest = judges::digest("verify_receipts").expect("the build hashes the verifier");
    let tool = [
        ("name", string(TOOL)),
        ("version", Value::Null),
        ("sha256", string(digest)),
    ];
    let mut digests = Object::new();
    for (path, digest) in inputs {
        digests.insert(*path, string(digest));
    }
    let key = object([
        ("row", string(row)),
        ("mode", string(mode)),
        (
            "command",
            Value::Array(command.iter().map(|word| string(word)).collect()),
        ),
        ("inputs", Value::Object(digests)),
        ("tool", object(tool)),
        ("outcome", string(outcome.word())),
        ("detail", string(detail)),
    ]);
    let run = [
        ("started", string(started)),
        ("seconds", Value::Float(seconds)),
        ("commit", string(commit)),
    ];
    let text = json::indented_in_order(&object([("key", key), ("run", object(run))])) + "\n";
    hit_gate::write_receipt(place, &text).map_err(|unwritten| refusal(unwritten.sentence().clone()))
}
