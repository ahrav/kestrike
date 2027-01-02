#![cfg(target_os = "linux")]
//! The replay of `classify-atomics check` over `recorded.json`. Each row is a small tree: the base
//! files with the row's own files over them, and the standard output, the standard error and the
//! exit status recorded for `check` in that tree. The case writes each tree, starts the tools
//! binary with the tree as its top, and compares the two streams and the exit byte for byte, the
//! refusals' codes with the row's rule, and the tree's files with the files written.
//!
//! The check places a witness as the receipt verifier's admission places a cited test. So the base
//! holds the crate's manifest, the workflow file, the test registry and a whole inventory, and each
//! record its whole form, beside what the recorded command read. The census of each tree names in
//! `apart` the members of its serialized surface's struct that are no word of it, which that
//! command did not ask for. The three outputs of each row are the recorded ones.
//!
//! [`standing`] holds the corpus to its record before a row runs: the digest of the record's
//! members, the base and the rows, the base census's surfaces to [`SURFACES`], a row for each code
//! of [`CODES`], and each refusing row to the one code it names.
//!
//! The rows hold the check's rules as they stood at the recording, so a change that departs from
//! one of them on purpose fails the rows that rule decides. Such a change retires those rows in
//! the same change and names them with its reason, and the corpus stays in the repository's
//! history. A change that adds or renames a surface of [`SURFACES`] is one: every row names the
//! 21 surfaces, so [`standing`] refuses the corpus with [`RETIRED`] and the change retires them
//! all.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::classify_atomics::SURFACES;
use kestrike_tools::json::{self, Value};
use sha2::{Digest, Sha256};

use crate::paths::tests::Scratch;
use crate::restart::waitable;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);
/// `REAPED` bounds the wait for a child killed past `WITHIN`.
const REAPED: Duration = Duration::from_secs(10);

/// The refusal codes of the corpus, in byte order. A corpus stands where each has a row. The check has three more,
/// `stale-apart`, `unargued-apart` and `unread-member`, which the library's own cases hold.
const CODES: [&str; 28] = [
    "cut-element",
    "dangling-check",
    "duplicate-surface",
    "inferred-thread-count",
    "irrelevant-witness",
    "malformed-census",
    "missing-argument",
    "missing-check",
    "missing-obligation",
    "missing-operation",
    "missing-source",
    "missing-thread-count",
    "missing-witness",
    "missing-words",
    "missing-writer",
    "moved-guard",
    "omitted-surface",
    "stale-foreign",
    "uncovered-operation",
    "unguarded-caller",
    "unknown-disposition",
    "unknown-surface",
    "unlisted-writer",
    "unreached-writer",
    "unserialized",
    "unsupported-writer",
    "untracked-access",
    "writer-without-write",
];

/// The base's census, by its path from the tree's top.
const CENSUS: &str = "verification/atomics/census.json";

/// The refusal of a corpus whose base census names other surfaces than [`SURFACES`].
const RETIRED: &str = "the rows were recorded over another list of surfaces than the check holds; \
                       a change of the list retires the rows in the same change and names them";

/// The members of the record that say what the rows were recorded from: the commit, the three
/// blobs the recorded command loaded there, the interpreter's version and the command.
const RECORD: [&str; 6] = [
    "commit", "script", "helper", "verifier", "python", "command",
];

/// One recorded run: `rule` is the one refusal code the row's tree draws, or `None` where the
/// recorded check refuses nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    name: String,
    rule: Option<String>,
    files: Vec<(String, String)>,
    stdout: String,
    stderr: String,
    exit: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Corpus {
    /// The record's members of [`RECORD`], in that order.
    record: Vec<String>,
    /// The digest the record names for its members, the base and the rows.
    sha256: String,
    base: Vec<(String, String)>,
    rows: Vec<Row>,
}

fn member<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    match value {
        Value::Object(object) => object.get(key).ok_or(format!("no member {key}")),
        other => Err(format!("{other:?} is no record")),
    }
}

fn text(value: &Value) -> Result<String, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .map(str::to_owned)
            .ok_or(format!("{text:?} is no UTF-8 text")),
        other => Err(format!("{other:?} is no text")),
    }
}

