use std::collections::{BTreeMap, HashSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{Judged, dep_paths, judge, judge_held};
use crate::genmc::refusal::Error;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;
use crate::verus::command::tests::{
    CUT, at, committed_blob, count, items, members, script_blob, utf8,
};
use crate::verus::inventory::{Given, check_held, read_document};

/// The files the recorder takes from the commit its document names, in the order its head names them.
const SCRIPTS: [&str; 2] = ["scripts/judge-verus.py", "scripts/judge-rc11.py"];

const DECLARATION: &str = "verification/verus/expected.json";
const INVENTORY: &str = "verification/verus/inventory.json";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("judgment_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

pub(in crate::verus) fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

pub(in crate::verus) fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

pub(in crate::verus) fn name_of(row: &Object) -> &str {
    utf8(at(row, "name"))
}

/// `relative` checks that `name` encodes to bytes and holds normal path components alone, so the path
/// joined to a row's directory stays lexically under it.
fn relative(name: &Text) -> PathBuf {
    let path = PathBuf::from(name.to_os().expect("a file name encodes to bytes"));
    assert!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "{name:?} is a relative path of plain names"
    );
    path
}

/// The two directories of a placed row, the row's tree as `top` and `evidence` beside it, under one
/// scratch directory. In a recorded text, `{top}` names the row's tree and `{parent}` names the
/// directory that holds `top` and `evidence`.
pub(in crate::verus) struct Placed {
    _scratch: Scratch,
    parent: PathBuf,
}

impl Placed {
    pub(in crate::verus) fn top(&self) -> PathBuf {
        self.parent.join("top")
    }

    pub(in crate::verus) fn evidence(&self) -> PathBuf {
        self.parent.join("evidence")
    }

    fn fill(&self, bytes: &[u8]) -> Vec<u8> {
        let (top, parent) = (self.top(), self.parent.clone());
        let replaced = |bytes: &[u8], from: &[u8], to: &Path| {
            let mut out = Vec::new();
            let mut rest = bytes;
            while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
                out.extend_from_slice(&rest[..at]);
                out.extend_from_slice(to.as_os_str().as_encoded_bytes());
                rest = &rest[at + from.len()..];
            }
            out.extend_from_slice(rest);
            out
        };
        replaced(&replaced(bytes, b"{top}", &top), b"{parent}", &parent)
    }

    pub(in crate::verus) fn shown(&self, words: &str) -> String {
        words
            .replace(&self.top().display().to_string(), "{top}")
            .replace(&self.parent.display().to_string(), "{parent}")
    }
}

fn hex(digits: &str) -> Vec<u8> {
    assert!(
        digits.len().is_multiple_of(2) && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
        "a hex spec is pairs of hex digits, not {digits:?}"
    );
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two hex digits"))
        .collect()
}

fn place(placed: &Placed, root: &Path, name: &Text, spec: &Value) {
    let path = root.join(relative(name));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().expect("a placed entry has a parent"))
        .expect("the parents are made");
    let bytes = match spec {
        Value::String(spelled) => spelled
            .to_os()
            .expect("a recorded text encodes")
            .into_encoded_bytes(),
        Value::Object(form) => match (form.get("hex"), form.get("link"), form.get("directory")) {
            (Some(digits), None, None) => hex(utf8(digits)),
            (None, Some(target), None) => {
                let target = placed.fill(utf8(target).as_bytes());
                symlink(String::from_utf8(target).expect("a target is UTF-8"), &path)
                    .expect("the link is made");
                return;
            }
            (None, None, Some(_)) => {
                DirBuilder::new()
                    .mode(0o700)
                    .create(&path)
                    .expect("the directory is made");
                return;
            }
            _ => panic!("a spec holds one of hex, link and directory, not {form:?}"),
        },
        other => panic!("a spec is a text or an object, not {other:?}"),
    };
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .expect("the file is made")
        .write_all(&placed.fill(&bytes))
        .expect("the file is written");
}

