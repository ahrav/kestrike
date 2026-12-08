//! `files_recorded.json` records the frozen `scripts/judge-verus.py` answers for cited Rust files and
//! the tool's results with that judge. The replay checks the Rust readers and the built tool against
//! those records.
//!
//! Each row of `rows` holds its own bytes. [`replayed`] plants them in a tree of its own, reads the
//! file with `rust_text::source_text`, `code_text` and `masked_literals`, starts the tool on the tree
//! as its launcher does, and compares the answer, both streams, the exit status and the files the run
//! changed with the row. A row with `stated` records both the judge's results and the expected Rust
//! results for declared differences. The replay requires Rust to match the latter. Each row of
//! `registry` names a file of the checkout's registry by its blob, with the digests of the judge's two
//! texts. The replay checks the row when the checkout's object store holds the blob.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{Integer, Object, Value};
use kestrike_tools::rust_text::{self, Unreadable};
use kestrike_tools::text::Text;

use super::support::{FILES, REGISTRY, Tree, declared_models, list, member, object, os, string};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// `JUDGE` pairs the judge script's path with the Git blob ID used to record the rows.
const JUDGE: (&str, &str) = (
    "scripts/judge-verus.py",
    "d6910c58708ad5207449b7c8a6c921ebf93de044",
);
/// `LEXER` pairs the path of the script the judge loads with the Git blob ID used to record the rows.
const LEXER: (&str, &str) = (
    "scripts/judge-rc11.py",
    "760007728e15658de02779c576dee08de4b85a9a",
);
const RELEASE: &str = "3.9.25";
const ROWS: usize = 71;
const REGISTRY_FILES: usize = 44;

/// `Counts` tallies generated input rows, registry files the replay checked, and registry files it
/// passed over because the object store lacks their blob.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    rows: usize,
    registry: usize,
    passed_over: usize,
}

fn pairs<const N: usize>(items: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in items {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn field<'a>(row: &'a Value, name: &str, key: &str) -> Result<&'a Value, String> {
    match row {
        Value::Object(members) => members
            .get(key)
            .ok_or(format!("{name}: the row holds no {key}")),
        _ => Err(format!("{name}: the row is no object")),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        _ => panic!("a recorded text"),
    }
}

/// `printed` formats each string in `value` as the tool does, rendering a lone surrogate as a
/// `\udcXX` escape. Rust readers use that form for a byte outside UTF-8.
fn printed(value: &Value) -> Value {
    match value {
        Value::String(text) => string(&text.to_string()),
        Value::Object(members) => Value::Object({
            let mut shown = Object::new();
            for (key, item) in members.iter() {
                shown.insert(key.clone(), printed(item));
            }
            shown
        }),
        Value::Array(items) => Value::Array(items.iter().map(printed).collect()),
        other => other.clone(),
    }
}

/// `provenance` requires a 40-byte commit string, Python `RELEASE`, and the `JUDGE` and `LEXER` blob
/// IDs. Recorded and actual row counts must match `ROWS` and `REGISTRY_FILES`.
fn provenance(document: &Value) -> Result<(), String> {
    let head = field(document, "the head", "recorded")?;
    match field(head, "the head", "commit")? {
        Value::String(text) if text.to_string().len() == 40 => {}
        other => return Err(format!("the head's commit is no commit: {other:?}")),
    }
    if *field(head, "the head", "python")? != string(RELEASE) {
        return Err(format!("the rows are not of Python {RELEASE}"));
    }
    let blobs = pairs([(JUDGE.0, string(JUDGE.1)), (LEXER.0, string(LEXER.1))]);
    if *field(head, "the head", "blobs")? != blobs {
        return Err("the rows are not of the frozen judge's blobs".to_owned());
    }
    let count = |key: &str, held: usize, expected: usize| {
        let named = field(field(head, "the head", "count")?, "the head", key)?;
        if *named == Value::Integer(Integer::from(held)) && held == expected {
            Ok(())
        } else {
            Err(format!(
                "the document holds {held} of {expected} entries of {key}, and its head names {named:?}"
            ))
        }
    };
    count("rows", list(document, "rows").len(), ROWS)?;
    count("registry", list(document, "registry").len(), REGISTRY_FILES)
}

