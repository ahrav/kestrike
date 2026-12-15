//! The receipt of a run: its `key`, which is equal across two runs of one row on one commit, its
//! `run`, which differs by design, and the check that keeps a detail free of absolute paths and
//! of tracker references.

use std::collections::BTreeMap;
use std::path::Path;

use crate::json::{self, Object, Value};
use crate::text::Text;
use crate::tools::tracker_references::found;

/// The name under which the tracker-reference rule reads a receipt's text. The rule passes some
/// forms by a file's place or kind; a JSON file at the tree's top is under none of them, and the
/// name holds no contract's directory, so a receipt of any contract is read by the whole rule.
const PLACE: &[u8] = b"receipt.json";

/// Whether `text` names a place outside the tree: a `/` ahead of a character of a name that
/// stands at the text's start or behind a character no name holds, as in `/tmp/x`, `"/home"`
/// and `//host`. A `/` between two names, as in `crates/kestrike`, and one behind a dot are
/// parts of a relative path.
fn absolute(text: &str) -> bool {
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

/// The refusal of a `text` that the repository's tracker-reference rule fails, with the rule's
/// fragments; `what` names the text.
fn unreferenced(what: &str, text: &str) -> Result<(), String> {
    match found(PLACE, text.as_bytes()).first() {
        None => Ok(()),
        Some((_, fragments)) => Err(format!(
            "{what} holds a tracker reference: {}",
            fragments.join(", ")
        )),
    }
}

/// `detail` is `raw` without each occurrence of the copy's path and the `/` behind it, so a path
/// the run printed reads from the tree's top.
///
/// # Errors
///
/// The cut text still holds an absolute path, or holds a text the tracker-reference rule fails.
pub fn detail(raw: &str, tree: &Path) -> Result<String, String> {
    let cut = raw.replace(&format!("{}/", tree.display()), "");
    if absolute(&cut) {
        return Err("the detail holds an absolute path".to_owned());
    }
    unreferenced("the detail", &cut)?;
    Ok(cut)
}

/// What a receipt's `key` names. `version` is the pin where the probe printed it.
pub struct Key<'a> {
    pub row: &'a str,
    pub mode: &'a str,
    pub command: &'a [String],
    pub inputs: &'a BTreeMap<String, String>,
    pub version: Option<&'a str>,
    pub outcome: &'a str,
    pub detail: &'a str,
}

/// What a receipt's `run` names: the start as a UTC stamp, the run's length and the full id of
/// the commit the copy was made of.
pub struct Run<'a> {
    pub started: &'a str,
    pub seconds: f64,
    pub commit: &'a str,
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

/// `rendered` is the receipt's text: one JSON object of `key` and `run`, indented by two spaces,
/// and a line feed.
///
/// # Errors
///
/// The text holds what the tracker-reference rule fails, as a row's id or a test's id can.
pub fn rendered(key: &Key<'_>, run: &Run<'_>) -> Result<String, String> {
    let mut inputs = Object::new();
    for (path, digest) in key.inputs {
        inputs.insert(path.as_str(), string(digest));
    }
    let tool = object([
        ("name", string("cargo-test")),
        ("version", key.version.map_or(Value::Null, string)),
        ("sha256", Value::Null),
    ]);
    let command = key.command.iter().map(|word| string(word)).collect();
    let key = object([
        ("row", string(key.row)),
        ("mode", string(key.mode)),
        ("command", Value::Array(command)),
        ("inputs", Value::Object(inputs)),
        ("tool", tool),
        ("outcome", string(key.outcome)),
        ("detail", string(key.detail)),
    ]);
    let run = object([
        ("started", string(run.started)),
        ("seconds", Value::Float(run.seconds)),
        ("commit", string(run.commit)),
    ]);
    let mut text = json::indented_in_order(&object([("key", key), ("run", run)]));
    unreferenced("the receipt", &text)?;
    text.push('\n');
    Ok(text)
}