/// `merged` returns the members of `base` with the members of `changes` in place of those of the same
/// name and the other members of `changes` behind them, omitting each member whose value is null.
fn merged<'a>(base: &'a Object, changes: Option<&'a Value>) -> Vec<(&'a Text, &'a Value)> {
    let changes = changes.map(members);
    let mut out: Vec<(&Text, &Value)> = base
        .iter()
        .map(|(name, spec)| {
            (
                name,
                changes
                    .and_then(|found| found.get_text(name))
                    .unwrap_or(spec),
            )
        })
        .collect();
    for (name, spec) in changes.into_iter().flat_map(Object::iter) {
        if base.get_text(name).is_none() {
            out.push((name, spec));
        }
    }
    out.retain(|(_, spec)| **spec != Value::Null);
    out
}

/// A dependency line separates its prerequisites by white space, so a row's tree stands under a root
/// whose path holds none: the temporary directory, or `/tmp` where the temporary directory's path
/// holds white space.
fn scratch() -> Scratch {
    let spaced = std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory resolves")
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .any(u8::is_ascii_whitespace);
    if spaced {
        Scratch::under(Path::new("/tmp"), "verus-judgment")
    } else {
        Scratch::new("verus-judgment")
    }
}

pub(in crate::verus) fn placed(row: &Object) -> Placed {
    let scratch = scratch();
    let parent = scratch
        .0
        .canonicalize()
        .expect("the scratch directory resolves");
    let placed = Placed {
        _scratch: scratch,
        parent,
    };
    for directory in [placed.top(), placed.evidence()] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    }
    let top = placed.top();
    for (name, spec) in merged(members(at(head(), "base")), row.get("files")) {
        place(&placed, &top, name, spec);
    }
    for (name, spec) in row
        .get("outside")
        .into_iter()
        .flat_map(|outside| members(outside).iter())
    {
        place(&placed, &placed.parent, name, spec);
    }
    if let inventory @ Value::String(_) = at(row, "inventory") {
        place(&placed, &top, &Text::from(INVENTORY), inventory);
    }
    let evidence = placed.evidence();
    for (name, spec) in merged(members(at(head(), "evidence")), row.get("evidence")) {
        place(&placed, &evidence, name, spec);
    }
    placed
}

/// `leased` replaces `path` with a file it creates holding `bytes` and takes a write lease through the
/// open file description that created the file. A child that another test thread forks shares that
/// description, which `F_SETLEASE` counts as the holder's own open. `leased` is `None` where
/// `F_SETLEASE` answers `EINVAL`, or still answers `EAGAIN` after 2 s.
///
/// # Panics
///
/// `leased` panics if the removal, the create, the write or `F_SETOWN` fails, or `F_SETLEASE` fails
/// with another error.
pub(in crate::verus) fn leased(path: &Path, bytes: &[u8]) -> Option<fs::File> {
    use std::os::fd::AsRawFd;
    if fs::symlink_metadata(path).is_ok() {
        fs::remove_file(path).expect("the file is removed");
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path)
        .expect("the leased file is created");
    file.write_all(bytes).expect("the leased file is written");
    let begun = std::time::Instant::now();
    // SAFETY: `file` keeps the descriptor open, and `F_SETLEASE` takes an integer argument.
    while unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK) } != 0 {
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EAGAIN) if begun.elapsed() < std::time::Duration::from_secs(2) => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Some(libc::EINVAL | libc::EAGAIN) => return None,
            _ => panic!("{}: F_SETLEASE: {error}", path.display()),
        }
    }
    // SAFETY: `file` keeps the descriptor open, and `F_SETOWN` takes an integer argument.
    let owned = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETOWN, 0) };
    assert_eq!(owned, 0, "F_SETOWN: {}", std::io::Error::last_os_error());
    Some(file)
}

/// `judged` places `row` and runs [`judge`] over it, with the declaration the row's tree holds and the
/// row's record, or the head's where the row gives none.
fn judged(row: &Object) -> (Placed, Result<Judged, Error>) {
    let placed = placed(row);
    let declaration =
        fs::read_to_string(placed.top().join(DECLARATION)).expect("the declaration reads");
    let expected = json::parse(&declaration).expect("the declaration is JSON");
    let record = row.get("record").unwrap_or_else(|| at(head(), "record"));
    let outcome = judge(&placed.top(), &placed.evidence(), &expected, record);
    (placed, outcome)
}