fn failed(class: &str, text: &str) -> Value {
    let raised = pairs([
        ("kind", string("exception")),
        ("class", string(class)),
        ("text", string(text)),
    ]);
    pairs([("step", string("read")), ("failed", raised)])
}

/// `answered` returns the row's `answer` for `path`. On success, `ok` holds `code` and `masked`.
/// `answered` maps `EACCES` to `PermissionError` and every other I/O error to `OSError`. It maps
/// `NotUtf8` and `code_text` errors to the judge's class `Refusal`.
fn answered(path: &Path, cited: &OsString) -> Value {
    let text = match rust_text::source_text(path) {
        Ok(text) => text,
        Err(Unreadable::Io(error)) => {
            let class = match error.error().raw_os_error() {
                Some(libc::EACCES) => "PermissionError",
                _ => "OSError",
            };
            return failed(class, &error.to_string());
        }
        Err(Unreadable::NotUtf8(refusal)) => return failed("Refusal", &refusal.to_string()),
    };
    match rust_text::code_text(&text, Path::new(cited)) {
        Ok(code) => {
            let masked = string(&rust_text::masked_literals(&code));
            pairs([("ok", pairs([("code", string(&code)), ("masked", masked)]))])
        }
        Err(open) => failed("Refusal", &open.to_string()),
    }
}

type Listing = BTreeMap<OsString, (u32, u64, i64, i64, Option<OsString>)>;

/// `listing` records descendants of `under` in `found` by path relative to `top`. Each value holds
/// the mode including file type, size, modification-time seconds and nanoseconds, and a link's
/// target.
fn listing(top: &Path, under: &Path, found: &mut Listing) {
    for entry in fs::read_dir(under).expect("the tree lists") {
        let path = entry.expect("the tree lists").path();
        let status = fs::symlink_metadata(&path).expect("the entry's status reads");
        let target = status.is_symlink().then(|| {
            fs::read_link(&path)
                .expect("the link reads")
                .into_os_string()
        });
        let name = path.strip_prefix(top).expect("an entry of the tree");
        found.insert(
            name.as_os_str().to_owned(),
            (
                status.mode(),
                status.size(),
                status.mtime(),
                status.mtime_nsec(),
                target,
            ),
        );
        if status.is_dir() {
            listing(top, &path, found);
        }
    }
}

fn listed(top: &Path) -> Listing {
    let mut found = Listing::new();
    listing(top, top, &mut found);
    found
}

/// `changed` returns the sorted, unique names of added, removed, or modified entries.
fn changed(before: &Listing, after: &Listing) -> Value {
    let names = before.keys().chain(after.keys());
    let moved: std::collections::BTreeSet<&OsString> = names
        .filter(|name| before.get(*name) != after.get(*name))
        .collect();
    Value::Array(
        moved
            .into_iter()
            .map(|name| Value::String(Text::from_os(name)))
            .collect(),
    )
}

