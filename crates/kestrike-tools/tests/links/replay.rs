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

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{Integer, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::rust_text::{self, Unreadable};
use kestrike_tools::text::Text;

use super::support::{
    FILES, REGISTRY, Tree, add_sites, anchors, declared_models, list, member, object, os, string,
};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// `COMMIT` is the commit whose judge and registry the rows were recorded from.
const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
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
/// `TOOL` pairs the commit of the tool that started the judge with the Git blob ID of the question
/// text at `QUESTION` in that commit.
const TOOL: (&str, &str) = (
    "2d2902177aa133100f0c21c09d4ae834a63c402f",
    "78589b3bdc7bfca4cebbcfa8eb9fba35f172772c",
);
const QUESTION: &str = "crates/kestrike-tools/src/links/question.rs";
const RELEASE: &str = "3.9.25";
const ROWS: usize = 76;
const REGISTRY_FILES: usize = 44;

/// `STATED` names each row that records a declared difference, with its letter: `u` for the words
/// behind `is not UTF-8: `, `o` for the words of an operating-system error, and `w` for a letter
/// or a number that Unicode assigned after version 13.0 directly ahead of a raw literal's prefix
/// or of a raw identifier's `r#`.
const STATED: [(&str, &str); 10] = [
    ("file-undecoded", "u"),
    ("file-unreadable", "o"),
    ("file-bytes-name-undecoded", "u"),
    ("file-undecoded-at-its-end", "u"),
    ("file-later-letter-raw-0", "w"),
    ("file-later-letter-raw-1", "w"),
    ("file-later-digit-raw-0", "w"),
    ("file-later-digit-raw-1", "w"),
    ("file-later-letter-raw-name-0", "w"),
    ("file-later-letter-raw-name-1", "w"),
];

/// `RULES` names one refusing row for each rule of the check that reads a cited Rust file's text,
/// with words of the judge's refusal in the tool's standard error.
const RULES: [(&str, &str); 7] = [
    ("file-unreadable", " cannot be read: [Errno 13] "),
    ("file-undecoded", " is not UTF-8: "),
    ("file-unclosed", " opens a block comment that never closes"),
    ("file-comment", " occurs 0 times in "),
    ("file-repeated", " occurs 2 times in "),
    ("file-body-14", " carries a digest but has no item body: "),
    (
        "file-edited",
        " changed; read it and the row, then record its current digest ",
    ),
];

fn pairs<const N: usize>(items: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in items {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn count(value: usize) -> Value {
    Value::Integer(Integer::from(value))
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
        other => format!("{other:?}"),
    }
}
/// `texts` rewrites each string in `value` with `each`, which takes the string as the tool prints
/// it: a lone surrogate as a `\udcXX` escape, the form Rust readers use for a byte outside UTF-8.
fn texts(value: &Value, each: &dyn Fn(String) -> String) -> Value {
    match value {
        Value::String(text) => string(&each(text.to_string())),
        Value::Object(members) => Value::Object({
            let mut held = Object::new();
            for (key, item) in members.iter() {
                held.insert(key.clone(), texts(item, each));
            }
            held
        }),
        Value::Array(items) => Value::Array(items.iter().map(|item| texts(item, each)).collect()),
        other => other.clone(),
    }
}

/// `provenance` requires the head's `commit`, `python`, `blobs`, `tool` and `count` to equal the
/// constants of this file, and the document's two lists to hold `ROWS` and `REGISTRY_FILES` entries.
fn provenance(document: &Value) -> Result<(), String> {
    let head = field(document, "the head", "recorded")?;
    let expected = [
        ("commit", string(COMMIT)),
        ("python", string(RELEASE)),
        (
            "blobs",
            pairs([(JUDGE.0, string(JUDGE.1)), (LEXER.0, string(LEXER.1))]),
        ),
        (
            "tool",
            pairs([("commit", string(TOOL.0)), (QUESTION, string(TOOL.1))]),
        ),
        (
            "count",
            pairs([("rows", count(ROWS)), ("registry", count(REGISTRY_FILES))]),
        ),
    ];
    for (key, value) in expected {
        let held = field(head, "the head", key)?;
        if *held != value {
            return Err(format!(
                "the head's {key} is {held:?}, and the replay holds {value:?}"
            ));
        }
    }
    for (key, expected) in [("rows", ROWS), ("registry", REGISTRY_FILES)] {
        let held = list(document, key).len();
        if held != expected {
            return Err(format!(
                "the document holds {held} of {expected} entries of {key}"
            ));
        }
    }
    Ok(())
}

/// `corpus` requires each row's name once, the rows with `stated` to be those of `STATED` with
/// their letters, and each row of `RULES` to record a refusal with exit 2 and the rule's words.
fn corpus(document: &Value) -> Result<(), String> {
    let rows = list(document, "rows");
    let mut seen = BTreeSet::new();
    let mut stated = Vec::new();
    for row in rows {
        let name = shown(field(row, "a row", "name")?);
        if let Ok(difference) = field(row, &name, "stated") {
            stated.push((name.clone(), shown(field(difference, &name, "letter")?)));
        }
        if !seen.insert(name.clone()) {
            return Err(format!("{name}: two rows hold this name"));
        }
    }
    let declared = STATED.map(|(name, letter)| (name.to_owned(), letter.to_owned()));
    if stated != declared {
        return Err(format!("the rows that state a difference are {stated:?}"));
    }
    for (name, words) in RULES {
        let row = rows
            .iter()
            .find(|row| *member(row, "name") == string(name))
            .ok_or(format!("{name}: the rule's refusing row is missing"))?;
        let tool = field(row, name, "tool")?;
        let refused = *field(tool, name, "exit")? == count(2)
            && shown(field(tool, name, "stderr")?).contains(words);
        if !refused {
            return Err(format!(
                "{name}: the judge's result is no refusal by {words:?}"
            ));
        }
    }
    Ok(())
}
/// The results the Rust side must give for a row.
struct Wanted<'a> {
    answer: &'a Value,
    tool: &'a Value,
    written: &'a Value,
}

fn class(answer: &Value) -> Option<&Value> {
    field(field(answer, "", "failed").ok()?, "", "class").ok()
}

/// `wanted` takes the judge's results of `row`, or the pair under `stated` where the row has one.
///
/// # Errors
///
/// A row without `answer`, `child`, `tool` or `written`; a `child` that printed or exited other than
/// 0; a `stated` pair equal to the judge's; and a `stated` pair of the letter `u` or `o` whose exit
/// status, standard output, error class or standard error up to the letter's marker differs from the
/// judge's.
fn wanted<'a>(row: &'a Value, name: &str) -> Result<Wanted<'a>, String> {
    let [answer, child, tool, written] =
        ["answer", "child", "tool", "written"].map(|key| field(row, name, key));
    let (answer, child, tool, written) = (answer?, child?, tool?, written?);
    if *child != pairs([("output", string("")), ("exit", count(0))]) {
        return Err(format!("{name}: the judge's child printed or failed"));
    }
    let Ok(stated) = field(row, name, "stated") else {
        return Ok(Wanted {
            answer,
            tool,
            written,
        });
    };
    let ours = Wanted {
        answer: field(stated, name, "answer")?,
        tool: field(stated, name, "tool")?,
        written,
    };
    if ours.answer == answer && ours.tool == tool {
        return Err(format!("{name}: the row states no difference"));
    }
    let letter = shown(field(stated, name, "letter")?);
    let marker = match letter.as_str() {
        "u" => " is not UTF-8: ",
        "o" => " cannot be read: ",
        _ => return Ok(ours),
    };
    let head = |tool: &Value| {
        let printed = shown(field(tool, name, "stderr").ok()?);
        Some(printed.split_once(marker)?.0.to_owned())
    };
    let same = |key: &str| field(ours.tool, name, key).ok() == field(tool, name, key).ok();
    let narrow = same("exit")
        && same("stdout")
        && head(tool).is_some()
        && head(ours.tool) == head(tool)
        && class(answer).is_some()
        && class(ours.answer) == class(answer);
    if narrow {
        Ok(ours)
    } else {
        Err(format!(
            "{name}: the stated difference {letter} changes more than the words behind {marker:?}"
        ))
    }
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
/// `NotUtf8` and `code_text` errors to the judge's class `Refusal`, and names the cited path in the
/// diagnostic for an unclosed block comment.
fn answered(path: &Path, cited: &Value) -> Value {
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
    match rust_text::code_text(&text, path) {
        Ok(code) => {
            let masked = string(&rust_text::masked_literals(&code));
            pairs([("ok", pairs([("code", string(&code)), ("masked", masked)]))])
        }
        Err(open) => failed(
            "Refusal",
            &format!(
                "{}:{} opens a block comment that never closes",
                shown(cited),
                open.line()
            ),
        ),
    }
}
type Entry = (u32, u64, u64, i64, i64, Option<OsString>, Option<String>);
type Listing = BTreeMap<OsString, Entry>;