fn before<'w>(words: &'w str, marker: &str) -> Option<&'w str> {
    words.split_once(marker).map(|(ahead, _)| ahead)
}

/// `same_words` compares a refusal's reason with the recorded words. The row's `differs` letter names
/// the part each compares: `u` the text ahead of ` is not UTF-8: `, `x` the sentence
/// `the run records no exit code: ` that opens both, `r` the same sentence with
/// `invalid literal for int() with base 10: ` behind it, `w` the text ahead of the first `: `, and no
/// letter the whole text.
fn same_words(differs: Option<&str>, recorded: &str, reason: &str) -> bool {
    let ahead = |marker: &str| {
        before(recorded, marker).is_some_and(|ahead| before(reason, marker) == Some(ahead))
    };
    match differs {
        None => recorded == reason,
        Some("u") => ahead(" is not UTF-8: "),
        Some("x") => {
            let opening = "the run records no exit code: ";
            recorded.starts_with(opening) && reason.starts_with(opening)
        }
        Some("w") => ahead(": "),
        Some("r") => {
            let opening = "the run records no exit code: invalid literal for int() with base 10: ";
            recorded.starts_with(opening) && reason.starts_with(opening)
        }
        Some(other) => panic!("a refusal's row names no letter {other}"),
    }
}

/// `checked` runs `row` and compares the outcome with the row's recorded result: the credited count and
/// items; a refusal's code, completion and words by [`same_words`]; an operating-system error's errno
/// under the letter `o`; a link loop's class under the letter `l`; and a `ValueError`'s words.
fn checked(row: &Object) -> Result<(), String> {
    let (placed, outcome) = judged(row);
    let result = members(at(row, "result"));
    let differs = row.get("differs").map(utf8);
    let held = match (result.get("class").map(utf8), &outcome) {
        (None, Ok(judged)) => {
            let value = members(at(result, "value"));
            let credited: Vec<Text> = items(at(value, "items"))
                .iter()
                .map(|item| text(item).clone())
                .collect();
            *at(value, "verified") == Value::Integer(judged.verified().clone())
                && credited == judged.items()
        }
        (Some("Refusal"), Err(Error::Refusal(refusal))) => {
            let recorded = text(at(result, "words"));
            let reason = placed.shown(refusal.reason());
            let worded = match differs {
                None => *recorded == reason.as_str(),
                Some("s") => recorded.to_str().is_none() && recorded.to_string() == reason,
                letter => same_words(letter, &recorded.to_string(), &reason),
            };
            count(at(result, "code")) == usize::from(refusal.code().exit())
                && utf8(at(result, "completion")) == refusal.completion()
                && worded
        }
        (Some(_), Err(Error::Os(error))) if differs == Some("o") => {
            i32::try_from(count(at(result, "errno"))).ok() == error.raw_os_error()
        }
        (Some("RuntimeError"), Err(Error::Runtime(_) | Error::Loop(_))) => differs == Some("l"),
        (Some("ValueError"), Err(Error::Value(words))) => *utf8(at(result, "words")) == **words,
        _ => false,
    };
    drop(placed);
    if held {
        Ok(())
    } else {
        Err(format!("{}: {outcome:?}", name_of(row)))
    }
}

/// The cases of the rule map, each with the prefixes of the row names it holds. A row belongs to the
/// first case one of whose prefixes opens its name.
const CASES: [(&str, &[&str]); 9] = [
    ("credit", &["credit-"]),
    ("declaration and record", &["declaration-", "record-"]),
    (
        "outside the scan",
        &[
            "deps-verus-d-a-package-helper",
            "deps-verus-d-a-kernel-file",
            "deps-verus-d-two-outside",
            "deps-verus-d-a-name-with-a-backslash",
            "deps-verus-d-a-name-outside-utf8",
        ],
    ),
    (
        "command and UTF-8",
        &["argv-", "tree-outside-utf8", "pins-"],
    ),
    ("exit and results", &["exit-", "results-"]),
    ("builds and tree", &["deps-", "tree-"]),
    ("digests", &["digest-"]),
    ("inventory", &["inventory-"]),
    ("order", &["order-"]),
];

fn case_of(name: &str) -> Option<&'static str> {
    CASES
        .iter()
        .find(|(_, prefixes)| prefixes.iter().any(|prefix| name.starts_with(prefix)))
        .map(|(case, _)| *case)
}

