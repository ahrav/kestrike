//! The module validates recorded hardware replay documents. A document's head names the commit,
//! the interpreter, the machine, the command and the recorder program its rows were recorded with,
//! and the blob of each file the recorder loaded. Each replay case reads its rows through
//! [`admitted`], which refuses a head of another commit or blob, a family whose count of rows
//! differs from its pin, and a row that lacks a recorded output.
//!
//! When replay behavior intentionally differs from a recorded script rule, maintainers remove
//! the rows governed by that rule, identify each removed row and the reason for removal, and lower
//! the family's pin.

use std::path::Path;
use std::process::Command;

use crate::json::{self, Object, Value};

/// The commit of `main` the rows were recorded at.
pub(crate) const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";

/// The interpreter the rows were recorded under.
pub(crate) const INTERPRETER: &str = "3.9.25";

/// The three script files every recorder loads, each with its blob at [`COMMIT`].
pub(crate) const SCRIPTS: [(&str, &str); 3] = [
    (
        "scripts/hardware-lane.py",
        "1e353d5d2597a7036225570dbe0c15c9662eb969",
    ),
    (
        "scripts/reproduce-test.py",
        "628a70ce01803ebde8059e9edd6e02b53981e88a",
    ),
    (
        "scripts/select-tests.py",
        "84629a5c5fe63e1706d18a49f043febe83d628e3",
    ),
];

/// The manifest file the sweep's recorder reads beside the scripts, with its blob at [`COMMIT`].
pub(crate) const MANIFEST: (&str, &str) = (
    "scripts/hardware-profiles.json",
    "939154371143db0b9a543d999f5b7e5fae65ef62",
);

/// One family of a document: its name, the pinned count of its rows, and the recorded outputs each
/// row holds. A row that is an object holds a member for each output, and a row that is an array
/// holds one item for each.
pub(crate) struct Family {
    pub(crate) name: &'static str,
    pub(crate) rows: usize,
    pub(crate) outputs: &'static [&'static str],
}

fn text_of<'a>(head: &'a Object, member: &str) -> Result<&'a str, String> {
    match head.get(member) {
        Some(Value::String(text)) => match text.to_str() {
            Some(text) if !text.is_empty() => Ok(text),
            _ => Err(format!("the head's {member} is empty or no UTF-8")),
        },
        _ => Err(format!("the head lacks its {member}")),
    }
}

fn held(head: &Object, blobs: &[(&str, &str)]) -> Result<(), String> {
    if text_of(head, "commit")? != COMMIT {
        return Err("the head names another commit".to_owned());
    }
    if text_of(head, "interpreter")? != INTERPRETER {
        return Err("the head names another interpreter".to_owned());
    }
    let Some(Value::Object(recorded)) = head.get("blobs") else {
        return Err("the head lacks its blobs".to_owned());
    };
    if recorded.len() != blobs.len() {
        return Err("the head names another count of blobs".to_owned());
    }
    for (path, blob) in blobs {
        if text_of(recorded, path).ok() != Some(*blob) {
            return Err(format!("the head names another blob of {path}"));
        }
    }
    text_of(head, "machine")?;
    text_of(head, "command")?;
    if !text_of(head, "recorder")?.contains("--no-replace-objects") {
        return Err("the head's recorder reads no blob as stored".to_owned());
    }
    match head.get("in_source") {
        None => Ok(()),
        Some(Value::Object(marks)) => marks
            .iter()
            .try_for_each(|(name, _)| text_of(marks, &name.to_string()).map(drop)),
        Some(_) => Err("the head's in_source is no object".to_owned()),
    }
}

fn complete(family: &Family, at: usize, row: &Value) -> Result<(), String> {
    let lacks = |output: &str| format!("row {at} of {} lacks its {output}", family.name);
    match row {
        Value::Object(row) => match family.outputs.iter().find(|name| row.get(name).is_none()) {
            Some(output) => Err(lacks(output)),
            None => Ok(()),
        },
        Value::Array(row) if row.len() == family.outputs.len() => Ok(()),
        Value::Array(row) => Err(lacks(family.outputs.get(row.len()).unwrap_or(&"width"))),
        _ => Err(format!(
            "row {at} of {} is no object and no array",
            family.name
        )),
    }
}

