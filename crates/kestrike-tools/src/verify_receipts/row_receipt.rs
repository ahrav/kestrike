//! The receipt of a row's run: its outcome, its `key`, which is equal across two runs of one row
//! at one commit, its `run`, which differs by design, and the one place a run writes it.
//!
//! Invariants: a `key` holds the judge's words, the tool with the verifier's source digest and
//! the digests of the row's statement file and mutant target, and no time, host, evidence path
//! or absolute path. A receipt's place lies outside the checkout, its Git directories and the
//! lane's evidence, in a directory that the caller alone controls: no directory from the root
//! to the receipt's own is one that another user owns or can write, as the run's start reads
//! them. A run that ends without a receipt leaves no file at a place it took, and a place it
//! refuses is left as it stood.
//!
//! Limits: the place is resolved at the run's start and written by its path at the run's end,
//! behind the lane's run. The hold on the directories above it leaves that path to the caller
//! alone, so a change of one of them by the caller's own processes during the run is not
//! caught.

use std::fs;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::report::TOOL;
use crate::json::{self, Object, Text, Value};
use crate::ownership::{PathError, shared_directories};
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
    Credited = 0,
    /// A test or a control of the selection has no `ok` outcome, or the row's own check
    /// rejected the mutant with the row's expected text.
    Mismatch = 1,
    /// The run gave no verdict on the row. It leaves no receipt.
    Failure = 2,
    /// The run stopped ahead of a verdict.
    Incomplete = 3,
}

impl Outcome {
    pub(super) const fn exit(self) -> u8 {
        self as u8
    }

    pub(super) const fn word(self) -> &'static str {
        match self {
            Self::Credited => "credited",
            Self::Mismatch => "mismatch",
            Self::Failure => "tool-failure",
            Self::Incomplete => "incomplete",
        }
    }
}

/// Whether `text` names a place outside the tree: one of its words opens with `/` and holds a
/// character behind it, as in `/tmp/x`, `"/home"`, `//host` and `/@cache/run.txt`. A word is
/// cut at white space and at the marks that stand around a path in a message: quotes,
/// brackets, `=`, `,`, `;` and `:`, so the `//host` of a URL is such a word. A `/` inside a
/// word, as in `crates/kestrike` and `tests/c++/x.rs`, is part of a relative path, and a `/`
/// that stands alone names nothing.
pub(super) fn absolute(text: &str) -> bool {
    let cut = |c: char| c.is_whitespace() || "\"'`()[]{}<>=,;:".contains(c);
    text.split(cut)
        .any(|word| word.len() > 1 && word.starts_with('/'))
}

/// `placed` resolves the path of a receipt to write and removes a regular file that stands
/// there, so that behind the run a file at the place is the run's own receipt.
///
/// # Errors
///
/// The path names no file in a directory that stands, as the system reaches it by the path as
/// it is given, so that no `..` behind a name that does not stand resolves to another place;
/// its last component, read of the path's bytes as they are given, is empty, `.` or `..`, a
/// spelling the system opens as a directory alone and which names no file to remove;
/// its place lies inside one of
/// `closed`: the checkout's top, its Git directories and the lane's evidence; another user
/// owns or can write the place's directory or a directory above it, by
/// [`shared_directories`] over the resolved directory, the rule the command holds its
/// temporary directory to, which holds for a place under a plain `/tmp`; or an entry that
/// is no regular file stands there: a link, a directory, a FIFO, a socket or a device. A
/// refused path is not removed.
pub(super) fn placed(receipt: &Path, closed: &[PathBuf]) -> Result<PathBuf, Fault> {
    placed_by(receipt, closed, &shared_directories)
}