fn holds(case: &str) {
    let failed: Vec<String> = rows()
        .filter(|row| case_of(name_of(row)) == Some(case))
        .map(checked)
        .filter_map(Result::err)
        .collect();
    let count = rows()
        .filter(|row| case_of(name_of(row)) == Some(case))
        .count();
    assert!(count > 0, "the document holds rows of {case}");
    assert!(failed.is_empty(), "{case}: {failed:#?}");
}

#[test]
fn a_complete_run_earns_the_declared_count_and_items() {
    holds("credit");
}

#[test]
fn the_declaration_and_the_identity_record_are_checked_first() {
    holds("declaration and record");
}

#[test]
fn a_scoped_or_other_command_or_a_file_outside_utf8_is_refused() {
    holds("command and UTF-8");
}

#[test]
fn a_failed_interrupted_or_short_run_earns_no_credit() {
    holds("exit and results");
}

#[test]
fn either_build_compiling_another_file_or_a_verus_dependency_is_refused() {
    holds("builds and tree");
}

#[test]
fn a_verifier_source_outside_the_scanned_and_inventoried_files_is_refused() {
    holds("outside the scan");
}

#[test]
fn a_source_off_its_inventoried_digest_earns_no_credit() {
    holds("digests");
}

#[test]
fn the_inventory_check_runs_behind_the_evidence() {
    holds("inventory");
}

#[test]
fn each_step_refuses_ahead_of_the_step_behind_it() {
    holds("order");
}

#[test]
fn each_row_belongs_to_a_case_and_names_a_stated_difference() {
    let differs = members(at(head(), "differs"));
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut names = HashSet::new();
    for row in rows() {
        let name = name_of(row);
        assert!(names.insert(name), "{name} stands once");
        let case = case_of(name).unwrap_or_else(|| panic!("{name} belongs to a case"));
        *counts.entry(case).or_default() += 1;
        if let Some(letter) = row.get("differs") {
            assert!(differs.get(utf8(letter)).is_some(), "{name}: {letter:?}");
        }
    }
    assert_eq!(
        counts.into_iter().collect::<Vec<_>>(),
        [
            ("builds and tree", 17),
            ("command and UTF-8", 13),
            ("credit", 25),
            ("declaration and record", 16),
            ("digests", 9),
            ("exit and results", 39),
            ("inventory", 7),
            ("order", 9),
            ("outside the scan", 5),
        ],
        "the rows of each case are the reviewed count"
    );
}

#[test]
fn a_row_altered_in_one_observation_fails() {
    let row = |name: &str| {
        rows()
            .find(|row| name_of(row) == name)
            .unwrap_or_else(|| panic!("the document holds {name}"))
            .clone()
    };
    let altered = |row: &Object, path: [&str; 2], value: Value| {
        let mut row = row.clone();
        let mut result = members(at(&row, "result")).clone();
        match path {
            [member, ""] => result.insert(member, value),
            [member, inner] => {
                let mut nested = members(at(&result, member)).clone();
                nested.insert(inner, value);
                result.insert(member, Value::Object(nested));
            }
        }
        row.insert("result", Value::Object(result));
        row
    };
    let credited = row("credit-complete-run");
    assert_eq!(checked(&credited), Ok(()));
    let count = Value::Integer(8u64.into());
    assert!(checked(&altered(&credited, ["value", "verified"], count)).is_err());
    let refused = row("exit-124");
    assert_eq!(checked(&refused), Ok(()));
    let words = Value::String(Text::from("the run was interrupted (exit 125)"));
    assert!(checked(&altered(&refused, ["words", ""], words)).is_err());
    let code = Value::Integer(2u64.into());
    assert!(checked(&altered(&refused, ["code", ""], code)).is_err());
}