fn list(value: &Value) -> Result<&[Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(format!("{other:?} is no list")),
    }
}

fn pairs(value: &Value) -> Result<Vec<(String, String)>, String> {
    list(value)?
        .iter()
        .map(|pair| match list(pair)? {
            [path, content] => Ok((text(path)?, text(content)?)),
            other => Err(format!("{other:?} is no pair of a path and a text")),
        })
        .collect()
}

/// `corpus` reads the document's record, base and rows.
///
/// # Errors
///
/// `corpus` returns an error for a text that is no JSON document and for a row that lacks its
/// name, its rule, its files or one of its three outputs.
fn corpus(document: &str) -> Result<Corpus, String> {
    let document = json::parse_unique(document).map_err(|error| format!("{error:?}"))?;
    let rows = list(member(&document, "rows")?)?
        .iter()
        .map(|row| {
            let exit = match member(row, "exit")? {
                Value::Integer(exit) => exit.to_string().parse::<i32>().ok(),
                _ => None,
            };
            Ok(Row {
                name: text(member(row, "name")?)?,
                rule: match member(row, "rule")? {
                    Value::Null => None,
                    rule => Some(text(rule)?),
                },
                files: pairs(member(row, "files")?)?,
                stdout: text(member(row, "stdout")?)?,
                stderr: text(member(row, "stderr")?)?,
                exit: exit.ok_or("a row's exit is no status")?,
            })
        })
        .collect::<Result<Vec<Row>, String>>()?;
    let record = member(&document, "recorded")?;
    Ok(Corpus {
        record: RECORD
            .iter()
            .map(|name| text(member(record, name)?))
            .collect::<Result<_, _>>()?,
        sha256: text(member(record, "sha256")?)?,
        base: pairs(member(&document, "base")?)?,
        rows,
    })
}