/// `placed_by` is [`placed`] with `shared` in the place of [`shared_directories`]: the reading
/// of the directories, from a resolved directory up to the root, that another user owns or
/// can write.
///
/// # Errors
///
/// The refusals of [`placed`], and a `shared` that fails.
pub(super) fn placed_by(
    receipt: &Path,
    closed: &[PathBuf],
    shared: &dyn Fn(&Path) -> Result<Vec<PathBuf>, PathError>,
) -> Result<PathBuf, Fault> {
    let shown = receipt.display();
    let unplaced = || refusal(format!("--receipt {shown} names no file in a directory"));
    let spelled = receipt.as_os_str().as_encoded_bytes();
    let last = spelled
        .rsplit(|byte| *byte == b'/')
        .next()
        .unwrap_or_default();
    if matches!(last, b"" | b"." | b"..") {
        return Err(unplaced());
    }
    let parent = receipt.parent().filter(|parent| *parent != Path::new(""));
    let given = parent.unwrap_or_else(|| Path::new("."));
    if !given.is_dir() {
        return Err(unplaced());
    }
    let parent = realpath(given).map_err(|_| unplaced())?;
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
    let held = shared(&parent).map_err(|unread| Fault::system(unread.path(), unread.error()))?;
    if let Some(directory) = held.first() {
        let directory = directory.display();
        return Err(refusal(format!(
            "--receipt {shown} names a file under {directory}, which another user owns or can write, and so can put another entry in the place of the receipt or of a directory above it; name a file in a directory only you control"
        )));
    }
    let found = match fs::symlink_metadata(&place) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(place),
        found => found.map_err(|error| Fault::system(&place, &error))?,
    };
    if !found.file_type().is_file() {
        return Err(refusal(format!(
            "--receipt {shown} names an entry that is no regular file, which a run does not remove"
        )));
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

/// `keyed` refuses a row's id or a detail line that holds an absolute path, which a second run
/// of the row would hold under another name, so that no `key` and no report of a verdict
/// holds one.
pub(super) fn keyed(row: &str, detail: &str) -> Result<(), Fault> {
    match [row, detail].into_iter().find(|text| absolute(text)) {
        None => Ok(()),
        Some(text) => Err(refusal(format!(
            "no receipt's key holds an absolute path, as this text does: {text}"
        ))),
    }
}

/// What a receipt holds beside the tool: the members of its `key` and of its `run`. The
/// `command` is the judge's words, `inputs` the digest of each of the row's two files by its
/// path below the top, `started` a UTC stamp and `commit` the judged commit. The caller holds
/// `row` and `detail` to [`keyed`].
pub(super) struct Receipt<'a> {
    pub row: &'a str,
    pub mode: &'a str,
    pub command: &'a [&'a str],
    pub inputs: &'a [(&'a str, String)],
    pub outcome: Outcome,
    pub detail: &'a str,
    pub started: &'a str,
    pub seconds: f64,
    pub commit: &'a str,
}

/// `written` writes `receipt` at `place`: one JSON object of `key` and `run`, indented by two
/// spaces, and a line feed. The `key` holds the row's id, the mode, the judge's words as
/// `command`, the inputs, the tool with the verifier's source digest and the outcome with its
/// detail line; the `run` holds the start, the seconds and the commit.
///
/// # Errors
///
/// The file cannot be written; the refusal names `--receipt` and the step that failed.
pub(super) fn written(place: &Path, receipt: &Receipt<'_>) -> Result<(), Fault> {
    let digest = judges::digest("verify_receipts").expect("the build hashes the verifier");
    let tool = [
        ("name", string(TOOL)),
        ("version", Value::Null),
        ("sha256", string(digest)),
    ];
    let mut digests = Object::new();
    for (path, digest) in receipt.inputs {
        digests.insert(*path, string(digest));
    }
    let command = receipt.command.iter().map(|word| string(word));
    let key = object([
        ("row", string(receipt.row)),
        ("mode", string(receipt.mode)),
        ("command", Value::Array(command.collect())),
        ("inputs", Value::Object(digests)),
        ("tool", object(tool)),
        ("outcome", string(receipt.outcome.word())),
        ("detail", string(receipt.detail)),
    ]);
    let run = [
        ("started", string(receipt.started)),
        ("seconds", Value::Float(receipt.seconds)),
        ("commit", string(receipt.commit)),
    ];
    let text = json::indented_in_order(&object([("key", key), ("run", object(run))])) + "\n";
    hit_gate::write_receipt(place, &text).map_err(|unwritten| {
        let sentence = unwritten.sentence().to_string();
        refusal(sentence.replacen("--output ", "--receipt ", 1))
    })
}