/// `planted` makes the row's tree: the declared model, a registry whose row `CAbandon` holds the
/// row's anchors, the row's file with its mode, and its links. Each anchor's `path` defaults to the
/// row's `cited` value.
fn planted(row: &Value, name: &str) -> Result<Tree, String> {
    let mut tree = Tree::new("replay");
    let (models, registry) = declared_models("crates/planted/item.rs", "fn braces(");
    for (path, model) in models {
        fs::write(tree.path(&path), model).expect("the model is written");
    }
    fs::write(tree.path(REGISTRY), registry).expect("the registry is written");
    let cited = field(row, name, "cited")?.clone();
    let anchors = list(row, "anchors").iter().map(|anchor| {
        let mut held = Object::new();
        held.insert("path", cited.clone());
        let Value::Object(members) = anchor else {
            panic!("{name}: an anchor is an object");
        };
        for (key, value) in members.iter() {
            held.insert(key.clone(), value.clone());
        }
        Value::Object(held)
    });
    let anchors = Value::Array(anchors.collect());
    tree.change_row("CAbandon", |rows, at| {
        object(&mut rows[at]).insert("anchors", anchors);
    });
    tree.file(name);
    let file = tree.root.join(os(field(row, name, "resolved")?));
    let Value::Integer(mode) = field(row, name, "mode")? else {
        return Err(format!("{name}: the row's mode is no integer"));
    };
    let mode: u32 = mode.to_string().parse().expect("a file mode");
    fs::set_permissions(&file, fs::Permissions::from_mode(mode)).expect("the mode is set");
    for link in list(row, "links") {
        let Value::Array(pair) = link else {
            panic!("{name}: a link is a pair");
        };
        symlink(os(&pair[1]), tree.root.join(os(&pair[0]))).expect("the link is made");
    }
    Ok(tree)
}

/// `ran` starts the tool on the tree as the launcher starts it and returns its two streams and its
/// exit status, with the tree's root written as `<root>`.
fn ran(tree: &Tree) -> Value {
    let output = Command::new(BINARY)
        .arg(&tree.scratch.0)
        .args(["model-links", "check", "--root"])
        .arg(&tree.root)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("the tool starts");
    let root = tree.root.to_str().expect("a scratch path is text");
    let stream = |bytes: &[u8]| {
        let text = std::str::from_utf8(bytes).expect("the tool prints text");
        string(&text.replace(root, "<root>"))
    };
    let exit = output.status.code().expect("the tool exits");
    let exit = usize::try_from(exit).expect("an exit status is no negative number");
    pairs([
        ("stdout", stream(&output.stdout)),
        ("stderr", stream(&output.stderr)),
        ("exit", Value::Integer(Integer::from(exit))),
    ])
}

/// `row_replayed` compares one row with the Rust readers and the tool.
///
/// # Errors
///
/// A row without one of its outputs, a result that differs from the row's, and the row of an
/// unreadable file where the process opens a file of mode 0, as a privileged one does.
fn row_replayed(row: &Value) -> Result<(), String> {
    let name = shown(member(row, "name"));
    let name = name.as_str();
    for output in ["answer", "child", "tool", "written"] {
        field(row, name, output)?;
    }
    let quiet = pairs([
        ("output", string("")),
        ("exit", Value::Integer(Integer::from(0_usize))),
    ]);
    if *member(row, "child") != quiet {
        return Err(format!("{name}: the judge's child printed or failed"));
    }
    let stated = field(row, name, "stated").ok();
    let expected = |key: &str| match stated {
        Some(stated) => field(stated, name, key),
        None => Ok(member(row, key)),
    };
    if let Some(stated) = stated
        && ["answer", "tool"]
            .into_iter()
            .all(|key| stated_equal(stated, row, key))
    {
        return Err(format!("{name}: the row states no difference"));
    }
    let tree = planted(row, name)?;
    let file = tree.root.join(os(member(row, "resolved")));
    if *member(row, "mode") == Value::Integer(Integer::from(0_usize))
        && fs::File::open(&file).is_ok()
    {
        return Err(format!(
            "{name}: this process opens a file of mode 0, so the row of an unreadable file cannot run"
        ));
    }
    let root = tree.root.to_str().expect("a scratch path is text");
    let answer = unrooted(&answered(&file, &os(member(row, "cited"))), root);
    if answer != printed(expected("answer")?) {
        return Err(format!(
            "{name}: rust_text gives {answer:?}, and the row holds {:?}",
            expected("answer")?
        ));
    }
    let before = listed(&tree.scratch.0);
    let tool = ran(&tree);
    let written = changed(&before, &listed(&tree.scratch.0));
    if tool != *expected("tool")? {
        return Err(format!(
            "{name}: the tool gives {tool:?}, and the row holds {:?}",
            expected("tool")?
        ));
    }
    if written != *member(row, "written") {
        return Err(format!("{name}: the tool's run changed {written:?}"));
    }
    Ok(())
}