/// `listing` records descendants of `under` in `found` by path relative to `top`. Each value holds
/// the mode including file type, size, inode number, modification-time seconds and nanoseconds, a
/// link's target, and the SHA-256 of a regular file's bytes where the process can read them.
fn listing(top: &Path, under: &Path, found: &mut Listing) {
    for entry in fs::read_dir(under).expect("the tree lists") {
        let path = entry.expect("the tree lists").path();
        let status = fs::symlink_metadata(&path).expect("the entry's status reads");
        let target = status.is_symlink().then(|| {
            fs::read_link(&path)
                .expect("the link reads")
                .into_os_string()
        });
        let digest = status
            .is_file()
            .then(|| fs::read(&path).ok())
            .flatten()
            .map(|bytes| hexdigest(&bytes));
        let name = path.strip_prefix(top).expect("an entry of the tree");
        found.insert(
            name.as_os_str().to_owned(),
            (
                status.mode(),
                status.size(),
                status.ino(),
                status.mtime(),
                status.mtime_nsec(),
                target,
                digest,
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
    let moved: BTreeSet<&OsString> = names
        .filter(|name| before.get(*name) != after.get(*name))
        .collect();
    Value::Array(
        moved
            .into_iter()
            .map(|name| Value::String(Text::from_os(name)))
            .collect(),
    )
}

/// `planted` makes the row's tree: the declared models, a registry whose row `CAbandon` holds the
/// row's anchors ahead of its anchor on the model, the row's file with its mode, and its links. Each anchor
/// of the row takes the row's `cited` value as its `path`, so the tool reads the file whose reader answer
/// the replay compares.
///
/// # Errors
///
/// `planted` returns `Err` if an anchor is not an object, an anchor already contains `path`, or
/// `mode` is not an integer.
fn planted(row: &Value, name: &str) -> Result<Tree, String> {
    let mut tree = Tree::new("replay");
    let (models, registry) =
        declared_models("crates/planted/item.rs", "fn braces(", Some("CAbandon"));
    for (path, model) in models {
        fs::write(tree.path(&path), model).expect("the model is written");
    }
    fs::write(tree.path(REGISTRY), registry).expect("the registry is written");
    let cited = field(row, name, "cited")?.clone();
    let mut sites = Vec::new();
    for anchor in list(row, "anchors") {
        let Value::Object(members) = anchor else {
            return Err(format!("{name}: an anchor is no object"));
        };
        if members.get("path").is_some() {
            return Err(format!(
                "{name}: an anchor holds a path beside the row's cited file"
            ));
        }
        let mut held = Object::new();
        held.insert("path", cited.clone());
        for (key, value) in members.iter() {
            held.insert(key.clone(), value.clone());
        }
        sites.push(Value::Object(held));
    }
    tree.change_row("CAbandon", |rows, at| {
        let row = object(&mut rows[at]);
        let held = anchors(row);
        held.drain(..held.len() - 1);
        add_sites(row, sites);
    });
    tree.plant(row);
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
        ("exit", count(exit)),
    ])
}

/// `row_replayed` compares one row with the Rust readers and the tool.
///
/// # Errors
///
/// `row_replayed` propagates errors from [`wanted`] and [`planted`]. It returns an error if the
/// reader answer, tool result or list of changed files differs from the row's expected value, or if
/// the row specifies mode 0 and the process opens the file anyway, as a privileged one does.
fn row_replayed(row: &Value) -> Result<(), String> {
    let name = shown(field(row, "a row", "name")?);
    let name = name.as_str();
    let wanted = wanted(row, name)?;
    let tree = planted(row, name)?;
    let file = tree.root.join(os(field(row, name, "resolved")?));
    if *field(row, name, "mode")? == count(0) && fs::File::open(&file).is_ok() {
        return Err(format!(
            "{name}: this process opens a file of mode 0, so the row of an unreadable file cannot run"
        ));
    }
    let root = tree.root.to_str().expect("a scratch path is text");
    let answer = answered(&file, field(row, name, "cited")?);
    let answer = texts(&answer, &|text| text.replace(root, "<root>"));
    if answer != texts(wanted.answer, &|text| text) {
        return Err(format!(
            "{name}: rust_text gives {answer:?}, and the row holds {:?}",
            wanted.answer
        ));
    }
    let before = listed(&tree.scratch.0);
    let tool = ran(&tree);
    let written = changed(&before, &listed(&tree.scratch.0));
    if tool != *wanted.tool {
        return Err(format!(
            "{name}: the tool gives {tool:?}, and the row holds {:?}",
            wanted.tool
        ));
    }
    if written != *wanted.written {
        return Err(format!("{name}: the tool's run changed {written:?}"));
    }
    Ok(())
}

/// `git_with` builds a Git command on the checkout whose environment is `inherited` less each
/// variable whose name starts with `GIT_`, plus `GIT_NO_LAZY_FETCH=1`. The command reads the
/// checkout's own object store and reports a blob that store lacks as absent.
fn git_with(inherited: impl Iterator<Item = (OsString, OsString)>, words: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(words)
        .env_clear()
        .envs(inherited.filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_")))
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(Stdio::null());
    command
}

fn git(words: &[&str]) -> std::process::Output {
    git_with(std::env::vars_os(), words)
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
        if string(&hexdigest(text.as_bytes())) != *member(row, key) {
            return Err(format!(
                "{path}: rust_text gives another {key} text than the judge's"
            ));
        }
    }
    Ok(true)
}
/// `replayed` runs each row and returns the count of registry rows skipped because their blobs are
/// missing.
///
/// # Errors
///
/// `replayed` returns the first error it encounters: from [`provenance`], [`corpus`],
/// [`row_replayed`] or [`file_replayed`], or that every registry row was skipped.
fn replayed(document: &Value) -> Result<usize, String> {
    provenance(document)?;
    corpus(document)?;
    for row in list(document, "rows") {
        row_replayed(row)?;
    }
    let mut passed_over = 0_usize;
    for row in list(document, "registry") {
        if !file_replayed(row)? {
            passed_over += 1;
        }
    }
    if passed_over == REGISTRY_FILES {
        return Err("the replay ran no row of the checkout's registry".to_owned());
    }
    Ok(passed_over)
}

#[test]
fn the_readers_and_the_tool_give_the_frozen_judge_s_results_on_every_recorded_row() {
    let passed_over = replayed(&FILES).unwrap_or_else(|refusal| panic!("{refusal}"));
    println!(
        "the replay passed over {passed_over} of {REGISTRY_FILES} registry rows, whose blobs the \
         object store lacks"
    );
}

/// A recorded row that lists no anchor leaves `CAbandon` its anchor on the model alone, and the tool gives
/// its refusal of that row.
#[test]
fn a_row_that_lists_no_anchor_reaches_the_tool() {
    let mut row = list(&FILES, "rows")[0].clone();
    object(&mut row).insert("anchors", Value::Array(Vec::new()));
    let tree = planted(&row, "no-anchor").expect("the row's tree is made");
    let expected = pairs([
        ("stdout", string("")),
        (
            "stderr",
            string(
                "model-links: tla/Lifecycle.tla action CAbandon: the row holds neither of an anchor and \
                 an abstraction text\n",
            ),
        ),
        ("exit", count(2)),
    ]);
    assert_eq!(ran(&tree), expected);
}

/// The rewrite keeps the file's length and inode, so on a coarse clock the digest alone separates
/// the first and third listings of that file when their timestamps match.
#[test]
fn the_listing_names_a_created_a_removed_and_a_rewritten_file() {
    let tree = Tree::new("listing");
    let top = &tree.scratch.0;
    let before = listed(top);
    assert_eq!(changed(&before, &listed(top)), Value::Array(Vec::new()));
    let rewritten = tree.path("tla/Lifecycle.tla");
    let mut bytes = fs::read(&rewritten).expect("the model reads");
    bytes[0] ^= 1;
    fs::write(&rewritten, bytes).expect("the model is written");
    fs::write(tree.path("docs/created.txt"), "one\n").expect("the file is written");
    fs::remove_file(tree.path("tla/Identity.tla")).expect("the file is removed");
    let Value::Array(names) = changed(&before, &listed(top)) else {
        panic!("the changed entries are a list");
    };
    for name in [
        "root/docs/created.txt",
        "root/tla/Identity.tla",
        "root/tla/Lifecycle.tla",
    ] {
        assert!(names.contains(&string(name)), "{name} in {names:?}");
    }
}
/// The unfiltered command serves as a control: its failure shows that the inherited Git variables
/// would redirect the tree lookup.
#[test]
fn the_replay_s_git_reads_the_checkout_under_inherited_git_variables() {
    let scratch = Tree::new("git");
    let elsewhere = scratch.scratch.0.join("elsewhere").into_os_string();
    let inherited = || {
        let made = ["GIT_DIR", "GIT_OBJECT_DIRECTORY"]
            .map(|name| (OsString::from(name), elsewhere.clone()))
            .into_iter();
        std::env::vars_os()
            .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_"))
            .chain(made)
    };
    let words = ["cat-file", "-e", "HEAD^{tree}"];
    let mut ours = git_with(inherited(), &words);
    let set: Vec<_> = ours
        .get_envs()
        .filter(|(name, _)| name.as_encoded_bytes().starts_with(b"GIT_"))
        .map(|(name, value)| (name.to_owned(), value.map(std::ffi::OsStr::to_owned)))
        .collect();
    assert_eq!(
        set,
        [(
            OsString::from("GIT_NO_LAZY_FETCH"),
            Some(OsString::from("1"))
        )]
    );
    let found = ours.stderr(Stdio::null()).status().expect("git starts");
    assert_eq!(found.code(), Some(0), "the helper reads the checkout");
    let mut whole = git_with(std::iter::empty(), &words);
    let lost = whole
        .envs(inherited())
        .stderr(Stdio::null())
        .status()
        .expect("git starts");
    assert_ne!(lost.code(), Some(0), "the made variables reach Git");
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

fn part<'a>(held: &'a mut Object, key: &str) -> &'a mut Object {
    object(held.get_mut(key).unwrap_or_else(|| panic!("no {key}")))
}