/// `digest` is the SHA-256, in lower-case hexadecimal, of the record's members, the base's files and
/// the rows. Each list stands behind its count and each text behind its length in bytes, both as
/// eight little-endian bytes, so no two corpora give one byte sequence. A row gives its name, one
/// byte that is 1 ahead of a rule and 0 where it has none, its files, its standard output, its
/// standard error and its exit status in decimal.
fn digest(record: &[String], base: &[(String, String)], rows: &[Row]) -> String {
    let mut held = Sha256::new();
    let count = |held: &mut Sha256, number: usize| {
        held.update(
            u64::try_from(number)
                .expect("a count fits 64 bits")
                .to_le_bytes(),
        );
    };
    let take = |held: &mut Sha256, part: &str| {
        held.update(
            u64::try_from(part.len())
                .expect("a length fits 64 bits")
                .to_le_bytes(),
        );
        held.update(part.as_bytes());
    };
    count(&mut held, record.len());
    for member in record {
        take(&mut held, member);
    }
    count(&mut held, base.len());
    for (path, content) in base {
        take(&mut held, path);
        take(&mut held, content);
    }
    count(&mut held, rows.len());
    for row in rows {
        take(&mut held, &row.name);
        match &row.rule {
            Some(rule) => {
                held.update([1]);
                take(&mut held, rule);
            }
            None => held.update([0]),
        }
        count(&mut held, row.files.len());
        for (path, content) in &row.files {
            take(&mut held, path);
            take(&mut held, content);
        }
        take(&mut held, &row.stdout);
        take(&mut held, &row.stderr);
        take(&mut held, &row.exit.to_string());
    }
    held.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `refused` is each refusal of a check's document as its code and its surface, in the
/// document's order. A refusal that names no surface gives `None`.
fn refused(stdout: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let document = json::parse(stdout).map_err(|error| format!("{error:?}"))?;
    list(member(&document, "refusals")?)?
        .iter()
        .map(|refusal| {
            let surface = match member(refusal, "surface")? {
                Value::Null => None,
                surface => Some(text(surface)?),
            };
            Ok((text(member(refusal, "code")?)?, surface))
        })
        .collect()
}

/// `surfaces` is each surface name of the base's census, in the census's order.
fn surfaces(base: &[(String, String)]) -> Result<Vec<String>, String> {
    let census = base.iter().find(|(path, _)| path == CENSUS);
    let (_, census) = census.ok_or("the base holds no census")?;
    let census = json::parse(census).map_err(|error| format!("{error:?}"))?;
    list(member(&census, "surfaces")?)?
        .iter()
        .map(|surface| text(member(surface, "surface")?))
        .collect()
}

/// `isolated` holds a run to its row's rule: a row with a rule exits 1 and refuses under that
/// code alone, at least once, and a row without one exits 0 and refuses nothing.
fn isolated(row: &Row, stdout: &str, exit: i32) -> Result<(), String> {
    let codes: BTreeSet<String> = refused(stdout)?.into_iter().map(|(code, _)| code).collect();
    let (expected, status): (BTreeSet<String>, i32) = match &row.rule {
        Some(rule) => (BTreeSet::from([rule.clone()]), 1),
        None => (BTreeSet::new(), 0),
    };
    if codes == expected && exit == status {
        Ok(())
    } else {
        Err(format!(
            "{}: the run refuses under {codes:?} and exits {exit}, where its rule is {:?}",
            row.name, row.rule
        ))
    }
}

/// `standing` holds a corpus to its record before any row runs.
///
/// # Errors
///
/// `standing` returns an error where the record's digest is another than its members, the base
/// and the rows give, where one of the record's four object ids is no 40 hexadecimal digits,
/// where the base census names other surfaces than [`SURFACES`], where the corpus holds no row or two rows of one name, where a row's recorded outputs
/// leave its rule, where a row names a rule outside [`CODES`], and where a code of [`CODES`] has
/// no row.
fn standing(corpus: &Corpus) -> Result<(), String> {
    let given = digest(&corpus.record, &corpus.base, &corpus.rows);
    if given != corpus.sha256 {
        return Err(format!(
            "the record names the digest {} and the rows give {given}",
            corpus.sha256
        ));
    }
    let id = |text: &String| text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    if let Some(at) = corpus.record.iter().take(4).position(|text| !id(text)) {
        return Err(format!("the record's {} names no object", RECORD[at]));
    }
    if surfaces(&corpus.base)? != SURFACES {
        return Err(RETIRED.to_owned());
    }
    if corpus.rows.is_empty() {
        return Err("the corpus holds no row".to_owned());
    }
    let mut names = BTreeSet::new();
    let mut rules = BTreeSet::new();
    for row in &corpus.rows {
        if !names.insert(row.name.as_str()) {
            return Err(format!("two rows are named {}", row.name));
        }
        isolated(row, &row.stdout, row.exit)?;
        if let Some(rule) = &row.rule {
            if !CODES.contains(&rule.as_str()) {
                return Err(format!("{}: {rule} is no code of the check", row.name));
            }
            rules.insert(rule.as_str());
        }
    }
    match CODES.iter().find(|code| !rules.contains(*code)) {
        Some(code) => Err(format!("no row isolates {code}")),
        None => Ok(()),
    }
}

/// `held` is each regular file under `top` by its path from `top`, with its bytes. It takes each
/// entry by its own type, which follows no link, descends into directories alone and reads regular
/// files alone.
///
/// # Errors
///
/// `held` returns an error that names the first entry that is neither, as a link or a socket is.
fn held(top: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![top.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the tree's directory lists") {
            let entry = entry.expect("the tree's entry reads");
            let kind = entry.file_type().expect("the entry's type reads");
            let path = entry.path();
            let name = path
                .strip_prefix(top)
                .expect("the entry lies under the top");
            let name = name
                .to_str()
                .expect("the tree's paths are UTF-8")
                .to_owned();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                files.insert(name, fs::read(&path).expect("the tree's file reads"));
            } else {
                return Err(format!("{name} is no directory and no regular file"));
            }
        }
    }
    Ok(files)
}