/// Each recorded blob is the blob of its path at the commit the head names. When the checkout holds
/// `scripts/judge-verus.py`, it also holds `scripts/judge-rc11.py`, whose blob matches the document's
/// head.
#[test]
fn the_recorded_rc11_blob_is_the_checkout_s_while_the_cut_script_stands() {
    let scripts = members(at(head(), "scripts"));
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(top.join("scripts").is_dir());
    let mut present = Vec::new();
    for script in SCRIPTS {
        let committed = committed_blob(utf8(at(head(), "commit")), script);
        assert_eq!(committed, utf8(at(scripts, script)), "{script}");
        let blob = script_blob(&top, script).unwrap_or_else(|error| panic!("{script}: {error}"));
        if let Some(blob) = blob.as_ref().filter(|_| script != CUT) {
            assert_eq!(blob, utf8(at(scripts, script)), "{script}");
        }
        present.push(blob.is_some());
    }
    assert!(!present[0] || present[1], "{SCRIPTS:?}: {present:?}");
}

/// The rows were recorded under Python 3.9.23 or a later 3.9 release, whose path resolution
/// [`crate::paths::resolve`] follows.
#[test]
fn the_rows_were_recorded_under_python_3_9_23_or_later() {
    let release = utf8(at(head(), "release"));
    let micro = release
        .strip_prefix("3.9.")
        .and_then(|micro| micro.parse::<u32>().ok());
    assert!(micro.is_some_and(|micro| micro >= 23), "{release}");
}

/// `listed` writes `bytes` as a fresh dependency file under `base` and returns the sorted paths
/// [`dep_paths`] reads from it, with `{base}` in place of `base`.
fn listed(base: &Path, bytes: &[u8]) -> Result<Vec<String>, Error> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let file = base.join(format!(
        "rules-{}.d",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .expect("the file is made")
        .write_all(bytes)
        .expect("the file is written");
    let shown = base.display().to_string();
    let mut paths: Vec<String> = dep_paths(&file, base)?
        .iter()
        .map(|path| path.to_string().replace(&shown, "{base}"))
        .collect();
    paths.sort();
    Ok(paths)
}

#[test]
fn dep_paths_takes_the_rs_names_behind_the_first_colon_of_each_rule_line() {
    let scratch = Scratch::new("verus-judgment-deps");
    let base = scratch
        .0
        .canonicalize()
        .expect("the scratch directory resolves");
    let paths = |bytes: &[u8]| listed(&base, bytes).expect("the file reads");
    let none: Vec<String> = Vec::new();
    assert_eq!(paths(b"t.d: a.rs\n"), ["{base}/a.rs"]);
    assert_eq!(paths(b"#t.d: a.rs\n"), none);
    assert_eq!(paths(b"a.rs\n"), none);
    assert_eq!(
        paths(b"t.d: a.rs b.txt /abs/z.rs d:e.rs\n"),
        ["/abs/z.rs", "{base}/a.rs", "{base}/d:e.rs"]
    );
    assert_eq!(paths(b"t.d: a.rs b.rs\n"), ["{base}/a.rs", "{base}/b.rs"]);
    assert_eq!(paths(b"t.d: a.rs\x0cb.rs\n"), ["{base}/a.rs"]);
    assert_eq!(paths(b"t.d: \xff.rs\n"), ["{base}/\u{fffd}.rs"]);
    assert_eq!(paths(b"t.d: ./x/../a.rs\n"), ["{base}/a.rs"]);
    assert!(matches!(
        listed(&base, b"t.d: a\0.rs\n"),
        Err(Error::Value(words)) if words == "embedded null byte"
    ));
    symlink("loop.rs", base.join("loop.rs")).expect("the link is made");
    assert!(matches!(
        listed(&base, b"t.d: loop.rs\n"),
        Err(Error::Runtime(_) | Error::Loop(_))
    ));
    assert!(matches!(
        dep_paths(&base.join("absent.d"), &base),
        Err(Error::Os(error)) if error.kind() == std::io::ErrorKind::NotFound
    ));
}

/// `check_held` reads the inventory from its `Document` argument and a source's bytes from `held`:
/// with the inventory and a declared source replaced on disk after their reads, the check over the
/// earlier reads passes. Each control arm differs in one input, a document read after the replacement
/// or an empty `Held`, and `check_held` rejects both calls.
#[test]
fn the_inventory_check_reads_the_inventory_and_the_held_sources_once() {
    let row = rows()
        .find(|row| name_of(row) == "credit-complete-run")
        .expect("the document records the complete run");
    let placed = placed(row);
    let top = placed.top();
    let declaration = fs::read_to_string(top.join(DECLARATION)).expect("the declaration reads");
    let expected = json::parse(&declaration).expect("the declaration is JSON");
    let inventory = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    let window = top.join("crates/kestrike/src/window.rs");
    let bytes = fs::read(&window).expect("the source reads");
    for (path, replacement) in [
        (&window, "pub fn open() {}\n"),
        (&top.join(INVENTORY), "[]\n"),
    ] {
        fs::remove_file(path).expect("the file is removed");
        fs::write(path, replacement).expect("the file is written");
    }
    let held = || -> Given<'_> {
        [(window.clone().into_os_string(), bytes.as_slice().into())]
            .into_iter()
            .collect()
    };
    let checked = |inventory, held| {
        check_held(&top, &expected, inventory, held).map_err(|error| error.to_string())
    };
    assert_eq!(checked(&inventory, held()), Ok(()));
    assert_eq!(
        checked(&inventory, Given::new()),
        Err(
            "inventory source crates/kestrike/src/window.rs changed since its digest was reviewed"
                .to_owned()
        )
    );
    let replaced = read_document(&top.join(INVENTORY)).expect("the inventory reads");
    assert_eq!(
        checked(&replaced, held()),
        Err("the inventory needs a sources map of digests and a rows list".to_owned())
    );
}