fn stated_equal(stated: &Value, row: &Value, key: &str) -> bool {
    match stated {
        Value::Object(members) => members.get(key) == Some(member(row, key)),
        _ => false,
    }
}

/// `unrooted` replaces `root` with `<root>` in string values, recursing through object values and
/// preserving keys and arrays.
fn unrooted(value: &Value, root: &str) -> Value {
    match value {
        Value::String(text) => string(&text.to_string().replace(root, "<root>")),
        Value::Object(members) => Value::Object({
            let mut held = Object::new();
            for (key, item) in members.iter() {
                held.insert(key.clone(), unrooted(item, root));
            }
            held
        }),
        other => other.clone(),
    }
}

fn git(words: &[&str]) -> std::process::Output {
    Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(words)
        .stdin(Stdio::null())
        .output()
        .expect("git starts")
}

/// `file_replayed` compares the row's `code` and `masked` digests with digests of the corresponding
/// texts the Rust readers produce for the row's blob. It returns `false` where `git cat-file -e`
/// exits 1, which is its answer for a blob the object store lacks.
fn file_replayed(row: &Value) -> Result<bool, String> {
    let path = shown(field(row, "a registry row", "path")?);
    for output in ["blob", "code", "masked"] {
        field(row, &path, output)?;
    }
    let id = shown(member(row, "blob"));
    match git(&["cat-file", "-e", &id]).status.code() {
        Some(0) => {}
        Some(1) => return Ok(false),
        other => return Err(format!("{path}: git cat-file -e exits {other:?}")),
    }
    let held = git(&["cat-file", "blob", &id]);
    if !held.status.success() {
        return Err(format!(
            "{path}: git cat-file blob exits {:?}",
            held.status.code()
        ));
    }
    let named = Path::new(&path);
    let text = rust_text::source_decoded(named, held.stdout).map_err(|error| error.to_string())?;
    let code = rust_text::code_text(&text, named).map_err(|error| error.to_string())?;
    let masked = rust_text::masked_literals(&code);
    for (key, text) in [("code", &code), ("masked", &masked)] {
        let digest = kestrike_tools::python::hexdigest(text.as_bytes());
        if string(&digest) != *member(row, key) {
            return Err(format!(
                "{path}: rust_text gives another {key} text than the judge's"
            ));
        }
    }
    Ok(true)
}

/// `replayed` counts completed `rows`, completed registry rows, and registry rows skipped because
/// their blobs are missing.
///
/// # Errors
///
/// `replayed` returns the first error it encounters: a provenance or count mismatch in the head, a
/// row missing a required output, a Rust result that differs from the row's, a run that changed a
/// file, and a document none of whose registry rows ran.
fn replayed(document: &Value) -> Result<Counts, String> {
    provenance(document)?;
    let mut counts = Counts {
        rows: 0,
        registry: 0,
        passed_over: 0,
    };
    for row in list(document, "rows") {
        row_replayed(row)?;
        counts.rows += 1;
    }
    for row in list(document, "registry") {
        if file_replayed(row)? {
            counts.registry += 1;
        } else {
            counts.passed_over += 1;
        }
    }
    if counts.registry == 0 {
        return Err("the replay ran no row of the checkout's registry".to_owned());
    }
    Ok(counts)
}

#[test]
fn the_readers_and_the_tool_give_the_frozen_judge_s_results_on_every_recorded_row() {
    let counts = replayed(&FILES).unwrap_or_else(|refusal| panic!("{refusal}"));
    println!(
        "the replay passed over {} of {REGISTRY_FILES} registry rows, whose blobs the object store \
         lacks",
        counts.passed_over
    );
    assert_eq!(
        (counts.rows, counts.registry + counts.passed_over),
        (ROWS, REGISTRY_FILES)
    );
}

type Damage = Box<dyn Fn(&mut Value)>;

fn items<'a>(document: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    match object(document).get_mut(key) {
        Some(Value::Array(items)) => items,
        _ => panic!("{key} is a list"),
    }
}