/// `admitted` parses `text`, which holds each member name once, and returns the document where the
/// member `head` passes the head's checks against [`COMMIT`], [`INTERPRETER`] and `blobs`, the other
/// member count equals `families.len()`, each named family holds its pinned count of rows, and each
/// row holds its outputs. `admitted` rejects any family with `rows == 0`.
pub(crate) fn admitted(
    text: &str,
    head: &str,
    blobs: &[(&str, &str)],
    families: &[Family],
) -> Result<Object, String> {
    let document = match json::parse_unique(text) {
        Ok(Value::Object(document)) => document,
        Ok(_) => return Err("the document is no object".to_owned()),
        Err(error) => return Err(format!("the document does not parse: {error}")),
    };
    let Some(Value::Object(named)) = document.get(head) else {
        return Err(format!("the document lacks its head {head}"));
    };
    held(named, blobs)?;
    if document.len() != families.len() + 1 {
        return Err("the document holds another count of families".to_owned());
    }
    for family in families {
        let rows: Vec<&Value> = match document.get(family.name) {
            Some(Value::Array(rows)) => rows.iter().collect(),
            Some(Value::Object(rows)) => rows.iter().map(|(_, row)| row).collect(),
            _ => return Err(format!("the document lacks its family {}", family.name)),
        };
        if family.rows == 0 || rows.len() != family.rows {
            return Err(format!(
                "the family {} holds {} rows where {} are pinned",
                family.name,
                rows.len(),
                family.rows
            ));
        }
        for (at, row) in rows.into_iter().enumerate() {
            complete(family, at, row)?;
        }
    }
    Ok(document)
}

/// `rows_of` returns the rows of an admitted document's family that is an array of objects.
pub(crate) fn rows_of(document: &Object, family: &str) -> Vec<Object> {
    let Some(Value::Array(rows)) = document.get(family) else {
        panic!("the admitted document holds the array {family}");
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("a row of {family} is an object, not {other:?}"),
        })
        .collect()
}

pub(crate) fn output<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("the row lacks its recorded {name}"))
}

/// `stored` returns the bytes of the blob `path` names at [`COMMIT`], read by
/// `git --no-replace-objects cat-file blob` in the checkout that holds this crate.
fn stored(path: &str) -> Vec<u8> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut git = Command::new("git");
    git.args(["--no-replace-objects", "cat-file", "blob"])
        .arg(format!("{COMMIT}:{path}"))
        .current_dir(top);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let read = git.output().expect("git starts");
    assert!(
        read.status.success(),
        "{path} at {COMMIT}: {}",
        String::from_utf8_lossy(&read.stderr)
    );
    read.stdout
}

#[test]
fn each_pinned_blob_is_the_file_s_blob_at_the_pinned_commit() {
    for (path, blob) in SCRIPTS.iter().chain([&MANIFEST]) {
        let id = crate::red_green::tree::blob_id::<sha1::Sha1>(&stored(path));
        assert_eq!(id, *blob, "{path}");
    }
}

const FAMILIES: [Family; 2] = [
    Family {
        name: "named",
        rows: 2,
        outputs: &["result"],
    },
    Family {
        name: "listed",
        rows: 1,
        outputs: &["code", "answer"],
    },
];

fn sample() -> Object {
    let head = format!(
        r#"{{"commit": "{COMMIT}", "interpreter": "{INTERPRETER}", "machine": "aarch64",
            "command": "python3 -I -B recorder.py", "recorder": "git --no-replace-objects",
            "blobs": {{"{}": "{}"}}, "in_source": {{"a value": "a reason"}}}}"#,
        MANIFEST.0, MANIFEST.1
    );
    let text = format!(
        r#"{{"head": {head}, "named": [{{"result": null}}, {{"result": 1}}],
            "listed": {{"only": [0, "said"]}}}}"#
    );
    match json::parse(&text) {
        Ok(Value::Object(document)) => document,
        other => panic!("the sample is an object, not {other:?}"),
    }
}