fn head(document: &mut Value) -> &mut Object {
    part(object(document), "recorded")
}

fn set(name: &'static str, key: &'static str, value: Value) -> Damage {
    Box::new(move |d| row(d, name).insert(key, value.clone()))
}

fn unset(name: &'static str, key: &'static str) -> Damage {
    Box::new(move |d| drop(row(d, name).remove(key)))
}

/// Each mutation must produce its expected refusal message.
#[test]
fn the_replay_refuses_a_damaged_document() {
    let zeros = string(&"0".repeat(40));
    let recorded = |name: &str, key: &str| {
        let mut document = FILES.clone();
        row(&mut document, name).get(key).expect("a member").clone()
    };
    let (pass, refusal) = (
        recorded("file-item", "tool"),
        recorded("file-repeated", "tool"),
    );
    assert_ne!(refusal, pass, "the two verdicts differ");
    let head_text = |key: &'static str, value: &'static str| -> Damage {
        Box::new(move |d| head(d).insert(key, string(value)))
    };
    let (judge, lexer, tool) = (zeros.clone(), zeros.clone(), zeros.clone());
    let blobs = zeros.clone();
    let other = pairs([("code", string("fn aab() {}\n")), ("masked", string(""))]);
    let damages: Vec<(&str, Damage)> = vec![
        (
            "75 of 76 entries of rows",
            Box::new(|d| drop(items(d, "rows").pop())),
        ),
        (
            "0 of 76 entries of rows",
            Box::new(|d| items(d, "rows").clear()),
        ),
        (
            "file-item: the row holds no answer",
            unset("file-item", "answer"),
        ),
        (
            "file-item: the row holds no child",
            unset("file-item", "child"),
        ),
        (
            "file-item: the row holds no tool",
            unset("file-item", "tool"),
        ),
        (
            "file-item: the row holds no written",
            unset("file-item", "written"),
        ),
        ("the head's commit is", head_text("commit", "0")),
        ("the head's python is", head_text("python", "3.13.1")),
        (
            "the head's blobs is",
            Box::new(move |d| part(head(d), "blobs").insert(JUDGE.0, judge.clone())),
        ),
        (
            "the head's blobs is",
            Box::new(move |d| part(head(d), "blobs").insert(LEXER.0, lexer.clone())),
        ),
        (
            "the head's tool is",
            Box::new(move |d| part(head(d), "tool").insert("commit", tool.clone())),
        ),
        (
            "file-item: two rows hold this name",
            set("file-repeated", "name", string("file-item")),
        ),
        (
            "file-edited: the rule's refusing row is missing",
            set("file-edited", "name", string("file-renamed-row")),
        ),
        (
            "file-unclosed: the judge's result is no refusal",
            set("file-unclosed", "tool", pass.clone()),
        ),
        (
            "the rows that state a difference are",
            unset("file-undecoded", "stated"),
        ),
        (
            "file-item: the judge's child printed or failed",
            Box::new(|d| part(row(d, "file-item"), "child").insert("exit", count(1))),
        ),
        (
            "file-item: the tool gives",
            set("file-item", "tool", refusal),
        ),
        (
            "file-unclosed-nested: the tool gives",
            set("file-unclosed-nested", "tool", pass.clone()),
        ),
        (
            "file-overlapping: rust_text gives",
            set("file-overlapping", "answer", pairs([("ok", other)])),
        ),
        (
            "file-item: the tool's run changed",
            set(
                "file-item",
                "written",
                Value::Array(vec![string("root/tla/Lifecycle.tla")]),
            ),
        ),
        (
            "file-undecoded: the row states no difference",
            Box::new(|d| {
                let row = row(d, "file-undecoded");
                let (answer, tool) = (row.get("answer").cloned(), row.get("tool").cloned());
                let stated = part(row, "stated");
                stated.insert("answer", answer.expect("an answer"));
                stated.insert("tool", tool.expect("a tool result"));
            }),
        ),
        (
            "file-item: an anchor holds a path beside the row's cited file",
            Box::new(|d| {
                let Some(Value::Array(anchors)) = row(d, "file-item").get_mut("anchors") else {
                    panic!("the row holds anchors");
                };
                object(&mut anchors[0]).insert("path", string("docs/anchors.txt"));
                object(&mut anchors[0]).insert("quote", string("one"));
                object(&mut anchors[0]).remove("digest");
            }),
        ),
        (
            "file-undecoded: the stated difference u changes more than",
            Box::new(move |d| {
                part(row(d, "file-undecoded"), "stated").insert("tool", pass.clone())
            }),
        ),
        (
            "file-undecoded: the tool gives",
            Box::new(|d| {
                let stated = part(row(d, "file-undecoded"), "stated");
                let stderr = shown(part(stated, "tool").get("stderr").expect("a stream"));
                let other = stderr.replace("1 bytes from index 0", "2 bytes from index 0");
                assert_ne!(other, stderr, "the damage changes the words");
                part(stated, "tool").insert("stderr", string(&other));
            }),
        ),
        (
            "file-unreadable: rust_text gives",
            Box::new(|d| {
                let stated = part(row(d, "file-unreadable"), "stated");
                part(part(stated, "answer"), "failed").insert("text", string("other words"));
            }),
        ),
        (
            "the replay ran no row of the checkout's registry",
            Box::new(move |d| {
                for file in items(d, "registry") {
                    object(file).insert("blob", blobs.clone());
                }
            }),
        ),
        (
            "rust_text gives another code text than the judge's",
            Box::new(|d| {
                for file in items(d, "registry") {
                    object(file).insert("code", string("0"));
                }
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
