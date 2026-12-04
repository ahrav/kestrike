//! The recorded sizing worksheet, the recorded measurement records and a planted tree of the
//! worksheet's six structural inputs, which the worksheet's cases share.
//!
//! The recorded document's first member `recorded` names the commit, the interpreter's release and
//! the commands that recorded it. The planted tree holds the files that declare the structural
//! inputs' constants, tracked by Git in a scratch repository, and the replaying lister answers each
//! source of the tree from the recorded replies.
//!
//! The recorded input texts stay as recorded and may differ from the committed documents. Where
//! `acceptance::command::tests::judge_over_the_worksheet_s_tree_gives_both_classes_their_sizing_scenarios`
//! fails for an anchored source that the recorded tree lacks, that source's path and text join
//! `files` of `check_recorded.json` and the lister's reply to that text joins `replies` under the
//! text's SHA-256; every other member stands as recorded.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::Constants;
use crate::json::{self, Object, Value};
use crate::measurement_frame::replay::replay;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::{repository, sources};
use crate::measurement_frame::{Records, Sources, load};
use crate::paths::tests::Scratch;

/// The build script computes the worksheet judge's digest over its production files and treats a
/// file whose name ends in `_support.rs` as test support.
#[path = "command_support.rs"]
pub(crate) mod command_support;

/// `checked` returns the document where its first member `recorded` names a commit of 40
/// hexadecimal digits, the interpreter's release and a non-empty list of commands.
///
/// # Errors
///
/// `checked` returns an error for a document that is no object, and otherwise names the first of
/// `commit`, `python` and `commands`, in that order, that fails; a document whose first member is
/// no object `recorded` fails at `commit`.
pub(crate) fn checked(document: Value) -> Result<Object, String> {
    let Value::Object(document) = document else {
        return Err("the recorded document is no object".to_owned());
    };
    let recorded = match document.iter().next() {
        Some((first, Value::Object(recorded))) if *first == "recorded" => recorded.clone(),
        _ => Object::new(),
    };
    let commit = |value: &Value| {
        matches!(value, Value::String(commit) if commit.len() == 40
            && commit.to_str().is_some_and(|commit| commit.bytes().all(|byte| byte.is_ascii_hexdigit())))
    };
    let filled = |value: &Value| matches!(value, Value::String(text) if !text.is_empty());
    let commands = |value: &Value| matches!(value, Value::Array(commands) if !commands.is_empty() && commands.iter().all(filled));
    for (key, held) in [
        ("commit", recorded.get("commit").is_some_and(commit)),
        ("python", recorded.get("python").is_some_and(filled)),
        ("commands", recorded.get("commands").is_some_and(commands)),
    ] {
        if !held {
            return Err(format!(
                "the recorded document's first member names no {key}"
            ));
        }
    }
    Ok(document)
}

pub(crate) static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("check_recorded.json"))
        .expect("the recorded document is JSON");
    checked(document).unwrap_or_else(|problem| panic!("{problem}"))
});

pub(crate) fn recorded(member: &str) -> &'static Value {
    DOCUMENT
        .get(member)
        .unwrap_or_else(|| panic!("the recorded document holds {member}"))
}

pub(crate) fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

/// `worksheet_text` is the recorded worksheet file's text at the recording commit.
pub(crate) fn worksheet_text() -> &'static str {
    word(recorded("worksheet"))
}

pub(crate) fn worksheet() -> Value {
    json::parse(worksheet_text()).expect("the recorded worksheet is JSON")
}

/// `records` writes the four recorded record files into a scratch directory of its own and loads
/// them there, so each record's digest is the digest of its recorded bytes.
pub(crate) fn records() -> Records {
    records_with(&Object::new())
}

/// `records_with` loads the recorded record files with the texts of `overrides` in place of the
/// files they name.
pub(crate) fn records_with(overrides: &Object) -> Records {
    let recorded = members(recorded("records"));
    let names: Vec<String> = recorded.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(
        names,
        [
            "frame.json",
            "statistics.json",
            "policy.json",
            "revisions.json"
        ],
        "the recorded records are the four record files"
    );
    for (name, _) in overrides.iter() {
        assert!(
            recorded.get_text(name).is_some(),
            "an override names a recorded record file, not {name:?}"
        );
    }
    let directory = Scratch::new("worksheet-records");
    for (name, text) in recorded.iter() {
        let text = overrides.get_text(name).unwrap_or(text);
        fs::write(directory.0.join(name.to_string()), word(text)).expect("the record is written");
    }
    load(&directory.0)
        .unwrap_or_else(|refusal| panic!("the recorded records load: {refusal}"))
        .0
}

/// `Planted` holds the recorded tree in a scratch repository, and the replaying lister's stand-ins
/// with the recorded replies in a scratch directory of their own.
pub(crate) struct Planted {
    _tree: Scratch,
    stand_ins: Scratch,
    pub(crate) root: PathBuf,
    cargo: PathBuf,
    /// Each start of the replaying lister appends the digest of its input to this file.
    pub(crate) log: PathBuf,
}

pub(crate) fn planted() -> Planted {
    let files: Vec<(&str, &[u8])> = items(recorded("files"))
        .iter()
        .map(|pair| match items(pair) {
            [path, text] => (word(path), word(text).as_bytes()),
            other => panic!("a file is a path and a text, not {other:?}"),
        })
        .collect();
    for (path, _) in &files {
        assert!(
            Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "a planted path is relative and of plain names, not {path:?}"
        );
    }
    let tree = repository("worksheet", &files);
    let root = tree.0.clone();
    let stand_ins = Scratch::new("worksheet-lister");
    let cargo = replay(&stand_ins.0);
    let replies = stand_ins.0.join("rust");
    for (member, suffix) in [("replies", ""), ("refused", ".refused")] {
        for (digest, reply) in members(recorded(member)).iter() {
            let digest = digest.to_string();
            assert!(
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|byte| b"0123456789abcdef".contains(&byte)),
                "a reply stands under a SHA-256 digest, not {digest:?}"
            );
            fs::write(replies.join(format!("{digest}{suffix}")), word(reply))
                .expect("the reply is written");
        }
    }
    Planted {
        _tree: tree,
        stand_ins,
        root,
        cargo,
        log: replies.join("listed.log"),
    }
}

impl Planted {
    /// The returned `Sources` runs the replaying stand-in as Cargo, and its Python command is an
    /// absent file of the stand-ins' directory, so a path ending in `.py` faults unless the case
    /// sets a stand-in by `with_python`.
    pub(crate) fn sources(&self) -> (Sources, Constants) {
        (
            sources(&self.root)
                .with_cargo(self.cargo.clone().into())
                .with_python(self.stand_ins.0.join("absent-python").into()),
            Constants::new(),
        )
    }
}