fn judged(document: &Object) -> Result<Object, String> {
    let text = json::text(&Value::Object(document.clone()));
    admitted(&text, "head", &[MANIFEST], &FAMILIES)
}

fn head_with(member: &str, value: Option<Value>) -> Object {
    let mut document = sample();
    let Some(Value::Object(head)) = document.get_mut("head") else {
        panic!("the sample holds its head");
    };
    match value {
        Some(value) => head.insert(member, value),
        None => drop(head.remove(member)),
    }
    document
}

#[test]
fn a_document_of_the_pinned_provenance_with_every_pinned_row_is_admitted() {
    assert_eq!(judged(&sample()), Ok(sample()));
}

#[test]
fn another_provenance_is_refused() {
    let zeros = || Value::String("0".repeat(40).into());
    for member in ["commit", "interpreter", "recorder", "blobs"] {
        assert!(judged(&head_with(member, None)).is_err(), "{member}");
        assert!(
            judged(&head_with(member, Some(zeros()))).is_err(),
            "{member}"
        );
    }
    for member in ["machine", "command"] {
        assert!(judged(&head_with(member, None)).is_err(), "{member}");
        let empty = Value::String(String::new().into());
        assert!(judged(&head_with(member, Some(empty))).is_err(), "{member}");
    }
    let mut blobs = Object::new();
    blobs.insert(MANIFEST.0, zeros());
    let other = head_with("blobs", Some(Value::Object(blobs.clone())));
    assert_eq!(
        judged(&other),
        Err(format!("the head names another blob of {}", MANIFEST.0))
    );
    blobs.insert(MANIFEST.0, Value::String(MANIFEST.1.into()));
    blobs.insert(SCRIPTS[0].0, Value::String(SCRIPTS[0].1.into()));
    assert!(judged(&head_with("blobs", Some(Value::Object(blobs)))).is_err());
    assert!(judged(&head_with("in_source", Some(Value::Null))).is_err());
    let mut document = sample();
    document.remove("head");
    assert!(judged(&document).is_err());
}

#[test]
fn a_missing_row_a_missing_output_and_a_family_of_no_row_are_refused() {
    let parse = |text: &str| json::parse(text).expect("the member is JSON");
    let with = |family: &str, rows: &str| {
        let mut document = sample();
        document.insert(family, parse(rows));
        judged(&document)
    };
    assert_eq!(
        with("named", r#"[{"result": null}]"#),
        Err("the family named holds 1 rows where 2 are pinned".to_owned())
    );
    assert!(with("named", "[]").is_err());
    assert!(with("listed", "{}").is_err());
    assert_eq!(
        with("named", r#"[{"result": null}, {}]"#),
        Err("row 1 of named lacks its result".to_owned())
    );
    assert_eq!(
        with("listed", r#"{"only": [0]}"#),
        Err("row 0 of listed lacks its answer".to_owned())
    );
    assert!(with("listed", r#"{"only": [0, "said", 1]}"#).is_err());
    assert!(with("listed", r#"{"only": 7}"#).is_err());
    assert!(with("unpinned", "[]").is_err());
    let mut document = sample();
    document.remove("listed");
    assert!(judged(&document).is_err());
    let none = [Family {
        name: "named",
        rows: 0,
        outputs: &[],
    }];
    let mut document = sample();
    document.remove("listed");
    document.insert("named", parse("[]"));
    let text = json::text(&Value::Object(document));
    assert_eq!(
        admitted(&text, "head", &[MANIFEST], &none),
        Err("the family named holds 0 rows where 0 are pinned".to_owned())
    );
    let twice = json::text(&Value::Object(sample())).replace("\"listed\"", "\"named\"");
    assert!(admitted(&twice, "head", &[MANIFEST], &FAMILIES).is_err());
}