fn row<'a>(document: &'a mut Value, name: &str) -> &'a mut Object {
    let rows = items(document, "rows");
    let at = rows
        .iter()
        .position(|row| *member(row, "name") == string(name))
        .unwrap_or_else(|| panic!("no row {name}"));
    object(&mut rows[at])
}

fn head(document: &mut Value) -> &mut Object {
    match object(document).get_mut("recorded") {
        Some(head) => object(head),
        None => panic!("the document holds a head"),
    }
}

/// Each mutation must produce its expected refusal message.
#[test]
fn the_replay_refuses_a_damaged_document() {
    let zeros = || string(&"0".repeat(40));
    let tool_of = |name: &str| {
        let found = list(&FILES, "rows")
            .iter()
            .find(|row| *member(row, "name") == string(name));
        member(found.expect("the row stands"), "tool").clone()
    };
    let refusal = tool_of("file-repeated");
    let pass = tool_of("file-item");
    assert_ne!(refusal, pass, "the two verdicts differ");
    let damages: [(&str, Damage); 14] = [
        (
            "70 of 71 entries of rows",
            Box::new(|d| drop(items(d, "rows").pop())),
        ),
        (
            "0 of 71 entries of rows",
            Box::new(|d| {
                items(d, "rows").clear();
                let count = head(d).get_mut("count").expect("the head counts");
                object(count).insert("rows", Value::Integer(Integer::from(0_usize)));
            }),
        ),
        (
            "file-item: the row holds no answer",
            Box::new(|d| drop(row(d, "file-item").remove("answer"))),
        ),
        (
            "file-item: the row holds no tool",
            Box::new(|d| drop(row(d, "file-item").remove("tool"))),
        ),
        (
            "file-item: the row holds no written",
            Box::new(|d| drop(row(d, "file-item").remove("written"))),
        ),
        (
            "the rows are not of Python 3.9.25",
            Box::new(|d| head(d).insert("python", string("3.13.1"))),
        ),
        (
            "the rows are not of the frozen judge's blobs",
            Box::new(move |d| {
                let blobs = head(d).get_mut("blobs").expect("the head names blobs");
                object(blobs).insert(JUDGE.0, zeros());
            }),
        ),
        (
            "file-item: the tool gives",
            Box::new(move |d| row(d, "file-item").insert("tool", refusal.clone())),
        ),
        (
            "file-unclosed: the tool gives",
            Box::new(move |d| row(d, "file-unclosed").insert("tool", pass.clone())),
        ),
        (
            "file-overlapping: rust_text gives",
            Box::new(|d| {
                let answer = pairs([("code", string("fn aab() {}\n")), ("masked", string(""))]);
                row(d, "file-overlapping").insert("answer", pairs([("ok", answer)]));
            }),
        ),
        (
            "file-item: the tool's run changed",
            Box::new(|d| {
                let written = Value::Array(vec![string("root/tla/Lifecycle.tla")]);
                row(d, "file-item").insert("written", written);
            }),
        ),
        (
            "the replay ran no row of the checkout's registry",
            Box::new(|d| {
                for file in items(d, "registry") {
                    object(file).insert("blob", string(&"0".repeat(40)));
                }
            }),
        ),
        (
            "rust_text gives another code text than the judge's",
            Box::new(|d| object(&mut items(d, "registry")[0]).insert("code", string("0"))),
        ),
        (
            "file-item: the row states no difference",
            Box::new(|d| {
                let row = row(d, "file-item");
                let same = pairs([
                    ("letter", string("u")),
                    ("answer", row.get("answer").expect("an answer").clone()),
                    ("tool", row.get("tool").expect("a tool result").clone()),
                ]);
                row.insert("stated", same);
            }),
        ),
    ];
    for (sentence, damage) in damages {
        let mut document = FILES.clone();
        damage(&mut document);
        let refused = replayed(&document).expect_err(sentence);
        assert!(refused.contains(sentence), "{sentence:?} in {refused:?}");
    }
}