/// `ran` starts `kestrike-tools <top> classify-atomics check` in a process group of its own, with
/// standard input on the null device and each output stream on a new file of `place`. It returns
/// the exit status and the two streams' bytes, and kills the group past [`WITHIN`].
fn ran(top: &Path, place: &Path) -> (i32, Vec<u8>, Vec<u8>) {
    let (out, err) = (place.join("out"), place.join("err"));
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .args(["classify-atomics", "check"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(File::create_new(&out).expect("the output file is made"))
        .stderr(File::create_new(&err).expect("the error file is made"));
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let mut child = command.spawn().expect("the run starts");
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `waitable` passed, so SIGCHLD leaves an exited child unreaped, and this thread
            // is the child's one waiter: `child` stands unreaped and `-pid` names the group it leads.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let reaped = Instant::now() + REAPED;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < reaped {
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the run ends within {WITHIN:?}");
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let code = status.code().expect("the run exits with a status");
    let read = |path: &Path| fs::read(path).expect("the stream's file reads");
    (code, read(&out), read(&err))
}

/// `planted` writes the base's files with `files` over them under the new directory `top` and returns
/// each file written by its path from `top`, with its bytes.
fn planted(
    top: &Path,
    base: &[(String, String)],
    files: &[(String, String)],
) -> BTreeMap<String, Vec<u8>> {
    let mut written = BTreeMap::new();
    for (path, content) in base.iter().chain(files) {
        written.insert(path.clone(), content.clone().into_bytes());
    }
    for (path, content) in &written {
        let file = top.join(path);
        fs::create_dir_all(file.parent().expect("a file lies in a directory"))
            .expect("the tree's directory is made");
        File::create_new(&file)
            .and_then(|mut file| file.write_all(content))
            .expect("the tree's file is written");
    }
    written
}

/// `replayed` is [`replayed_then`] with a tree that nothing touches behind the run.
fn replayed(base: &[(String, String)], row: &Row) -> Result<(), String> {
    replayed_then(base, row, |_| ())
}

/// `replayed_then` writes the base's files with the row's files over them into a new tree, runs the
/// check with that tree as its top, calls `after` with the tree's top, and compares the run and
/// the tree with the row.
///
/// # Errors
///
/// `replayed_then` returns an error that names the row and the first difference: the exit status,
/// the standard output, the standard error, a refusal's code or surface, an entry of the tree that
/// is no directory and no regular file, or the tree's files, which the run leaves as written.
fn replayed_then(
    base: &[(String, String)],
    row: &Row,
    after: impl FnOnce(&Path),
) -> Result<(), String> {
    let scratch = Scratch::within(scratch_root(), "census-replay");
    let top = scratch.0.join("tree");
    let written = planted(&top, base, &row.files);
    let (exit, stdout, stderr) = ran(&top, &scratch.0);
    after(&top);
    let differs = |what: &str, recorded: &str, given: &[u8]| {
        format!(
            "{}: {what} differs from the row: recorded {recorded:?}, given {:?}",
            row.name,
            String::from_utf8_lossy(given)
        )
    };
    if exit != row.exit {
        return Err(format!(
            "{}: the run exits {exit}, where the row holds {}",
            row.name, row.exit
        ));
    }
    if stdout != row.stdout.as_bytes() {
        return Err(differs("standard output", &row.stdout, &stdout));
    }
    if stderr != row.stderr.as_bytes() {
        return Err(differs("standard error", &row.stderr, &stderr));
    }
    let given = String::from_utf8(stdout).map_err(|error| format!("{}: {error}", row.name))?;
    isolated(row, &given, exit)?;
    if refused(&given)? != refused(&row.stdout)? {
        return Err(format!("{}: the refusals name other surfaces", row.name));
    }
    let left = held(&top).map_err(|reason| format!("{}: {reason}", row.name))?;
    if left != written {
        return Err(format!("{}: the run changed the tree's files", row.name));
    }
    Ok(())
}

fn recorded() -> Corpus {
    corpus(include_str!("recorded.json")).expect("the corpus reads")
}

/// The corpus stands by its record, and every row replays: the tools binary gives each recorded
/// tree the recorded standard output, standard error and exit status, refuses under the row's
/// one code, and writes no file. The count of rows that ran is the count the corpus holds.
#[test]
fn each_recorded_run_of_check_replays_on_the_tools_binary() {
    let corpus = recorded();
    assert_eq!(standing(&corpus), Ok(()));
    let mut ran = 0;
    for row in &corpus.rows {
        assert_eq!(replayed(&corpus.base, row), Ok(()));
        ran += 1;
    }
    assert_eq!((ran, corpus.rows.len()), (32, 32));
}

/// A witness is the function that the compiler builds, and no function of a file beside it. The root
/// declares `m` behind a `path` attribute that names `named.rs`, so the compiler builds that file and
/// leaves `m.rs`. One of the two files holds the test that asserts what the surface observes, and the
/// other one a test of the same name that asserts something else. The surface stands where the
/// compiled file holds the assertion and draws `irrelevant-witness` where the file beside it does,
/// also where the attribute's `#` stands apart from its `[`, a form that the reader follows into
/// neither file.
#[test]
fn a_witness_in_a_file_that_the_compiler_leaves_out_is_irrelevant() {
    let corpus = recorded();
    assert_eq!(standing(&corpus), Ok(()));
    let named = "a covered surface whose witness asserts what it observes";
    let row = corpus.rows.iter().find(|row| row.name == named);
    let row = row.expect("the corpus holds the row");
    let word = "mod word {\n    pub fn set() {}\n    pub fn get() -> u32 { 1 }\n    pub fn ready() -> bool { true }\n}\n";
    let test =
        |asserts| format!("{word}#[test]\nfn stores() {{\n    word::set();\n    {asserts};\n}}\n");
    let (observed, other) = (
        &test("assert_eq!(word::get(), 1)"),
        &test("assert!(word::ready())"),
    );
    let mut found = Vec::new();
    for (head, built, beside) in [
        ("#[path", observed, other),
        ("#[path", other, observed),
        ("# [path", other, observed),
    ] {
        let mut files = row.files.clone();
        for (path, content) in &mut files {
            if path == "crates/kestrike/src/lib.rs" {
                *content = format!("mod gate;\nmod word;\n{head} = \"named.rs\"]\nmod m;\n");
            } else {
                assert!(content.contains("\"stores\""), "{path}");
                *content = content.replace("\"stores\"", "\"m::stores\"");
            }
        }
        for (name, content) in [("named", built), ("m", beside)] {
            files.push((format!("crates/kestrike/src/{name}.rs"), content.clone()));
        }
        let scratch = Scratch::within(scratch_root(), "census-beside");
        let top = scratch.0.join("tree");
        planted(&top, &corpus.base, &files);
        let (exit, stdout, stderr) = ran(&top, &scratch.0);
        assert_eq!(String::from_utf8_lossy(&stderr), "");
        let given = String::from_utf8(stdout).expect("a document");
        found.push((exit, refused(&given).expect("the refusals")));
    }
    let gate = Some("storage/gate word".to_owned());
    let refused = vec![("irrelevant-witness".to_owned(), gate)];
    assert_eq!(found, [(0, vec![]), (1, refused.clone()), (1, refused)]);
}

/// A record's job runs its test in a job of the workflow. Where the workflow holds no job of that
/// name, no build runs the test, and the surface whose witness it is draws `irrelevant-witness`,
/// though the test's target declares it.
#[test]
fn a_witness_of_a_job_that_the_workflow_does_not_hold_is_irrelevant() {
    let corpus = recorded();
    assert_eq!(standing(&corpus), Ok(()));
    let named = "a covered surface whose witness asserts what it observes";
    let row = corpus.rows.iter().find(|row| row.name == named);
    let row = row.expect("the corpus holds the row");
    let mut files = row.files.clone();
    files.push((
        ".github/workflows/agent-checks.yml".to_owned(),
        "jobs:\n  other:\n    runs-on: ubuntu-24.04\n".to_owned(),
    ));
    let scratch = Scratch::within(scratch_root(), "census-jobless");
    let top = scratch.0.join("tree");
    planted(&top, &corpus.base, &files);
    let (exit, stdout, stderr) = ran(&top, &scratch.0);
    assert_eq!((exit, &*String::from_utf8_lossy(&stderr)), (1, ""));
    let given = String::from_utf8(stdout).expect("a document");
    let gate = Some("storage/gate word".to_owned());
    let refused = refused(&given).expect("the refusals");
    assert_eq!(refused, [("irrelevant-witness".to_owned(), gate)]);
}

/// A lane under Miri runs the tests that its list selects and no other. The record of the surface's
/// witness is of such a lane here: the surface stands where the list selects the test, and draws
/// `irrelevant-witness` where the list does not, though the test's target declares it.
#[test]
fn a_witness_that_its_record_s_lane_does_not_run_is_irrelevant() {
    let corpus = recorded();
    assert_eq!(standing(&corpus), Ok(()));
    let named = "a covered surface whose witness asserts what it observes";
    let row = corpus.rows.iter().find(|row| row.name == named);
    let row = row.expect("the corpus holds the row");
    let inventory = "scripts/test-inventory.json";
    let held = corpus.base.iter().find(|(path, _)| path == inventory);
    let (_, held) = held.expect("the base holds its inventory");
    let selects = held.replace("\"lane::interpreted\"", "\"lane::interpreted\", \"stores\"");
    assert_ne!(selects, *held);
    let mut found = Vec::new();
    for listed in [&selects, held] {
        let mut files = row.files.clone();
        let catalog = "verification/obligations.json";
        let record = files.iter_mut().find(|(path, _)| path == catalog);
        let (_, record) = record.expect("the row holds its catalog");
        let of_miri = record.replace("\"job\": \"workspace\"", "\"job\": \"miri\"");
        assert_ne!(of_miri, *record);
        *record = of_miri;
        files.push((inventory.to_owned(), listed.clone()));
        files.push((
            ".github/workflows/agent-checks.yml".to_owned(),
            "jobs:\n  miri:\n    runs-on: [self-hosted, linux, arm64]\n".to_owned(),
        ));
        let scratch = Scratch::within(scratch_root(), "census-unselected");
        let top = scratch.0.join("tree");
        planted(&top, &corpus.base, &files);
        let (exit, stdout, stderr) = ran(&top, &scratch.0);
        assert_eq!(String::from_utf8_lossy(&stderr), "");
        let given = String::from_utf8(stdout).expect("a document");
        found.push((exit, refused(&given).expect("the refusals")));
    }
    let gate = Some("storage/gate word".to_owned());
    let refused = vec![("irrelevant-witness".to_owned(), gate)];
    assert_eq!(found, [(0, vec![]), (1, refused)]);
}

/// `sealed` gives the corpus the digest of its own base and rows, so a changed corpus passes the
/// digest's check and reaches the checks behind it.
fn sealed(mut corpus: Corpus) -> Corpus {
    corpus.sha256 = digest(&corpus.record, &corpus.base, &corpus.rows);
    corpus
}

fn refusal(result: Result<(), String>) -> String {
    result.expect_err("the runner refuses")
}

/// The runner refuses each corpus that leaves its record, each with its own reason: a row
/// without its standard output, a row or a member of the record changed under the recorded digest, a record whose script is no
/// object id, a base census that names another surface than the check's list, a code with no row, a
/// corpus with no row, and a row whose outputs leave its rule. The control arm is the corpus as
/// recorded, which stands.
#[test]
fn the_runner_refuses_a_corpus_that_leaves_its_record() {
    let corpus = recorded();
    assert_eq!(standing(&corpus), Ok(()));

    let mut document = json::parse_unique(include_str!("recorded.json")).expect("the corpus reads");
    let Value::Object(members) = &mut document else {
        panic!("the corpus is a record")
    };
    let Some(Value::Array(rows)) = members.get_mut("rows") else {
        panic!("the corpus holds its rows")
    };
    let Some(Value::Object(first)) = rows.first_mut() else {
        panic!("a row is a record")
    };
    assert!(first.remove("stdout").is_some());
    assert_eq!(
        self::corpus(&json::dump(&document)),
        Err("no member stdout".to_owned())
    );

    let mut changed = corpus.clone();
    changed.rows[1].stdout.push(' ');
    assert!(refusal(standing(&changed)).starts_with("the record names the digest "));

    let mut other = corpus.clone();
    other.record[1].replace_range(..1, "0");
    assert_ne!(other.record, corpus.record);
    assert!(refusal(standing(&other)).starts_with("the record names the digest "));

    let mut unnamed = corpus.clone();
    unnamed.record[1].truncate(12);
    assert_eq!(
        standing(&sealed(unnamed)),
        Err("the record's script names no object".to_owned())
    );

    let mut moved = corpus.clone();
    let census = moved
        .base
        .iter_mut()
        .find(|(path, _)| path == CENSUS)
        .expect("the base holds its census");
    census.1 = census.1.replacen(SURFACES[0], "bind/another word", 1);
    assert_eq!(standing(&sealed(moved)), Err(RETIRED.to_owned()));

    let mut short = corpus.clone();
    short
        .rows
        .retain(|row| row.rule.as_deref() != Some("moved-guard"));
    assert_eq!(short.rows.len() + 1, corpus.rows.len());
    assert_eq!(
        standing(&sealed(short)),
        Err("no row isolates moved-guard".to_owned())
    );

    let mut empty = corpus.clone();
    empty.rows.clear();
    assert_eq!(
        standing(&sealed(empty)),
        Err("the corpus holds no row".to_owned())
    );

    let mut renamed = corpus.clone();
    renamed.rows[1].rule = Some("moved-guard".to_owned());
    let reason = refusal(standing(&sealed(renamed)));
    assert!(
        reason.contains("where its rule is Some(\"moved-guard\")"),
        "{reason}"
    );
}

/// The comparison refuses a run that differs from its row in one of its outputs or leaves another
/// tree. Each arm changes one thing of the first row, whose tree draws no refusal, and the control
/// arm replays that row as recorded: a changed byte of the recorded standard output, a recorded
/// standard error, another recorded exit status, the files of a refusing row under the unchanged
/// outputs, and, with the outputs unchanged, a file added to the tree behind the run, a changed
/// byte of one of its files, and a link added to it.
#[test]
fn the_comparison_refuses_a_run_that_differs_from_its_row() {
    let corpus = recorded();
    let row = &corpus.rows[0];
    assert_eq!((row.rule.as_deref(), row.exit), (None, 0));
    assert_eq!(replayed(&corpus.base, row), Ok(()));

    let mut output = row.clone();
    output.stdout = output
        .stdout
        .replacen("\"credited\": false", "\"credited\": true", 1);
    assert_ne!(output.stdout, row.stdout);
    let reason = refusal(replayed(&corpus.base, &output));
    assert!(
        reason.contains("standard output differs from the row"),
        "{reason}"
    );

    let mut error = row.clone();
    error.stderr.push_str("classify-atomics: a line\n");
    let reason = refusal(replayed(&corpus.base, &error));
    assert!(
        reason.contains("standard error differs from the row"),
        "{reason}"
    );

    let mut status = row.clone();
    status.exit = 3;
    let reason = refusal(replayed(&corpus.base, &status));
    assert!(
        reason.ends_with("the run exits 0, where the row holds 3"),
        "{reason}"
    );

    let planted = corpus
        .rows
        .iter()
        .find(|other| other.rule.as_deref() == Some("moved-guard"))
        .expect("the corpus holds the row");
    let mut tree = row.clone();
    tree.files.clone_from(&planted.files);
    let reason = refusal(replayed(&corpus.base, &tree));
    assert!(
        reason.ends_with("the run exits 1, where the row holds 0"),
        "{reason}"
    );

    let added = |top: &Path| fs::write(top.join("left"), "x").expect("the file is written");
    let reason = refusal(replayed_then(&corpus.base, row, added));
    assert!(
        reason.ends_with("the run changed the tree's files"),
        "{reason}"
    );

    let changed = |top: &Path| {
        let census = top.join("verification/atomics/census.json");
        let mut text = fs::read(&census).expect("the census reads");
        text.push(b' ');
        fs::write(&census, text).expect("the census is written");
    };
    let reason = refusal(replayed_then(&corpus.base, row, changed));
    assert!(
        reason.ends_with("the run changed the tree's files"),
        "{reason}"
    );

    let linked = |top: &Path| {
        std::os::unix::fs::symlink("verification", top.join("link")).expect("the link is made");
    };
    let reason = refusal(replayed_then(&corpus.base, row, linked));
    assert!(
        reason.ends_with("link is no directory and no regular file"),
        "{reason}"
    );
}