#[test]
fn the_judgment_digests_the_declaration_from_the_bytes_its_caller_read() {
    let row = rows()
        .find(|row| name_of(row) == "credit-complete-run")
        .expect("the document records the complete run");
    let placed = placed(row);
    let (top, evidence) = (placed.top(), placed.evidence());
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let record = at(head(), "record");
    let text = fs::read_to_string(top.join(DECLARATION)).expect("the declaration reads");
    fs::remove_file(top.join(DECLARATION)).expect("the declaration is removed");
    fs::write(top.join(DECLARATION), format!("{text}\n")).expect("the declaration is written");
    let held: Given<'_> = declaration.held().into_iter().collect();
    assert_eq!(held.len(), 1);
    let seeded = judge_held(&top, &evidence, declaration.value(), record, held);
    assert!(seeded.is_ok(), "{seeded:?}");
    let unseeded = judge(&top, &evidence, declaration.value(), record)
        .map(drop)
        .map_err(|error| error.to_string());
    assert_eq!(
        unseeded,
        Err(format!(
            "inventory source {DECLARATION} changed since its digest was reviewed"
        ))
    );
}

/// `judge` credits a `verus.exit` that is a regular file holding `0` and refuses a FIFO that a writer
/// fills with `0` with the tool failure `the run records no exit code: verus.exit is not a regular
/// file`, exit 2.
#[test]
fn a_recorded_exit_that_is_no_regular_file_earns_no_credit() {
    let row = rows()
        .find(|row| name_of(row) == "credit-complete-run")
        .expect("the document records the complete run");
    let placed = placed(row);
    let (top, evidence) = (placed.top(), placed.evidence());
    let declaration = read_document(&top.join(DECLARATION)).expect("the declaration reads");
    let record = at(head(), "record");
    let exit = evidence.join("verus.exit");
    let outcome = || {
        judge(&top, &evidence, declaration.value(), record)
            .map(drop)
            .map_err(|error| match error {
                Error::Refusal(refusal) => (refusal.reason().to_owned(), refusal.code().exit()),
                other => (other.to_string(), 0),
            })
    };
    assert_eq!(fs::read(&exit).expect("the exit reads"), b"0\n");
    assert_eq!(outcome(), Ok(()));
    fs::remove_file(&exit).expect("the exit is removed");
    let fifo = std::ffi::CString::new(exit.clone().into_os_string().into_encoded_bytes())
        .expect("a path without NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let refused = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut pipe = OpenOptions::new()
                .write(true)
                .open(&exit)
                .expect("the pipe opens");
            let _ = pipe.write_all(b"0\n");
        });
        let refused = outcome();
        let _reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&exit)
            .expect("the pipe opens");
        writer.join().expect("the writer returns");
        refused
    });
    assert_eq!(
        refused,
        Err((
            "the run records no exit code: verus.exit is not a regular file".to_owned(),
            2
        ))
    );
}
