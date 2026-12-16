//! The pointer rule's cases at the command line: one table over one fixture family. Each case
//! builds a checkout from the recorded admission checkout, the checkout's own Quint models, the
//! binder's runner and the binder's record of the catalog, with two verification ledgers and a
//! formal ledger, commits it as the root and runs the built tool on it. A case states the
//! falsifier it refutes, what the admission would pass without the rule, and the refusals the
//! report holds by code, record and a part of the reason.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use super::json::{self, Object, Value};
use super::runner::{Seam, document, git, plant, snapshot};
use super::{ADMIT, CommandLine};
use Edit::{Bytes, Link, Remove, Set, Sparse, Write};

/// The checkout the fixture copies the Quint models, the binder's runner and the binder's record
/// from.
const REAL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const CATALOG: &str = "verification/obligations.json";
const RECORD: &str = "binder-unlink-only-after-restores-model";
const E: &str = "verification/e/ledger.json";
const B: &str = "verification/b/ledger.json";
const F: &str = "formal/ledger.json";
const FILED: &str = "formal/records/properties/e-unlink-only-after-restores.json";
const LIST: &str = "verification/ledgers.txt";
const RUNNER: &str = "crates/kestrike-tools/src/quint_check/binder.rs";
const EXPECTED: &str = "verification/quint/expected.json";
const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
/// The steps the fixture gives the recorded workflow's `quint` job, so the gate takes the job.
const QUINT_JOB: &str = "  quint:\n    timeout-minutes: 30\n    steps:\n      - name: Run the lane\n        run: timeout --kill-after=30s 10m bash scripts/rust-lane.sh quint\n      - name: Credit the lane\n        if: always()\n        run: bash scripts/tool.sh verify-receipts credit --job quint --evidence evidence\n      - name: Upload the evidence\n        if: always()\n        uses: actions/upload-artifact@v4\n        with:\n          if-no-files-found: error\n";

fn row(ledger: &str, id: &str, job: &str, record: &str) -> String {
    format!(
        r#"{{"id": "{id}", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger {ledger} --row {id} --job {job} --record {record}"}}"#
    )
}

/// `planted` writes one entry below `top` through [`plant`], the replay runner's writer: a text
/// or an array of bytes as a file, an object as the symbolic link to its `link` and `null` as a
/// removal. That writer refuses a path below a symbolic link and replaces a link at the path
/// itself, so no write of the fixture or of a case leaves the scratch checkout.
fn planted(top: &Path, path: &str, value: Value) {
    let mut files = Object::new();
    files.insert(path, value);
    plant(top, &files).unwrap_or_else(|refused| panic!("{refused}"));
}

fn write(top: &Path, path: &str, text: &str) {
    planted(top, path, Value::String(text.into()));
}

/// `beneath` is the place of `path` below `top`, reached through no symbolic link, so an edit
/// of a case reads and opens no file outside the scratch checkout, as [`planted`] writes none
/// there. A link at the path itself is refused where `whole` holds; an edit that removes or
/// replaces the entry at the path takes a link there as that entry.
fn beneath(top: &Path, path: &str, whole: bool) -> PathBuf {
    let parts: Vec<_> = Path::new(path).components().collect();
    let mut place = top.to_path_buf();
    for (at, part) in parts.iter().enumerate() {
        let named = matches!(part, std::path::Component::Normal(_));
        assert!(named, "{path} names no place below the checkout's top");
        place.push(part);
        let status = fs::symlink_metadata(&place);
        let linked = status.is_ok_and(|status| status.file_type().is_symlink());
        let taken = at + 1 == parts.len() && !whole;
        assert!(
            !linked || taken,
            "{path} is reached through the symbolic link {}",
            place.display()
        );
    }
    place
}

fn copied(top: &Path, path: &str) {
    let text = fs::read_to_string(Path::new(REAL).join(path)).expect("the checkout holds the file");
    write(top, path, &text);
}

/// `fixture` writes the good checkout: every link of its three ledgers resolves, each row reads
/// `open` and the property `unchecked`.
fn fixture(top: &Path) {
    let Value::Object(recorded) = document(ADMIT) else {
        panic!("the recorded file holds an object");
    };
    let Some(Value::Object(checkout)) = recorded.get("checkout") else {
        panic!("the recorded file holds its checkout");
    };
    built(top, checkout);
}

/// `built` writes the good checkout over the recorded `checkout`. It reads each file it planted
/// through [`beneath`], so a link that a recorded checkout holds leads no read of the fixture
/// out of the scratch checkout; the checkout's own sources under [`REAL`] are read as they are.
fn built(top: &Path, checkout: &Object) {
    plant(top, checkout).expect("the recorded checkout is written");
    for entry in fs::read_dir(Path::new(REAL).join("quint")).expect("the models list") {
        let name = entry.expect("the models list").file_name();
        let name = name.to_str().expect("a model's name is UTF-8");
        if name.ends_with(".qnt") {
            copied(top, &format!("quint/{name}"));
        }
    }
    copied(top, EXPECTED);
    copied(top, RUNNER);
    let planted =
        |path: &str| fs::read_to_string(beneath(top, path, true)).expect("the planted file reads");
    let read = |text: &str| json::parse(text).expect("a catalog is JSON");
    let real = fs::read_to_string(Path::new(REAL).join(CATALOG)).expect("a catalog");
    let (mut catalog, real) = (read(&planted(CATALOG)), read(&real));
    let Value::Array(records) = member(&real, "records") else {
        panic!("the catalog holds its records");
    };
    let binder = records
        .iter()
        .find(|record| *member(record, "id") == Value::String(RECORD.into()));
    let held = matches!(member(&catalog, "records"), Value::Array(held) if held.len() == 4);
    assert!(held, "the binder's record is the fixture's fifth");
    set(
        &mut catalog,
        "records/4",
        binder.expect("the binder's record").clone(),
    );
    write(top, CATALOG, &json::line(&catalog));
    let workflow = planted(WORKFLOW);
    let with_job = workflow.replace("  quint:\n    steps:\n", QUINT_JOB);
    let gated = with_job.replace("asan, qemu]", "asan, qemu, quint]");
    assert_ne!(
        with_job, workflow,
        "the recorded workflow holds a quint job"
    );
    assert_ne!(gated, with_job, "the recorded gate lists its needs");
    write(top, WORKFLOW, &gated);
    let rows = [
        row(E, "e-release-keeps-the-record", "quint", RECORD),
        row(E, "e-unit-one-holds", "workspace", "unit-one"),
    ];
    write(
        top,
        E,
        &format!(r#"{{"schema": 1, "rows": [{}]}}"#, rows.join(", ")),
    );
    let other = row(B, "e-unit-one-holds", "workspace", "unit-one");
    write(top, B, &format!(r#"{{"schema": 1, "rows": [{other}]}}"#));
    write(top, F, FORMAL);
}

/// The formal ledger of the fixture: the binder's target as its first ledger entry states it,
/// and one property that names the binder's record.
const FORMAL: &str = r#"{"schema": 1, "hypotheses": [], "uncovered": [],
 "targets": [{"id": "e-binder-restore-model", "backend": "quint", "kind": "model",
   "artifact": "quint", "bounds": "two binders",
   "paths": ["quint/binder.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]}],
 "properties": [{"id": "e-unlink-only-after-restores", "target": "e-binder-restore-model",
   "name": "UnlinkOnlyAfterRestores", "status": "unchecked", "bounds": null, "check": null,
   "intent": {"kind": "design-doc",
     "ref": "verification/obligations.json, record binder-unlink-only-after-restores-model"}}]}"#;

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    match value {
        Value::Object(members) => members.get(name).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

/// `set` puts `new` at `path`, the names and indexes that lead to it joined by `/`; a name the
/// object lacks and the index behind an array's last item are added.
fn set(value: &mut Value, path: &str, new: Value) {
    let (part, rest) = path
        .split_once('/')
        .map_or((path, None), |(part, rest)| (part, Some(rest)));
    let slot = match value {
        Value::Object(members) => {
            if members.get(part).is_none() {
                members.insert(part, Value::Null);
            }
            members.get_mut(part).expect("the member stands")
        }
        Value::Array(items) => {
            let index: usize = part.parse().expect("an array's part is an index");
            if index == items.len() {
                items.push(Value::Null);
            }
            &mut items[index]
        }
        _ => panic!("{part} names a member of a value that holds none"),
    };
    match rest {
        Some(rest) => set(slot, rest, new),
        None => *slot = new,
    }
}

/// One change of a checkout's files. A text may name a commit of the case: `{root}`, the root
/// commit; `{short}`, the first 40 digits of the root commit's id; `{apart}`, a commit on a
/// branch off the root that `HEAD` does not reach; `{tag}`, the id of an annotated tag of the
/// root commit; `{ahead}`, the commit `origin/main` names where the case holds edits for it,
/// one past the merge base; `{side}`, the commit of a branch that the head's line merges, where
/// the case holds edits for it; and `{tip}`, the commit `HEAD` names where the case holds edits
/// for it, one past the merge base on the head's line.
#[derive(Clone, Copy)]
enum Edit {
    /// Sets the member at a path of [`set`] in a JSON file to a JSON text.
    Set(&'static str, &'static str, &'static str),
    Write(&'static str, &'static str),
    /// Writes bytes that are no text.
    Bytes(&'static str, &'static [u8]),
    Remove(&'static str),
    /// Puts a symbolic link to the second path at the first, in the place of a file there.
    Link(&'static str, &'static str),
    /// Writes a file of this many bytes, all zero, that holds no block on the disk.
    Sparse(&'static str, u64),
}

fn apply(top: &Path, edits: &[&[Edit]], commits: &[(&str, String)]) {
    let placed = |text: &str| {
        let place = |text: String, (name, id): &(&str, String)| text.replace(name, id);
        commits.iter().fold(text.to_owned(), place)
    };
    let read =
        |path: &str| fs::read_to_string(beneath(top, path, true)).expect("the edited file reads");
    let parsed = |text: &str| json::parse(text).expect("an edit's value is JSON");
    for edit in edits.iter().copied().flatten() {
        match *edit {
            Set(path, at, new) => {
                let mut value = json::parse(&read(path)).expect("the edited file is JSON");
                set(&mut value, at, parsed(&placed(new)));
                write(top, path, &json::line(&value));
            }
            Write(path, text) => write(top, path, &placed(text)),
            Bytes(path, bytes) => {
                let listed: Vec<String> = bytes.iter().map(u8::to_string).collect();
                planted(top, path, parsed(&format!("[{}]", listed.join(", "))));
            }
            Remove(path) => {
                let stood = fs::symlink_metadata(beneath(top, path, false));
                let file = stood.is_ok_and(|status| !status.is_dir());
                assert!(file, "{path}: the removed entry stood and is no directory");
                planted(top, path, Value::Null);
            }
            Link(path, target) => {
                let stood = fs::symlink_metadata(beneath(top, path, false));
                let directory = stood.is_ok_and(|status| status.is_dir());
                assert!(!directory, "{path}: a link replaces no directory");
                planted(top, path, Value::Null);
                let mut link = Object::new();
                link.insert("link", Value::String(target.into()));
                planted(top, path, Value::Object(link));
            }
            Sparse(path, length) => {
                write(top, path, "");
                let file = fs::File::options()
                    .write(true)
                    .open(beneath(top, path, true));
                let sized = file.and_then(|file| file.set_len(length));
                sized.expect("the sparse file takes its length");
            }
        }
    }
}

/// One row of the table. The root commit holds the good fixture.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// What the admission would pass without the rule.
    falsifier: &'static str,
    /// Committed behind the root: the merge base of `origin/main` and `HEAD`.
    base: &'static [&'static [Edit]],
    /// Committed behind the base as `origin/main`, on a line that `HEAD` does not reach. With no
    /// such edit `origin/main` names the base, as at a landing.
    ahead: &'static [&'static [Edit]],
    /// Committed behind the base on the head's own line, as `HEAD`.
    tip: &'static [&'static [Edit]],
    /// Committed on a branch off the base that the head's line then takes in by a merge commit,
    /// so that `HEAD` reaches the branch's commit through its second parent alone.
    side: &'static [&'static [Edit]],
    /// Whether the repository names its objects by SHA-256, where 40 digits are a part of an id.
    long: bool,
    /// Left in the working tree.
    head: &'static [&'static [Edit]],
    /// The arguments behind `admit`.
    args: &'static [&'static str],
    /// Each refusal of the report in its order: the code, the record and a part of the reason,
    /// or with `$` behind it the reason's end.
    refused: &'static [(&'static str, &'static str, &'static str)],
    /// The report's `ledgers`, and none for a report without the member.
    read: &'static [&'static str],
    /// The end of the one notice line the run prints, and empty for a run that prints none.
    notice: &'static str,
}

/// What a run of the tool left: its exit status, its standard output and its standard error.
#[derive(Debug, PartialEq, Eq)]
struct Ran(u8, String, String);

/// `ran` builds the case's history over the fixture and runs `admit` with its arguments.
fn ran(case: &Case) -> Ran {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    fixture(&top);
    let run = |words: &[&str]| {
        let printed = git(&top, words).unwrap_or_else(|failure| panic!("{}: {failure}", case.name));
        String::from_utf8(printed)
            .expect("git prints UTF-8")
            .trim()
            .to_owned()
    };
    let committed = |message: &str| {
        run(&["add", "-A"]);
        run(&["commit", "-q", "--allow-empty", "-m", message]);
        run(&["rev-parse", "HEAD"])
    };
    let format = if case.long { "sha256" } else { "sha1" };
    let made = fs::symlink_metadata(top.join(".git")).is_err();
    assert!(
        made,
        "{}: the harness alone makes the repository",
        case.name
    );
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        &format!("--object-format={format}"),
        "--template=",
    ]);
    let root = committed("the root");
    let short = root[..40].to_owned();
    run(&["checkout", "-q", "-b", "apart"]);
    let apart = committed("a commit apart");
    run(&["checkout", "-q", "main"]);
    run(&["tag", "-a", "-m", "the tag", "tagged", &root]);
    let tag = run(&["rev-parse", "tagged"]);
    let mut commits = vec![
        ("{root}", root),
        ("{short}", short),
        ("{apart}", apart),
        ("{tag}", tag),
    ];
    apply(&top, case.base, &commits);
    committed("the base");
    if !case.ahead.is_empty() {
        run(&["checkout", "-q", "-b", "ahead"]);
        apply(&top, case.ahead, &commits);
        commits.push(("{ahead}", committed("past the base")));
    }
    run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run(&["checkout", "-q", "main"]);
    if !case.side.is_empty() {
        run(&["checkout", "-q", "-b", "side"]);
        apply(&top, case.side, &commits);
        commits.push(("{side}", committed("a commit of a side branch")));
        run(&["checkout", "-q", "main"]);
        run(&["merge", "-q", "--no-ff", "-m", "the merge", "side"]);
    }
    if !case.tip.is_empty() {
        apply(&top, case.tip, &commits);
        commits.push(("{tip}", committed("the tip")));
    }
    // A reader leaves the checkout as it found it. A sparse file past the read limit is not
    // read here either: it is written behind the first snapshot and taken away ahead of the
    // second, so every other file of the checkout is compared around the run.
    let sparse = |edit: &Edit| matches!(edit, Sparse(..));
    let edits = case.head.iter().copied().flatten().copied();
    let (large, rest): (Vec<Edit>, Vec<Edit>) = edits.partition(sparse);
    apply(&top, &[&rest], &commits);
    let before = snapshot(&top);
    apply(&top, &[&large], &commits);
    let word = |word: &str| match word {
        NO_UTF8 => OsString::from_vec(b"verification/e/ledger\xff.json".to_vec()),
        word => OsString::from(word),
    };
    let args: Vec<OsString> = std::iter::once("admit")
        .chain(case.args.iter().copied())
        .map(word)
        .collect();
    let (code, stdout, stderr) =
        CommandLine.run(&top, &args, &[("PATH".into(), "/usr/bin:/bin".into())]);
    for edit in &large {
        if let Sparse(path, _) = edit {
            planted(&top, path, Value::Null);
        }
    }
    let unchanged = snapshot(&top) == before;
    assert!(unchanged, "{}: the run changed the checkout", case.name);
    let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
    Ran(
        code,
        stdout,
        String::from_utf8(stderr).expect("the notices are UTF-8"),
    )
}

/// `difference` says how a run of `case` departs from what the case states, and `None` where it
/// holds each of the case's refusals in order, by code, record and reason, and no other. The
/// report is the admission's: its `command`, the exit status as its `code`, `credited` for a run
/// with no refusal alone and `refusals` as an array. No reason holds a control character, so
/// each refusal prints as one line, and a reason is a text. A stated notice is the end of the
/// run's one notice line, a line of standard error that opens with the tool's name and
/// `ledger-left`, so the properties a notice names are held to their last. A case that reads no
/// ledger holds no `ledgers` member, a null one among them.
fn difference(case: &Case, Ran(code, stdout, stderr): &Ran) -> Option<String> {
    let report = &json::parse(stdout).unwrap_or(Value::Null);
    let text = |value: &Value| match value {
        Value::String(text) => text.to_str().unwrap_or_default().to_owned(),
        other => json::line(other),
    };
    let keyed = |name: &str| matches!(report, Value::Object(report) if report.get(name).is_some());
    let list = |name: &str| match member(report, name) {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let refusals = list("refusals");
    let headed = member(report, "command") == &Value::String("admit".into())
        && json::line(member(report, "code")) == code.to_string()
        && member(report, "credited") == &Value::Bool(*code == 0)
        && matches!(member(report, "refusals"), Value::Array(_));
    let found: Vec<(String, String)> = refusals
        .iter()
        .map(|refusal| {
            (
                text(member(refusal, "code")),
                text(member(refusal, "record")),
            )
        })
        .collect();
    let stated: Vec<(String, String)> = case
        .refused
        .iter()
        .map(|(code, record, _)| ((*code).to_owned(), (*record).to_owned()))
        .collect();
    let held = |reason: &str, part: &str| match part.strip_suffix('$') {
        Some(end) => reason.ends_with(end),
        None => reason.contains(part),
    };
    let reasons = refusals
        .iter()
        .zip(case.refused)
        .all(|(refusal, (_, _, part))| {
            let reason = member(refusal, "reason");
            matches!(reason, Value::String(_)) && held(&text(reason), part)
        });
    let lined = refusals
        .iter()
        .all(|refusal| !text(member(refusal, "reason")).contains(char::is_control));
    let read: Vec<String> = list("ledgers").iter().map(text).collect();
    let unread = case.read.is_empty() && keyed("ledgers");
    let left: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("verify-receipts: ledger-left: "))
        .collect();
    let noticed = match case.notice {
        "" => left.is_empty(),
        end => left.len() == 1 && left[0].ends_with(end),
    };
    let holds = found == stated
        && reasons
        && lined
        && read == case.read
        && !unread
        && noticed
        && *code == u8::from(!case.refused.is_empty())
        && headed
        && member(report, "crash") == &Value::Null;
    (!holds).then(|| {
        format!(
            "{}: exit {code}, report {stdout}, standard error {stderr}",
            case.name
        )
    })
}

const P: &str = "e-unlink-only-after-restores";
const ROW: &str = "e-unit-one-holds";
const JUDGE: &str = "rows/1/judge";
const STATUS: &str = "properties/0/status";
const BOUNDS: &str = "properties/0/bounds";
const NOTED: &str = "properties/0/check";
const REF: &str = "properties/0/intent/ref";
const HELD: &str = r#""held-bounded""#;
const CHECK: &str = r#""quint:binder-unlink-only-after-restores-model@{root}""#;
const UNREACHED: &str =
    r#""quint:binder-unlink-only-after-restores-model@0123456789012345678901234567890123456789""#;
const CHECK_APART: &str = r#""quint:binder-unlink-only-after-restores-model@{apart}""#;
const CHECK_TAG: &str = r#""quint:binder-unlink-only-after-restores-model@{tag}""#;
const CHECK_RECORD: &str = r#""quint:unit-one@{root}""#;
const CHECK_JOB: &str = r#""workspace:binder-unlink-only-after-restores-model@{root}""#;
const CHECK_AHEAD: &str = r#""quint:binder-unlink-only-after-restores-model@{ahead}""#;
const CHECK_TIP: &str = r#""quint:binder-unlink-only-after-restores-model@{tip}""#;
const RECORD_TIP: &str = r#"{"status": "held-bounded", "bounds": "two binders", "check": "quint:binder-unlink-only-after-restores-model@{tip}"}"#;
const CHECK_SHORT: &str = r#""quint:binder-unlink-only-after-restores-model@{short}""#;
const RECORD_SHORT: &str = r#"{"status": "held-bounded", "bounds": "two binders", "check": "quint:binder-unlink-only-after-restores-model@{short}"}"#;
const CHECK_SIDE: &str = r#""quint:binder-unlink-only-after-restores-model@{side}""#;
const RECORD_SIDE: &str = r#"{"status": "held-bounded", "bounds": "two binders", "check": "quint:binder-unlink-only-after-restores-model@{side}"}"#;
/// A second property, which links the binder's record, and a third, which links none.
const SECOND: &str = r#"{"id": "e-second", "target": "e-binder-restore-model", "name": "Second", "status": "unchecked", "bounds": null, "check": null, "intent": {"kind": "design-doc", "ref": "verification/obligations.json, record binder-unlink-only-after-restores-model"}}"#;
const THIRD: &str = r#"{"id": "e-third", "target": "e-binder-restore-model", "name": "Third", "status": "unchecked", "bounds": null, "check": null, "intent": {"kind": "design-doc", "ref": "another statement"}}"#;
/// A case of the binder's record where the expected-outcome file's `blocked` member names it.
const BLOCKED: &str = "blocked/binder-reach-guarded-unlink";
/// One byte more than the verifier reads of a file.
const PAST_LIMIT: u64 = (1 << 30) + 1;
/// An id whose record file's name passes the length a file's name may have.
const LONG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LONG_ID: &str = "\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"";
/// A path of more characters than a refusal shows, each of its parts a name a directory takes.
const LONG_PATH: &str = "verification/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/ledger.json";
/// A target's path of 306 bytes, 50 past what a refusal shows, that names no file.
const LONG_MISSING: &str = r#""formal/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md""#;
/// The longest id whose record file's name is a file's name, 250 bytes, and one byte more.
const ID_FITS: &str = r#""aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa""#;
const ID_PAST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ID_PAST_SET: &str = r#""aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa""#;
/// The argument that stands for a path of the fixture that is no UTF-8.
const NO_UTF8: &str = "{no-utf8}";
const REF_UNREAD: &str =
    r#""verification/obligations.json, record binder-unlink-only-after-restores-model\ud800""#;
const RECORD_FILE: &str = r#"{"status": "held-bounded", "bounds": "two binders", "check": "quint:binder-unlink-only-after-restores-model@{root}"}"#;
/// The credit of the fixture's property at the root commit: its three values and its record file.
const CREDIT: &[Edit] = &[
    Set(F, STATUS, HELD),
    Set(F, BOUNDS, r#""two binders""#),
    Set(F, NOTED, CHECK),
    Write(FILED, RECORD_FILE),
];
const BASE: &[&str] = &["--base", "origin/main"];

/// The good fixture with no argument and no refusal, and the same with one ledger named, alone
/// or behind the base: each row of the table starts from one of them.
#[rustfmt::skip]
const GOOD: Case = Case {
    name: "", falsifier: "", base: &[], ahead: &[], tip: &[], side: &[], long: false, head: &[], args: &[], refused: &[], read: &[], notice: "",
};
const ON_E: Case = Case {
    args: &["--ledger", E],
    read: &[E],
    ..GOOD
};
const ON_F: Case = Case {
    args: &["--ledger", F],
    read: &[F],
    ..GOOD
};
const BASE_E: Case = Case {
    args: &["--base", "origin/main", "--ledger", E],
    ..ON_E
};
const BASE_F: Case = Case {
    args: &["--base", "origin/main", "--ledger", F],
    ..ON_F
};

/// The judge of the fixture's row `e-unit-one-holds` with one word changed, and the row's own.
const J_RECORD: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-nine""#;
const J_JOB: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job quint --record unit-one""#;
const J_ROW: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-release-keeps-the-record --job workspace --record unit-one""#;
const J_LEDGER: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/b/ledger.json --row e-unit-one-holds --job workspace --record unit-one""#;
const J_FORM: &str = r#""scripts/tool.sh verify-receipts row --row e-unit-one-holds --job workspace --record unit-one""#;
const J_UNREAD: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job ledger --record ledger-one""#;
const J_DASH: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row -1 --job workspace --record unit-one""#;
const J_OWN: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one""#;

/// The table: each falsifier of PT1 to PT3 and of the readings beside them (what a named file
/// is, the list of ledgers, the entries the rule cannot read as a link), refused by name.
#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "every link of a row and of a property resolves",
        falsifier: "PT1, PT2: a good link is refused",
        args: &["--ledger", E, "--ledger", B, "--ledger", F], read: &[E, B, F], ..GOOD },
    Case { name: "a row names a record the catalog lacks",
        falsifier: "PT1: a row with a wrong record passes",
        head: &[&[Set(E, JUDGE, J_RECORD)]],
        refused: &[("ledger-link", ROW, "holds no record unit-nine of the job workspace")], ..ON_E },
    Case { name: "a row names another job than its record's",
        falsifier: "PT1: a row with a wrong job passes",
        head: &[&[Set(E, JUDGE, J_JOB)]],
        refused: &[("ledger-link", ROW, "holds no record unit-one of the job quint")], ..ON_E },
    Case { name: "a row names another row",
        falsifier: "PT1: a row with a wrong row id passes",
        head: &[&[Set(E, JUDGE, J_ROW)]],
        refused: &[("ledger-link", ROW, "names the row e-release-keeps-the-record, not itself")], ..ON_E },
    Case { name: "a row names another ledger's path",
        falsifier: "PT1: a row whose judge names another ledger passes",
        head: &[&[Set(E, JUDGE, J_LEDGER)]],
        refused: &[("ledger-link", ROW, "names the ledger verification/b/ledger.json, not its own")], ..ON_E },
    Case { name: "a row's judge has another form",
        falsifier: "an entry the rule cannot read as a link passes",
        head: &[&[Set(E, JUDGE, J_FORM)]],
        refused: &[("ledger-no-link", ROW, "its judge is not")], ..ON_E },
    Case { name: "a row links a record of a job the rule reads no link to",
        falsifier: "a link the rule has no reading of passes",
        head: &[&[Set(E, JUDGE, J_UNREAD)]],
        refused: &[("ledger-link", ROW, "reads no link of a row to a record of the job ledger")], ..ON_E },
    Case { name: "a property names a record the catalog lacks",
        falsifier: "PT2: a lane-backed property passes with a missing record",
        head: &[&[Set(F, REF, r#""verification/obligations.json, record binder-no-such-model""#)]],
        refused: &[("ledger-no-link", P, "which verification/obligations.json lacks")], ..ON_F },
    Case { name: "a property names the catalog in another form",
        falsifier: "an entry the rule cannot read as a link passes",
        head: &[&[Set(F, REF, r#""verification/obligations.json record binder-unlink-only-after-restores-model""#)]],
        refused: &[("ledger-no-link", P, "names the catalog and is not")], ..ON_F },
    Case { name: "a property with no link carries a lane's check",
        falsifier: "a lane's credit stands on an entry the rule cannot read as a link",
        head: &[&[Set(F, REF, r#""the owner's statement""#), Set(F, NOTED, CHECK)]],
        refused: &[("ledger-no-link", P, "its check has a lane's form")], ..ON_F },
    Case { name: "a property with no link and no lane check is left to the formal validator, by name",
        falsifier: "a property is left to a validator silently",
        head: &[&[Set(F, REF, r#""the owner's statement""#)]],
        notice: "ledger-left: formal/ledger.json: the rule reads no link of these properties and leaves them to the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "the target's artifact is another directory than the Quint lane's",
        falsifier: "PT2: a Quint target passes on a model the lane does not read",
        head: &[&[Write("verification/x.qnt", "module x {}\n"), Set(F, "targets/0/artifact", r#""verification""#),
            Set(F, "targets/0/paths", r#"["verification/x.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]"#)]],
        refused: &[("ledger-link", P, "its target's artifact is not quint, the directory the Quint lane reads its models from")], ..ON_F },
    Case { name: "a property links a record of a job the rule reads no link to",
        falsifier: "a link the rule has no reading of passes",
        head: &[&[Set(F, REF, r#""verification/obligations.json, record unit-one""#)]],
        refused: &[("ledger-link", P, "reads no link of a property to the record unit-one")], ..ON_F },
    Case { name: "a held status with its evidence form stands",
        falsifier: "PT2: a held property with its check, bounds and record file is refused",
        base: &[CREDIT], ..BASE_F },
    Case { name: "a held status without its check",
        falsifier: "PT2: a held status passes without its check",
        head: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""two binders""#)]],
        refused: &[("ledger-held", P, "its check is not")], ..ON_F },
    Case { name: "a held status without its bounds",
        falsifier: "PT2: a held status passes without its bounds",
        head: &[CREDIT, &[Set(F, BOUNDS, "null")]],
        refused: &[("ledger-held", P, "it holds no bounds text")], ..ON_F },
    Case { name: "a held status without its record file",
        falsifier: "PT2: a held status passes without its record file",
        head: &[CREDIT, &[Remove(FILED)]],
        refused: &[("ledger-held", P, "does not hold exactly its status, bounds and check")], ..ON_F },
    Case { name: "a record file with a fourth member",
        falsifier: "PT2: a record file of other members than the three passes",
        head: &[CREDIT, &[Set(FILED, "commit", r#""{root}""#)]],
        refused: &[("ledger-held", P, "does not hold exactly its status, bounds and check")], ..ON_F },
    Case { name: "an unchecked property with a record file",
        falsifier: "PT2: an unchecked property keeps a record file",
        head: &[&[Write(FILED, "{}")]],
        refused: &[("ledger-held", P, "reads unchecked and carries")], ..ON_F },
    Case { name: "an unchecked property with a check",
        falsifier: "PT2: an unchecked property keeps the check of a credit",
        head: &[&[Set(F, NOTED, CHECK)]],
        refused: &[("ledger-held", P, "reads unchecked and carries")], ..ON_F },
    Case { name: "an unchecked property with a bounds text",
        falsifier: "PT2: an unchecked property keeps the bounds of a credit",
        head: &[&[Set(F, BOUNDS, r#""two binders""#)]],
        refused: &[("ledger-held", P, "reads unchecked and carries")], ..ON_F },
    Case { name: "an unchecked property whose id gives no path of a record file",
        falsifier: "PT2: an unchecked property keeps a record file at a path the rule does not read",
        head: &[&[Set(F, "properties/0/id", r#""e unlink""#), Write("formal/records/properties/e unlink.json", "{}")]],
        refused: &[("ledger-held", "e unlink", "which is no path the rule reads")], ..ON_F },
    Case { name: "a property whose intent.ref names the catalog in a text that is no UTF-8",
        falsifier: "a link the rule cannot read is left to the formal validator",
        head: &[&[Set(F, REF, REF_UNREAD)]],
        refused: &[("ledger-no-link", P, "its intent.ref names the catalog")], ..ON_F },
    Case { name: "the target's paths hold an entry that is no text",
        falsifier: "PT2: a target passes with a path the rule cannot read",
        head: &[&[Set(F, "targets/0/paths", r#"["quint/binder.qnt", 7]"#)]],
        refused: &[("ledger-link", P, "its target's paths are no array of texts")], ..ON_F },
    Case { name: "the target's model is no .qnt file",
        falsifier: "PT2: a Quint target passes with no model among its paths",
        head: &[&[Write("quint/notes.txt", "x\n"),
            Set(F, "targets/0/paths", r#"["quint/notes.txt", "crates/kestrike-tools/src/quint_check/binder.rs"]"#)]],
        refused: &[("ledger-link", P, "hold no .qnt model directly under quint/")], ..ON_F },
    Case { name: "a record file whose check is another than the property's",
        falsifier: "PT2: a record file passes that holds another check",
        head: &[CREDIT, &[Set(FILED, "check", CHECK_APART)]],
        refused: &[("ledger-held", P, "does not hold exactly its status, bounds and check")], ..ON_F },
    Case { name: "an unchecked property with a link at its record file's path",
        falsifier: "PT2: an unchecked property keeps a record file that stands elsewhere",
        head: &[&[Write("formal/records/properties/another.json", "{}"), Link(FILED, "another.json")]],
        refused: &[("ledger-held", P, "reads unchecked and carries")], ..ON_F },
    Case { name: "a held status whose bounds are blank",
        falsifier: "PT2: a held status passes on a bounds text that states nothing",
        head: &[CREDIT, &[Set(F, BOUNDS, r#""  ""#), Set(FILED, "bounds", r#""  ""#)]],
        refused: &[("ledger-held", P, "it holds no bounds text")], ..ON_F },
    Case { name: "a record file that holds another value than the property",
        falsifier: "PT2: a record file of the three members passes whatever they hold",
        head: &[CREDIT, &[Set(FILED, "bounds", r#""three binders""#)]],
        refused: &[("ledger-held", P, "does not hold exactly its status, bounds and check")], ..ON_F },
    Case { name: "a record file that is a link",
        falsifier: "PT2: a held status passes on a record file that stands elsewhere",
        head: &[CREDIT, &[Write("formal/records/properties/kept.json", RECORD_FILE), Link(FILED, "kept.json")]],
        refused: &[("ledger-held", P, "does not hold exactly its status, bounds and check")], ..ON_F },
    Case { name: "a property whose target the ledger lacks",
        falsifier: "PT2: a lane-backed property passes with no target",
        head: &[&[Set(F, "properties/0/target", r#""e-none""#)]],
        refused: &[("ledger-link", P, "formal/ledger.json: property e-unlink-only-after-restores: its target is no target of the ledger")], ..ON_F },
    Case { name: "the target holds one file of the runner's directory as its model and its runner",
        falsifier: "PT2: a Quint target passes that names no model of the lane",
        head: &[&[Write("crates/kestrike-tools/src/quint_check/x.qnt", "module x {}\n"),
            Set(F, "targets/0/artifact", r#""crates/kestrike-tools/src/quint_check""#),
            Set(F, "targets/0/paths", r#"["crates/kestrike-tools/src/quint_check/x.qnt"]"#)]],
        refused: &[("ledger-link", P, "its target's artifact is not quint")], ..ON_F },
    Case { name: "an unchecked property beside a file where its records' directory would stand",
        falsifier: "a path through a file ends the judgment with no report, or passes as no entry",
        head: &[&[Write("formal/records", "no directory\n")]],
        refused: &[("ledger-held", P, "reads unchecked and carries")], ..ON_F },
    Case { name: "an unchecked property whose id gives a name the system refuses",
        falsifier: "an id ends the judgment with no report",
        head: &[&[Write("formal/records/properties/another.json", "{}"), Set(F, "properties/0/id", LONG_ID)]],
        refused: &[("ledger-held", LONG, "which is no path the rule reads")], ..ON_F },
    Case { name: "an entry whose id holds a line feed",
        falsifier: "a refusal or a notice that names an entry prints a line of the entry's own",
        head: &[&[Set(E, "rows/1/id", r#""a\nverify-receipts: another line""#)]], args: &["--ledger", E],
        refused: &[("ledger-file", E, "with a control character")], ..GOOD },
    Case { name: "a record file whose status is another than the property's",
        falsifier: "PT2: a record file passes that holds another status",
        head: &[CREDIT, &[Set(FILED, "status", r#""unchecked""#)]],
        refused: &[("ledger-held", P, "does not hold exactly its status, bounds and check")], ..ON_F },
    Case { name: "a ledger at the checkout's top with a file at its property's record path",
        falsifier: "PT2: a record file passes beside a ledger with no directory in its path",
        head: &[&[Write("ledger.json", FORMAL), Write("records/properties/e-unlink-only-after-restores.json", "{}")]],
        args: &["--ledger", "ledger.json"], read: &["ledger.json"],
        refused: &[("ledger-held", P, "the record file records/properties/e-unlink-only-after-restores.json")], ..GOOD },
    Case { name: "the target's paths hold no file of the case runner's directory",
        falsifier: "PT2: a Quint target passes whose paths hold no runner file",
        head: &[&[Set(F, "targets/0/paths", r#"["quint/binder.qnt"]"#)]],
        refused: &[("ledger-link", P, "beside a file under crates/kestrike-tools/src/quint_check/")], ..ON_F },
    Case { name: "the target's model stands in a directory below its artifact",
        falsifier: "PT2: a Quint target passes on a model file the runner does not read",
        head: &[&[Write("quint/below/binder.qnt", "module binder {}\n"),
            Set(F, "targets/0/paths", r#"["quint/below/binder.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]"#)]],
        refused: &[("ledger-link", P, "hold no .qnt model directly under quint/")], ..ON_F },
    Case { name: "a path of the target is a link",
        falsifier: "PT2: a target's path passes that names a file elsewhere",
        head: &[&[Link("quint/linked.qnt", "binder.qnt"),
            Set(F, "targets/0/paths", r#"["quint/linked.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]"#)]],
        refused: &[("ledger-link", P, "its target's path \"quint/linked.qnt\" is no file of the tree")], ..ON_F },
    Case { name: "a status the credit job does not write",
        falsifier: "PT2: a lane-backed property stands under a status other than held-bounded",
        head: &[CREDIT, &[Set(F, STATUS, r#""proved-model""#)]],
        refused: &[("ledger-held", P, "its status is none a lane-backed property reads")], ..ON_F },
    Case { name: "a check whose commit the repository does not hold",
        falsifier: "PT2: a check passes whose commit the head does not reach",
        head: &[CREDIT, &[Set(F, NOTED, UNREACHED), Set(FILED, "check", UNREACHED)]],
        refused: &[("ledger-held", P, "its check names 0123456789012345678901234567890123456789, which is no commit the head reaches")], ..ON_F },
    Case { name: "a check whose commit stands on a branch the head does not reach",
        falsifier: "PT2: a check passes on a commit that exists and is no ancestor of the head",
        head: &[CREDIT, &[Set(F, NOTED, CHECK_APART), Set(FILED, "check", CHECK_APART)]],
        refused: &[("ledger-held", P, "which is no commit the head reaches")], ..ON_F },
    Case { name: "a check that names an annotated tag of a commit the head reaches",
        falsifier: "PT2: a check passes that names no commit",
        head: &[CREDIT, &[Set(F, NOTED, CHECK_TAG), Set(FILED, "check", CHECK_TAG)]],
        refused: &[("ledger-held", P, "which is no commit the head reaches")], ..ON_F },
    Case { name: "a check of another record than the property links",
        falsifier: "PT2: a held status passes on the check of another record",
        head: &[CREDIT, &[Set(F, NOTED, CHECK_RECORD), Set(FILED, "check", CHECK_RECORD)]],
        refused: &[("ledger-held", P, "its check is not")], ..ON_F },
    Case { name: "a check of another job than the record's",
        falsifier: "PT2: a held status passes on the check of another lane",
        head: &[CREDIT, &[Set(F, NOTED, CHECK_JOB), Set(FILED, "check", CHECK_JOB)]],
        refused: &[("ledger-held", P, "its check is not")], ..ON_F },
    Case { name: "no ledger named and no list: a broken ledger of the tree is not read",
        falsifier: "PT3: the report changes where no ledger is named",
        head: &[&[Set(E, JUDGE, J_FORM)]], ..GOOD },
    Case { name: "a named ledger the base holds and the head lacks",
        falsifier: "PT3: a deleted ledger passes",
        head: &[&[Remove(E)]], read: &[],
        refused: &[("ledger-deleted", E, "the base holds this ledger")], ..BASE_E },
    Case { name: "a named path neither side holds is refused as an argument",
        falsifier: "PT3: a path that names no ledger passes",
        args: &["--base", "origin/main", "--ledger", "verification/none/ledger.json"],
        refused: &[("ledger-argument", "verification/none/ledger.json", "and no ledger of the base")], ..GOOD },
    Case { name: "a named path the head lacks, with no base named",
        falsifier: "a refusal states what a base holds that the run did not read",
        args: &["--ledger", "verification/none/ledger.json"],
        refused: &[("ledger-argument", "verification/none/ledger.json", "is no regular file below the top of the tree$")], ..GOOD },
    Case { name: "a file of the tree that holds rows and is no ledger is refused entry by entry",
        falsifier: "a path named by mistake passes as a ledger",
        args: &["--ledger", "scripts/test-registry.json"], read: &["scripts/test-registry.json"],
        refused: &[("ledger-no-link", "guest::binds", "scripts/test-registry.json: row guest::binds: its judge is not")], ..GOOD },
    Case { name: "a JSON file of neither kind is no ledger",
        falsifier: "PT3: a path that is no ledger passes",
        args: &["--ledger", "scripts/test-inventory.json"],
        refused: &[("ledger-file", "scripts/test-inventory.json", "it is no ledger")], ..GOOD },
    Case { name: "a ledger that repeats a member's name",
        falsifier: "an entry passes under one of two readings of its text",
        head: &[&[Write(B, r#"{"rows": [{"id": "r", "status": "open", "status": "credited"}]}"#)]],
        args: &["--ledger", B],
        refused: &[("ledger-file", B, "it is no strict JSON: repeats the member 'status'")], ..GOOD },
    Case { name: "two verification ledgers in two directories hold one row id and are judged apart",
        falsifier: "a row of one ledger passes on the link of another ledger's row",
        head: &[&[Set(B, "rows/0/judge", J_OWN)]], args: &["--ledger", E, "--ledger", B], read: &[E, B],
        refused: &[("ledger-link", ROW, "verification/b/ledger.json: row e-unit-one-holds: its judge names the ledger verification/e/ledger.json, not its own")], ..GOOD },
    Case { name: "with no ledger named, the list's ledgers are read, each apart",
        falsifier: "a listed ledger is not read at a landing",
        head: &[&[Write(LIST, "verification/e/ledger.json\nverification/b/ledger.json\nformal/ledger.json\n"), Set(B, "rows/0/judge", J_OWN)]],
        read: &[E, B, F],
        refused: &[("ledger-link", ROW, "verification/b/ledger.json: row e-unit-one-holds")], ..GOOD },
    Case { name: "a listed path that is no file of the tree",
        falsifier: "a list that names a missing ledger passes",
        head: &[&[Write(LIST, "verification/none/ledger.json\n")]],
        refused: &[("ledger-list", "verification/none/ledger.json", "verification/ledgers.txt names it")], ..GOOD },
    Case { name: "a listed file that is no ledger",
        falsifier: "a list that names a file of another form passes",
        head: &[&[Write(LIST, "scripts/test-inventory.json\n")]],
        refused: &[("ledger-file", "scripts/test-inventory.json", "it is no ledger")], ..GOOD },
    Case { name: "a line of another form than a path",
        falsifier: "a list the rule cannot read passes",
        head: &[&[Write(LIST, "verification/e/ledger.json \n")]],
        refused: &[("ledger-list", LIST, "is no path below the checkout's top")], ..GOOD },
    Case { name: "a line leaves the list",
        falsifier: "a ledger leaves the admission by the removal of its line",
        base: &[&[Write(LIST, "verification/e/ledger.json\nverification/b/ledger.json\n")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not")], ..GOOD },
    Case { name: "the list and its ledger leave together",
        falsifier: "the deletion of the list passes the deletion of a listed ledger",
        base: &[&[Write(LIST, "verification/b/ledger.json\n")]], head: &[&[Remove(LIST), Remove(B)]], args: BASE,
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not")], ..GOOD },
    Case { name: "a listed ledger the head lacks",
        falsifier: "PT3: a deleted ledger passes where the list still names it",
        base: &[&[Write(LIST, "verification/b/ledger.json\n")]], head: &[&[Remove(B)]], args: BASE,
        refused: &[("ledger-deleted", B, "the base holds this ledger")], ..GOOD },
    Case { name: "a list that is a link",
        falsifier: "a list read through a link leaves the base's comparison with the link's text",
        head: &[&[Write("verification/list.txt", "verification/e/ledger.json\n"), Link(LIST, "list.txt")]],
        refused: &[("ledger-list", LIST, "it is no regular file of the tree")], ..GOOD },
    Case { name: "a list with no final line feed",
        falsifier: "a list the rule cannot read passes",
        head: &[&[Write(LIST, "verification/e/ledger.json")]],
        refused: &[("ledger-list", LIST, "its last line ends with no line feed")], ..GOOD },
    Case { name: "a list that names a path twice",
        falsifier: "a list the rule cannot read passes",
        head: &[&[Write(LIST, "verification/e/ledger.json\nverification/e/ledger.json\n")]],
        refused: &[("ledger-list", LIST, "it names verification/e/ledger.json twice")], ..GOOD },
    Case { name: "a list that is no UTF-8",
        falsifier: "a line the rule cannot spell is read under another name",
        head: &[&[Write("verification/e/ledger\u{fffd}.json", r#"{"rows": []}"#), Bytes(LIST, b"verification/e/ledger\xff.json\n")]],
        refused: &[("ledger-list", LIST, "it is no UTF-8")], ..GOOD },
    Case { name: "a line leaves a base's list that has no final line feed",
        falsifier: "a base's list of another form than the head's holds none of its lines",
        base: &[&[Write(LIST, "verification/e/ledger.json\nverification/b/ledger.json")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not")], ..GOOD },
    Case { name: "a named ledger is read in the list's place",
        falsifier: "a command that names its ledgers reads another set than it names",
        head: &[&[Write(LIST, "verification/b/ledger.json\n"), Set(B, "rows/0/judge", J_OWN)]], ..ON_E },
    Case { name: "a ledger named twice is read once",
        falsifier: "a repeated argument doubles the ledger's refusals",
        head: &[&[Set(E, JUDGE, J_FORM)]], args: &["--ledger", E, "--ledger", E],
        refused: &[("ledger-no-link", ROW, "its judge is not")], ..ON_E },
    Case { name: "a named path in another spelling than the one below the top",
        falsifier: "PT3: a path that names no ledger's place passes",
        args: &["--ledger", "./verification/e/ledger.json"],
        refused: &[("ledger-argument", "./verification/e/ledger.json", "is no path below the checkout's top")], ..GOOD },
    Case { name: "a ledger with an entry that holds no id",
        falsifier: "an entry the rule cannot name is passed over",
        head: &[&[Write(B, r#"{"rows": [{"status": "credited"}]}"#)]], args: &["--ledger", B],
        refused: &[("ledger-file", B, "its rows are no array of objects with a text id each")], ..GOOD },
    Case { name: "a ledger that holds one id twice",
        falsifier: "an entry read by its id is another entry of that id",
        head: &[&[Write(B, r#"{"rows": [{"id": "r"}, {"id": "r"}]}"#)]], args: &["--ledger", B],
        refused: &[("ledger-file", B, "its entries hold the id r twice")], ..GOOD },
    Case { name: "a file that holds rows beside properties",
        falsifier: "a property stands unjudged in a file read as a verification ledger",
        head: &[&[Write(B, r#"{"rows": [], "properties": [{"id": "p", "status": "held-bounded"}]}"#)]],
        args: &["--ledger", B],
        refused: &[("ledger-file", B, "it is no ledger")], ..GOOD },
    Case { name: "a target and a property of one id",
        falsifier: "an entry read by its id is another entry of that id",
        head: &[&[Set(F, "targets/0/id", r#""e-unlink-only-after-restores""#), Set(F, "properties/0/target", r#""e-unlink-only-after-restores""#)]],
        args: &["--ledger", F],
        refused: &[("ledger-file", F, "its entries hold the id e-unlink-only-after-restores twice")], ..GOOD },
    Case { name: "a named path that is a directory, on both sides",
        falsifier: "PT3: a path that names no file passes",
        args: &["--base", "origin/main", "--ledger", "verification/e"],
        refused: &[("ledger-argument", "verification/e", "is no regular file below the top of the tree")], ..GOOD },
    Case { name: "a named path that is no UTF-8",
        falsifier: "a path the rule cannot spell is read under another name",
        head: &[&[Write("verification/e/ledger\u{fffd}.json", r#"{"rows": []}"#)]],
        args: &["--ledger", NO_UTF8],
        refused: &[("ledger-argument", "verification/e/ledger\u{fffd}.json", "is no UTF-8")], ..GOOD },
    Case { name: "a named path that Git reads as a pathspec",
        falsifier: "a path ends the judgment with no refusal of the report",
        args: &["--base", "origin/main", "--ledger", ":!x"],
        refused: &[("ledger-argument", ":!x", "and no ledger of the base")], ..GOOD },
    Case { name: "a named path that the base holds as no ledger",
        falsifier: "PT3: a file that was no ledger is refused as a deleted ledger",
        base: &[&[Write("verification/n/ledger.json", "{}")]], head: &[&[Remove("verification/n/ledger.json")]],
        args: &["--base", "origin/main", "--ledger", "verification/n/ledger.json"],
        refused: &[("ledger-argument", "verification/n/ledger.json", "and no ledger of the base")], ..GOOD },
    Case { name: "a named run holds the list to no base",
        falsifier: "a command that names its ledgers is held to a list it does not read",
        base: &[&[Write(LIST, "verification/e/ledger.json\nverification/b/ledger.json\n")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], ..BASE_E },
    Case { name: "a base's list with a line that is no path beside a line the head drops",
        falsifier: "a base's list with one line that is no path holds none of its lines",
        base: &[&[Write(LIST, "verification/e/ledger.json \nverification/b/ledger.json\n")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not")], ..GOOD },
    Case { name: "the base ref's tip holds a ledger the merge base and the head lack",
        falsifier: "PT3: a ledger is held to the tip of the base ref, which the head does not reach",
        ahead: &[&[Write("verification/n/ledger.json", r#"{"rows": []}"#)]],
        args: &["--base", "origin/main", "--ledger", "verification/n/ledger.json"],
        refused: &[("ledger-argument", "verification/n/ledger.json", "and no ledger of the base")], ..GOOD },
    Case { name: "a ledger removed in a commit of the head, behind the merge base",
        falsifier: "PT3: the base is read at the head's own commit",
        tip: &[&[Remove(E)]], refused: &[("ledger-deleted", E, "the base holds this ledger")], read: &[], ..BASE_E },
    Case { name: "a line dropped from the list in a commit of the head, behind the merge base",
        falsifier: "the list is held to the head's own commit",
        base: &[&[Write(LIST, "verification/e/ledger.json\nverification/b/ledger.json\n")]],
        tip: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not")], ..GOOD },
    Case { name: "a check that names a commit of the head, behind the merge base",
        falsifier: "PT2: a check is held to a commit the base reaches",
        tip: &[&[Write("tip.txt", "a commit of the head\n")]],
        head: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""two binders""#), Set(F, NOTED, CHECK_TIP), Write(FILED, RECORD_TIP)]], ..BASE_F },
    Case { name: "a link that does not resolve, behind a base that holds the record",
        falsifier: "PT1: with a base, a row's link is resolved in the base's catalog",
        head: &[&[Set(CATALOG, "records/0/job", r#""ledger""#)]],
        refused: &[("ledger-link", ROW, "holds no record unit-one of the job workspace")], ..BASE_E },
    Case { name: "a missing file, behind a base that holds it",
        falsifier: "PT2: with a base, a target's files are read at the base",
        head: &[&[Remove(RUNNER)]],
        refused: &[("ledger-link", P, "binder.rs\" is no file of the tree")], ..BASE_F },
    Case { name: "a check that names the base ref's tip, which the head does not reach",
        falsifier: "PT2: a check passes on a commit the base ref reaches and the head does not",
        ahead: &[&[Write("ahead.txt", "past the base\n")]],
        head: &[CREDIT, &[Set(F, NOTED, CHECK_AHEAD), Set(FILED, "check", CHECK_AHEAD)]],
        refused: &[("ledger-held", P, "which is no commit the head reaches")], ..BASE_F },
    Case { name: "two rows refused in the ledger's order",
        falsifier: "the rule stops at its first refusal",
        head: &[&[Set(E, "rows/0/judge", r#""no judge""#), Set(E, JUDGE, J_RECORD)]],
        refused: &[("ledger-no-link", "e-release-keeps-the-record", "its judge is not"),
            ("ledger-link", ROW, "holds no record unit-nine")], ..ON_E },
    Case { name: "the rule's refusal stands behind the contract comparison's",
        falsifier: "the rule's refusals stand ahead of the contract's in the report",
        head: &[&[Set(CATALOG, "records/0/invariant", r#""another invariant""#), Set(E, JUDGE, J_RECORD)]],
        args: &["--base", "origin/main", "--ledger", E],
        refused: &[("contract-change", "unit-one", "the invariant of unit-one differs"),
            ("ledger-link", ROW, "holds no record unit-nine")], ..ON_E },
    Case { name: "the base ref lists a ledger behind the merge base",
        falsifier: "the list is held to the tip of the base ref, which the head does not reach",
        ahead: &[&[Write(LIST, "verification/b/ledger.json\n")]], args: BASE, ..GOOD },
    Case { name: "a base's list with a line that is no UTF-8 and a line that ends in a carriage return",
        falsifier: "a line the base's list never named as a path is held as one, and a head that keeps each path is refused",
        base: &[&[Bytes(LIST, b"verification/e/ledger.json\nverification/b\xff/ledger.json\nverification/b/ledger.json\r\n")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E], ..GOOD },
    Case { name: "a base's list with a line that is no UTF-8 beside a path the head drops",
        falsifier: "a base's list with a line that is no UTF-8 holds none of its lines, or holds a path it never named",
        base: &[&[Bytes(LIST, b"verification/e/ledger.json\nverification/b\xff/ledger.json\nverification/b/ledger.json\n")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not$")], ..GOOD },
    Case { name: "a property whose intent.ref names the catalog behind ./",
        falsifier: "PT2: the catalog's path behind ./ is read as another file's, and the property is left to the formal validator",
        head: &[&[Set(F, REF, r#""./verification/obligations.json, record binder-unlink-only-after-restores-model""#)]],
        refused: &[("ledger-no-link", P, "its intent.ref names the catalog and is not")], ..ON_F },
    Case { name: "a property whose intent.ref names the catalog behind ././",
        falsifier: "PT2: the catalog's path behind a run of ./ is read as another file's, and the property is left to the formal validator",
        head: &[&[Set(F, REF, r#""././verification/obligations.json, record binder-unlink-only-after-restores-model""#)]],
        refused: &[("ledger-no-link", P, "its intent.ref names the catalog and is not")], ..ON_F },
    Case { name: "a property whose intent.ref names a file of a directory whose name ends in @",
        falsifier: "a text that names another file, with @ ahead of the catalog's path, is refused as a link to the catalog",
        head: &[&[Set(F, REF, r#""docs@verification/obligations.json, record binder-unlink-only-after-restores-model""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a property whose intent.ref names a file of an address that ends in the catalog's path",
        falsifier: "a text that names another file is refused as a link to the catalog",
        head: &[&[Set(F, REF, r#""https://example.com/verification/obligations.json""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a held status on a record whose one test is a replay",
        falsifier: "PT2: a held status stands on a record with no exhaustive check that passes",
        head: &[CREDIT, &[Set(CATALOG, "records/4/tests", r#"["connect-replay"]"#), Set(F, "targets/0/paths/2", r#""quint/session.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/replay.qnt""#)]],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a held status on a record whose one test is a run along a recipe",
        falsifier: "PT2: a held status stands on a tlc case that checks the one trace its recipe scripts",
        head: &[CREDIT, &[Set(CATALOG, "records/4/tests", r#"["binder-campaign"]"#)]],
        refused: &[("ledger-held", P, "a tlc case that expects ok, applies no mutation and follows no recipe$")], ..ON_F },
    Case { name: "a record whose tests hold a name that is no text of the language",
        falsifier: "PT2: one test name with a lone surrogate empties the list of tests, and the record's other cases pass",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""binder-safety\ud800""#)]],
        refused: &[("nonexistent-test", RECORD, ""),
            ("ledger-link", P, "which is no text of the language, so the Quint runner lists none under it")], ..ON_F },
    Case { name: "a record whose tests hold a stale case ahead of a name that is no text of the language",
        falsifier: "PT2: a name that is no text hides the record's first unlisted case, and the refusal names no case",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""binder-no-such-case""#), Set(CATALOG, "records/4/tests/4", r#""binder-safety\ud800""#)]],
        refused: &[("nonexistent-test", RECORD, "binder-no-such-case is not in the inventory"), ("nonexistent-test", RECORD, ""),
            ("ledger-link", P, r#"its record names the case "binder-no-such-case", which the Quint runner does not list"#)], ..ON_F },
    Case { name: "a record whose tests and controls are both empty lists",
        falsifier: "PT2: a record that names no case passes with an empty set of models",
        head: &[&[Set(CATALOG, "records/4/tests", "[]"), Set(CATALOG, "records/4/controls", "[]")]],
        refused: &[("malformed-record", RECORD, "needs a test or a control"), ("uncovered-lane", "quint", ""),
            ("ledger-link", P, "its record names no case that the Quint runner lists$")], ..ON_F },
    Case { name: "a held status on a record whose tests are witnesses of a reached state alone",
        falsifier: "PT2: a held status stands on cases that expect a violation",
        head: &[CREDIT, &[Set(CATALOG, "records/4/tests", r#"["binder-reach-guarded-unlink", "binder-reach-unlink-with-nothing-to-unbind"]"#)]],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "an unchecked property on a record whose one test is a replay",
        falsifier: "an unchecked property is held to the form of a credit",
        head: &[&[Set(CATALOG, "records/4/tests", r#"["connect-replay"]"#), Set(F, "targets/0/paths/2", r#""quint/session.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/replay.qnt""#)]], ..ON_F },
    Case { name: "a record names a case the Quint runner does not list beside cases it lists",
        falsifier: "PT2: a record with one stale case passes on the models of its other cases",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""binder-no-such-case""#)]],
        refused: &[("nonexistent-test", RECORD, "binder-no-such-case is not in the inventory"),
            ("ledger-link", P, r#"its record names the case "binder-no-such-case", which the Quint runner does not list"#)], ..ON_F },
    Case { name: "a record whose cases are of two families, on a target that holds one model",
        falsifier: "PT2: a target holds the model of one of its record's families alone",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""board-safety""#)]],
        refused: &[("ledger-link", P, "its target's paths hold no quint/board.qnt, a model that a case of its record reads")], ..ON_F },
    Case { name: "a record with a case of the joined model, on a target without it",
        falsifier: "PT2: a case of a projection is held to a file named for its family",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""join-typecheck""#)]],
        refused: &[("ledger-link", P, "its target's paths hold no quint/joins.qnt, a model that a case of its record reads")], ..ON_F },
    Case { name: "a record with a projection of the joined model, on a target without one of the two models it joins",
        falsifier: "PT2: a target omits a source model that a projection's case reads, and a change of that model touches no path it names",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""join-capture-suffix-safety""#), Set(F, "targets/0/paths/2", r#""quint/joins.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/capture.qnt""#)]],
        refused: &[("ledger-link", P, "its target's paths hold no quint/suffix.qnt, a model that a case of its record reads")], ..ON_F },
    Case { name: "a record with a projection of the joined model, on a target that holds each model it reads",
        falsifier: "a target that lists every model its record's cases read is refused",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""join-capture-suffix-safety""#), Set(F, "targets/0/paths/2", r#""quint/joins.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/capture.qnt""#), Set(F, "targets/0/paths/4", r#""quint/suffix.qnt""#)]], ..ON_F },
    Case { name: "a record with the replay of a connect, on a target without the replay's model",
        falsifier: "PT2: a target omits a model that a replay case reads beside its family's, and a change of that model touches no path it names",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""connect-replay""#), Set(F, "targets/0/paths/2", r#""quint/session.qnt""#)]],
        refused: &[("ledger-link", P, "its target's paths hold no quint/replay.qnt, a model that a case of its record reads")], ..ON_F },
    Case { name: "a record with the replay of a connect, on a target that holds each model it reads",
        falsifier: "a target that lists every model its record's cases read is refused",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""connect-replay""#), Set(F, "targets/0/paths/2", r#""quint/session.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/replay.qnt""#)]], ..ON_F },
    Case { name: "a held status beside a record of another shape",
        falsifier: "a record the admission refuses by name ends the run with a crash where a property is held",
        head: &[CREDIT, &[Set(CATALOG, "records/5", r#"{"id": "of-another-shape", "job": "quint"}"#)]],
        refused: &[("malformed-record", "of-another-shape", "")], ..ON_F },
    Case { name: "a named path longer than a refusal shows",
        falsifier: "one long path grows the refusal of each entry that names its ledger",
        args: &["--ledger", LONG_PATH],
        refused: &[("ledger-argument", LONG_PATH, r#"" and 73 more bytes: --ledger names it, and it is no regular file"#)], ..GOOD },
    Case { name: "a named path with a space, where a ledger stands at it",
        falsifier: "a path of two words is refused where no file stands at it and read where one does",
        head: &[&[Write("verification/e e/ledger.json", r#"{"rows": []}"#)]], args: &["--ledger", "verification/e e/ledger.json"],
        refused: &[("ledger-argument", "verification/e e/ledger.json", "is no path below the checkout's top")], ..GOOD },
    Case { name: "two properties share a target whose missing path is longer than a refusal shows",
        falsifier: "one long path of a target is copied whole into the refusal of each property that names it",
        head: &[&[Set(F, "properties/1", SECOND), Set(F, "targets/0/paths/2", LONG_MISSING)]],
        refused: &[("ledger-link", P, r#"" and 50 more bytes is no file of the tree$"#),
            ("ledger-link", "e-second", r#"" and 50 more bytes is no file of the tree$"#)], ..ON_F },
    Case { name: "a base's list of three paths, one of them twice, beside a head's list that keeps one",
        falsifier: "the base's list is held by its first dropped line alone, or by a line once for each time it stands",
        base: &[&[Write(LIST, "verification/b/ledger.json\nverification/e/ledger.json\nformal/ledger.json\nverification/b/ledger.json\n")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-list", LIST, "the base's list names verification/b/ledger.json and the head's does not$"),
            ("ledger-list", LIST, "the base's list names formal/ledger.json and the head's does not$")], ..GOOD },
    Case { name: "an unchecked property whose id gives a record file's name of 255 bytes",
        falsifier: "PT2: the bound of a record file's name counts its characters, or leaves out its extension",
        head: &[&[Set(F, "properties/0/id", ID_FITS)]], ..ON_F },
    Case { name: "an unchecked property whose id gives a record file's name of 256 bytes",
        falsifier: "PT2: the bound of a record file's name counts its characters, or leaves out its extension",
        head: &[&[Set(F, "properties/0/id", ID_PAST_SET)]],
        refused: &[("ledger-held", ID_PAST, "which is no path the rule reads")], ..ON_F },
    Case { name: "a held status on a record that names a case the Quint runner does not list",
        falsifier: "PT2: a held status stands on a record with a stale case",
        head: &[CREDIT, &[Set(CATALOG, "records/4/tests/3", r#""binder-no-such-case""#)]],
        refused: &[("nonexistent-test", RECORD, "binder-no-such-case is not in the inventory"),
            ("ledger-link", P, r#"its record names the case "binder-no-such-case", which the Quint runner does not list"#)], ..ON_F },
    Case { name: "a record whose tests hold a value that is no text",
        falsifier: "PT2: a list of tests the rule cannot read counts as a list of no test, and the record's other cases pass",
        head: &[&[Set(CATALOG, "records/4/tests/3", "7")]],
        refused: &[("malformed-record", RECORD, ""), ("uncovered-lane", "quint", ""),
            ("ledger-link", P, "its record's tests, or the tests of its controls, are no lists of texts")], ..ON_F },
    Case { name: "a held status on a record with a control whose test is no text",
        falsifier: "PT2: a control the rule cannot read is dropped, and the record's other cases pass",
        head: &[CREDIT, &[Set(CATALOG, "records/4/controls/0/test", "7")]],
        refused: &[("malformed-record", RECORD, ""), ("uncovered-lane", "quint", ""),
            ("ledger-link", P, "its record's tests, or the tests of its controls, are no lists of texts")], ..ON_F },
    Case { name: "a record whose controls are no list",
        falsifier: "PT2: controls the rule cannot read count as no control, and the record's tests pass",
        head: &[&[Set(CATALOG, "records/4/controls", "7")]],
        refused: &[("malformed-record", RECORD, ""), ("uncovered-lane", "quint", ""),
            ("ledger-link", P, "its record's tests, or the tests of its controls, are no lists of texts")], ..ON_F },
    Case { name: "a property whose intent.ref names a file whose name ends in the catalog's path behind a tilde",
        falsifier: "a text that names another file, with ~ ahead of the catalog's path, is refused as a link to the catalog",
        head: &[&[Set(F, REF, r#""backup~verification/obligations.json, record binder-unlink-only-after-restores-model""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a property whose intent.ref names a backup of the catalog",
        falsifier: "a text that names another file, the catalog's path with ~ behind it, is refused as a link to the catalog",
        head: &[&[Set(F, REF, r#""verification/obligations.json~, record binder-unlink-only-after-restores-model""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a property whose intent.ref names a file whose name goes on with a plus sign",
        falsifier: "a text that names another file, the catalog's path with + behind it, is refused as a link to the catalog",
        head: &[&[Set(F, REF, r#""verification/obligations.json+old, record binder-unlink-only-after-restores-model""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a row whose own id opens with a dash and is a value to the command's reader",
        falsifier: "PT1: a judge that names its row's own id is refused for the id's first character",
        head: &[&[Set(E, "rows/1/id", r#""-1""#), Set(E, JUDGE, J_DASH)]], ..ON_E },
    Case { name: "an unchecked property whose target holds a file past the read limit",
        falsifier: "a file's presence is judged by reading it whole, and a large file ends the judgment with no report",
        head: &[&[Sparse("formal/large.bin", PAST_LIMIT), Set(F, "targets/0/paths/2", r#""formal/large.bin""#)]], ..ON_F },
    Case { name: "the target states another backend than the lane of its property's record",
        falsifier: "PT2: a property passes on a Quint record while its target is another backend's",
        head: &[&[Set(F, "targets/0/backend", r#""kani""#)]],
        refused: &[("ledger-link", P, "its target's backend is not quint")], ..ON_F },
    Case { name: "the target states another kind than a model",
        falsifier: "the rule's stated limit: a target's kind is the formal validator's, and the rule refuses on it",
        head: &[&[Set(F, "targets/0/kind", r#""code""#)]], ..ON_F },
    Case { name: "the target holds another model than the one its record's cases check",
        falsifier: "PT2: a property passes on a target that holds no model of its record",
        head: &[&[Set(F, "targets/0/paths/0", r#""quint/keyops.qnt""#)]],
        refused: &[("ledger-link", P, "quint/binder.qnt")], ..ON_F },
    Case { name: "a held status whose bounds are another text than its target's",
        falsifier: "PT2: a held status passes with bounds its target does not state",
        head: &[CREDIT, &[Set(F, BOUNDS, r#""three binders""#), Set(FILED, "bounds", r#""three binders""#)]],
        refused: &[("ledger-held", P, "its bounds are not its target's bounds text")], ..ON_F },
    Case { name: "a held status on a record with a blocked case",
        falsifier: "a held status passes on a record the credit job withholds",
        head: &[CREDIT, &[Set(EXPECTED, BLOCKED, r#""an external gate""#)]],
        refused: &[("ledger-held", P, "blocked")], ..ON_F },
    Case { name: "an unchecked property on a record with a blocked case",
        falsifier: "a blocked case refuses a property that claims no credit",
        head: &[&[Set(EXPECTED, BLOCKED, r#""an external gate""#)]], ..ON_F },
    Case { name: "a property's intent.ref names a file whose name only opens with the catalog's path",
        falsifier: "a property the formal validator owns is refused for a text that names another file",
        head: &[&[Set(F, REF, r#""verification/obligations.json.md, section 2""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a property's intent.ref names a path that only ends in the catalog's path",
        falsifier: "a property the formal validator owns is refused for a text that names another file",
        head: &[&[Set(F, REF, r#""docs/verification/obligations.json""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a property with no link whose check names no job a workflow holds",
        falsifier: "a check that is no lane's is read as one, and a property the formal validator owns is refused",
        head: &[&[Set(F, REF, r#""the owner's statement""#), Set(F, NOTED, r#""manual review:note@0123456789012345678901234567890123456789""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..ON_F },
    Case { name: "a check of 40 digits in a repository whose ids hold 64",
        falsifier: "PT2: a part of a commit's id passes as the commit",
        long: true,
        head: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""two binders""#), Set(F, NOTED, CHECK_SHORT), Write(FILED, RECORD_SHORT)]],
        refused: &[("ledger-held", P, "which is no commit the head reaches")], ..ON_F },
    Case { name: "a check that names a commit the head reaches through a merge's second parent",
        falsifier: "PT2: a commit the head reaches is refused where it stands off the head's first parents",
        side: &[&[Write("notes.md", "a side note\n")]],
        head: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""two binders""#), Set(F, NOTED, CHECK_SIDE), Write(FILED, RECORD_SIDE)]], ..ON_F },
    Case { name: "a target's path that holds a space",
        falsifier: "PT2: a file of the tree is refused for a space in its name",
        head: &[&[Write("formal/case notes.md", "notes\n"), Set(F, "targets/0/paths/2", r#""formal/case notes.md""#)]], ..ON_F },
    Case { name: "a target's path under the repository's own directory",
        falsifier: "PT2: a file Git keeps for itself counts as a file of the tree",
        head: &[&[Set(F, "targets/0/paths/2", r#"".git/HEAD""#)]],
        refused: &[("ledger-link", P, r#"its target's path ".git/HEAD" is no file of the tree"#)], ..ON_F },
    Case { name: "an unchecked property whose id gives a name the system refuses, with no directory of records",
        falsifier: "an id passes while no record stands and is refused once one does",
        head: &[&[Set(F, "properties/0/id", LONG_ID)]],
        refused: &[("ledger-held", LONG, "which is no path the rule reads")], ..ON_F },
    Case { name: "a property whose id holds a slash, with a file at the nested path",
        falsifier: "an id names a record file in a directory below the records' own",
        head: &[&[Set(F, "properties/0/id", r#""e/unlink""#), Write("formal/records/properties/e/unlink.json", "{}")]],
        refused: &[("ledger-held", "e/unlink", "which is no path the rule reads")], ..ON_F },
    Case { name: "an entry whose id is empty",
        falsifier: "an entry no refusal can name is judged",
        head: &[&[Set(E, "rows/1/id", r#""""#)]], args: &["--ledger", E],
        refused: &[("ledger-file", E, "empty or with a control character")], ..GOOD },
    Case { name: "a property whose intent.ref names a record id with a line feed",
        falsifier: "a refusal that names a record prints a line of the record's own",
        head: &[&[Set(F, REF, r#""verification/obligations.json, record a\nverify-receipts: another line""#)]],
        refused: &[("ledger-no-link", P, "its intent.ref names the catalog and is not")], ..ON_F },
    Case { name: "a named path with a line feed",
        falsifier: "a refusal that names a path prints a line of the path's own",
        args: &["--ledger", "verification/e\nverify-receipts: another line"],
        refused: &[("ledger-argument", "verification/e\nverify-receipts: another line", "is no path below the checkout's top")], ..GOOD },
    Case { name: "an unchecked property with a link to nothing at its record file's path",
        falsifier: "PT2: an unchecked property keeps an entry at its record file's path",
        head: &[&[Link(FILED, "nowhere.json")]],
        refused: &[("ledger-held", P, "reads unchecked and carries")], ..ON_F },
    Case { name: "three properties: one refused between two the rule leaves",
        falsifier: "the rule judges the first property alone, or names one of the properties it leaves",
        head: &[&[Set(F, REF, r#""the owner's statement""#), Set(F, "properties/1", SECOND), Set(F, "properties/2", THIRD),
            Set(F, "targets/0/paths/2", r#""formal/missing.md""#)]],
        refused: &[("ledger-link", "e-second", r#"its target's path "formal/missing.md" is no file of the tree"#)],
        notice: "the formal validator: e-unlink-only-after-restores, e-third", ..ON_F },
];

#[test]
fn the_pointer_rule_refuses_each_falsifier_by_name() {
    let run = |case| difference(case, &ran(case));
    let differences: Vec<String> = CASES.iter().filter_map(run).collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    for (at, case) in CASES.iter().enumerate() {
        let named_once = CASES[..at].iter().all(|other| other.name != case.name);
        assert!(named_once && !case.falsifier.is_empty(), "{}", case.name);
    }
}

/// The table's control: a run that holds another refusal than its case states, or none where the
/// case states one, the same refusals in another order, a reason that is no text, another list
/// of ledgers or an empty or null one where the case reads none, a notice the case does not
/// state, lacks one it states or names a property more, another exit status, refusals that are
/// no array or no report is a difference. A line of standard error that only holds the
/// notice's word is no notice.
#[test]
fn a_run_that_departs_from_its_case_is_a_difference() {
    let case = CASES[1];
    assert_eq!(case.name, "a row names a record the catalog lacks");
    let run = ran(&case);
    assert_eq!(difference(&case, &run), None);
    let others: [&[(&str, &str, &str)]; 5] = [
        &[],
        &[("ledger-link", "another-row", "")],
        &[("ledger-held", ROW, "")],
        &[("ledger-link", ROW, "another reason")],
        &[("ledger-link", ROW, ""), ("ledger-link", ROW, "")],
    ];
    for refused in others {
        assert!(
            difference(&Case { refused, ..case }, &run).is_some(),
            "{refused:?}"
        );
    }
    assert!(difference(&Case { read: &[], ..case }, &run).is_some());
    let noticed = Case {
        notice: "e-unlink-only-after-restores",
        ..case
    };
    assert!(difference(&noticed, &run).is_some());
    let passed = Ran(0, run.1.clone(), run.2.clone());
    assert!(difference(&case, &passed).is_some());
    let line = "verify-receipts: ledger-left: formal/ledger.json: a notice\n";
    let left = Ran(run.0, run.1.clone(), format!("{}{line}", run.2));
    assert!(difference(&case, &left).is_some());
    let named = "verify-receipts: ledger-link: a refusal's line that holds ledger-left\n";
    let named = Ran(run.0, run.1.clone(), format!("{}{named}", run.2));
    assert_eq!(difference(&case, &named), None);
    let mut listed = json::parse(&run.1).expect("the report is JSON");
    let Value::Array(refusals) = member(&listed, "refusals") else {
        panic!("the report holds its refusals");
    };
    let reason = member(&refusals[0], "reason").clone();
    set(&mut listed, "refusals/0/reason", Value::Array(vec![reason]));
    let listed = Ran(run.0, json::line(&listed), run.2.clone());
    assert!(difference(&case, &listed).is_some(), "a reason is a text");
    let unread = run.1.replace(
        r#""ledgers": ["verification/e/ledger.json"]"#,
        r#""ledgers": []"#,
    );
    assert_ne!(unread, run.1);
    let unread = Ran(run.0, unread, run.2.clone());
    assert!(difference(&Case { read: &[], ..case }, &unread).is_some());
    let silent = Ran(0, "no report".into(), String::new());
    assert!(difference(&GOOD, &silent).is_some());
    let argued = CASES
        .iter()
        .find(|case| case.name == "a named path with a line feed");
    let argued = argued.expect("a case refuses with no ledger read");
    let unnamed = ran(argued);
    assert_eq!(difference(argued, &unnamed), None);
    let null = unnamed.1.replacen('{', r#"{"ledgers": null, "#, 1);
    let null = Ran(unnamed.0, null, unnamed.2.clone());
    assert!(
        difference(argued, &null).is_some(),
        "a null member is a member"
    );
    let good = ran(&CASES[0]);
    assert_eq!(difference(&CASES[0], &good), None);
    for (was, is) in [
        (r#""refusals": []"#, r#""refusals": null"#),
        (r#""refusals": []"#, r#""refused": []"#),
    ] {
        let other = good.1.replace(was, is);
        assert_ne!(other, good.1, "{was}");
        let other = Ran(good.0, other, good.2.clone());
        assert!(difference(&CASES[0], &other).is_some(), "{is}");
    }
    for (was, is) in [
        (r#""code": 1"#, r#""code": 0"#),
        (r#""credited": false"#, r#""credited": true"#),
        (r#""command": "admit""#, r#""command": "gate""#),
        (r#""refusals": ["#, r#""refused": ["#),
        (": row e-unit-one-holds", r":\nrow e-unit-one-holds"),
    ] {
        let other = run.1.replace(was, is);
        assert_ne!(other, run.1, "{was}");
        let other = Ran(run.0, other, run.2.clone());
        assert!(difference(&case, &other).is_some(), "{was}");
    }
    let left = CASES.iter().find(|case| !case.notice.is_empty());
    let left = left.expect("a case states a notice");
    let noted = ran(left);
    assert_eq!(difference(left, &noted), None);
    let twice = Ran(noted.0, noted.1.clone(), format!("{0}{0}", noted.2));
    assert!(difference(left, &twice).is_some());
    let more = noted.2.trim_end().to_owned() + ", e-another\n";
    let more = Ran(noted.0, noted.1.clone(), more);
    assert!(difference(left, &more).is_some(), "a notice names no other");
    const SWAPPED: &[(&str, &str, &str)] = &[
        ("ledger-link", ROW, "holds no record unit-nine"),
        ("ledger-no-link", "e-release-keeps-the-record", ""),
    ];
    let two = CASES
        .iter()
        .find(|case| case.name == "two rows refused in the ledger's order");
    let two = two.expect("a case states two refusals");
    let ordered = ran(two);
    assert_eq!(difference(two, &ordered), None);
    let swapped = Case {
        refused: SWAPPED,
        ..*two
    };
    assert!(difference(&swapped, &ordered).is_some());
}

/// With no ledger named and no list file, or an empty one, the tool's exit status and both its
/// streams are those of the same tree without its ledgers, byte for byte, with a base and
/// without; with a base the run prints no notice.
#[test]
fn a_tree_whose_ledgers_are_not_named_reports_as_the_tree_without_them() {
    const BROKEN: &[&[Edit]] = &[&[Set(E, JUDGE, J_FORM)]];
    const EMPTY: &[&[Edit]] = &[&[Set(E, JUDGE, J_FORM), Write(LIST, "")]];
    const REMOVED: &[&[Edit]] = &[&[Remove(E), Remove(B), Remove(F)]];
    for args in [&[][..], BASE] {
        let run = |head| ran(&Case { head, args, ..GOOD });
        let broken = run(BROKEN);
        assert_eq!(broken, run(REMOVED));
        assert_eq!(broken, run(EMPTY));
        assert_eq!(broken.0, 0, "{broken:?}");
        assert!(!broken.1.contains("ledgers"), "{broken:?}");
        assert_eq!(broken.2.is_empty(), !args.is_empty(), "{broken:?}");
    }
}

/// The fixture's writer leaves the scratch checkout through no link. An edit below a linked
/// directory is refused before it writes or removes anything, and a write at a link replaces the
/// link, so the file the link names stands as it was. An edit that changes a file in place reads
/// it through no link either: one below a linked directory and one at a link are refused by the
/// read, before any byte of a file outside the checkout is taken.
#[test]
fn the_fixture_s_writer_leaves_the_checkout_through_no_link() {
    let (scratch, _removed) = CommandLine.scratch();
    let (top, outside) = (scratch.join("checkout"), scratch.join("outside"));
    for directory in [&top, &outside] {
        fs::create_dir(directory).expect("a scratch directory is made");
    }
    let kept = outside.join("kept.txt");
    fs::write(&kept, "kept").expect("the file outside is written");
    fs::write(outside.join("kept.json"), "{}").expect("the file outside is written");
    let link = |target: &str, name: &str| {
        std::os::unix::fs::symlink(target, top.join(name)).expect("the link is made");
    };
    link("../outside", "formal");
    link("../outside/kept.txt", "leaf");
    link("../outside/kept.json", "leaf.json");
    for edit in [
        Set("formal/kept.json", "member", "1"),
        Set("leaf.json", "member", "1"),
    ] {
        let refused = std::panic::catch_unwind(|| apply(&top, &[&[edit]], &[]));
        let refused = refused.expect_err("a read through a link is refused");
        let said = refused.downcast_ref::<String>().map(String::as_str);
        let by_read =
            said.is_some_and(|said| said.contains("is reached through the symbolic link"));
        assert!(by_read, "the read refuses the edit: {said:?}");
    }
    let linked = fs::symlink_metadata(top.join("leaf.json")).expect("the link stands");
    assert!(
        linked.file_type().is_symlink(),
        "the refused edit left the link"
    );
    let below = [
        Write("formal/ledger.json", "{}"),
        Bytes("formal/bytes", b"\xff"),
        Remove("formal/kept.txt"),
        Link("formal/link", "kept.txt"),
        Sparse("formal/sparse", 1),
    ];
    for edit in below {
        let refused = std::panic::catch_unwind(|| apply(&top, &[&[edit]], &[]));
        assert!(refused.is_err(), "an edit below a link is refused");
    }
    let held = fs::read_dir(&outside).expect("the directory outside lists");
    assert_eq!(held.count(), 2, "the directory outside holds its two files");
    write(&top, "leaf", "new");
    let read = |file: &Path| fs::read_to_string(file).expect("the file reads");
    assert_eq!(
        (read(&kept), read(&top.join("leaf"))),
        ("kept".into(), "new".into())
    );
    assert_eq!(read(&outside.join("kept.json")), "{}");
    let leaf = fs::symlink_metadata(top.join("leaf")).expect("the leaf stands");
    assert!(leaf.is_file(), "the write replaced the link");
}

/// A checkout that holds no repository of its own and stands inside another one is judged by no
/// commit of that other repository. Git's search for a repository ends at the checkout's top, so
/// a held status whose check names a commit that the enclosing repository's `HEAD` reaches ends
/// the run with a crash and never passes.
#[test]
fn a_checkout_inside_another_repository_is_judged_by_no_commit_of_it() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    fixture(&top);
    let run = |words: &[&str]| {
        let printed = git(&scratch, words).expect("git runs in the enclosing directory");
        String::from_utf8(printed).expect("git prints UTF-8")
    };
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "the enclosing repository's commit"]);
    let root = run(&["rev-parse", "HEAD"]).trim().to_owned();
    apply(&top, &[CREDIT], &[("{root}", root)]);
    let args = ["admit", "--ledger", F].map(OsString::from);
    let (code, stdout, _) =
        CommandLine.run(&top, &args, &[("PATH".into(), "/usr/bin:/bin".into())]);
    let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
    let report = json::parse(&stdout).unwrap_or(Value::Null);
    let crash = json::line(member(&report, "crash"));
    assert!(
        code == 2 && crash.contains("git rev-parse"),
        "exit {code}, report {stdout}"
    );
}

/// The same holds for the comparison's base. The enclosing repository holds the fixture at its
/// own top as well, so the contract comparison, whose reader resolves the base as it always
/// did, finds its catalog there. No Git child of the rule reads that commit: its first read of
/// the base, the list of ledgers, ends the run with a crash, where a read through the enclosing
/// repository would find no list and pass.
#[test]
fn a_base_of_an_enclosing_repository_is_read_by_no_child_of_the_rule() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    fixture(&top);
    fixture(&scratch);
    let run = |words: &[&str]| {
        let printed = git(&scratch, words).expect("git runs in the enclosing directory");
        String::from_utf8(printed).expect("git prints UTF-8")
    };
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "the enclosing repository's commit"]);
    let root = run(&["rev-parse", "HEAD"]).trim().to_owned();
    let args = ["admit", "--base", root.as_str()].map(OsString::from);
    let (code, stdout, _) =
        CommandLine.run(&top, &args, &[("PATH".into(), "/usr/bin:/bin".into())]);
    let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
    let report = json::parse(&stdout).unwrap_or(Value::Null);
    let crash = json::line(member(&report, "crash"));
    let unread = format!("unreadable {LIST} at {root}");
    assert!(
        code == 2 && crash.contains(&unread),
        "exit {code}, report {stdout}"
    );
}

/// A checkout below a directory whose name holds a colon cannot end Git's search at its top by
/// the variable that ends it, which separates its entries by colons. The rule then asks Git
/// which repository it finds from the top. A checkout with a repository of its own is judged as
/// any other: a held status at its root commit passes, and so does a run with a base and no
/// ledger. A checkout there with no repository of its own, inside another one, is judged by no
/// commit of that other repository: a held status ends the run with a crash that names the
/// directory, and with no pass and no refusal.
#[test]
fn a_checkout_below_a_directory_with_a_colon_is_judged_in_its_own_repository_alone() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("a:b").join("checkout");
    let bare = scratch.join("c:d").join("checkout");
    let path: OsString = "/usr/bin:/bin".into();
    let committed = |at: &Path| {
        let run = |words: &[&str]| {
            let printed = git(at, words).expect("git runs");
            String::from_utf8(printed).expect("git prints UTF-8")
        };
        run(&[
            "init",
            "-q",
            "-b",
            "main",
            "--object-format=sha1",
            "--template=",
        ]);
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "the root"]);
        run(&["rev-parse", "HEAD"]).trim().to_owned()
    };
    let ran = |at: &Path, args: &[&str]| {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let (code, stdout, _) = CommandLine.run(at, &args, &[("PATH".into(), path.clone())]);
        (
            code,
            String::from_utf8(stdout).expect("the report is UTF-8"),
        )
    };
    fs::create_dir_all(&top).expect("the checkout's directory is made");
    fixture(&top);
    let root = committed(&top);
    apply(&top, &[CREDIT], &[("{root}", root.clone())]);
    let (code, stdout) = ran(&top, &["admit", "--ledger", F]);
    assert_eq!(
        code, 0,
        "a held status in the checkout's own repository: {stdout}"
    );
    let (code, stdout) = ran(&top, &["admit", "--base", &root]);
    assert_eq!(code, 0, "a base and no ledger: {stdout}");
    fs::create_dir_all(&bare).expect("the checkout's directory is made");
    fixture(&bare);
    let above = committed(&scratch.join("c:d"));
    apply(&bare, &[CREDIT], &[("{root}", above)]);
    let (code, stdout) = ran(&bare, &["admit", "--ledger", F]);
    let report = json::parse(&stdout).unwrap_or(Value::Null);
    let crash = json::line(member(&report, "crash"));
    assert!(
        code == 2 && crash.contains("holds a colon"),
        "exit {code}, report {stdout}"
    );
}

/// The fixture's writer plants no entry of a repository's own directory: a recorded name with a
/// `.git` part, in any case of its letters, is refused before anything is written, so the Git
/// commands of a fixture run in the repository the harness itself makes and write in no other.
#[test]
fn the_fixture_s_writer_plants_no_entry_of_a_repository_s_own_directory() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    for name in [".git", ".git/config", "formal/.git", "formal/.GIT/HEAD"] {
        let mut files = Object::new();
        files.insert(name, Value::String("gitdir: ../outside\n".into()));
        let refused = plant(&top, &files).expect_err("an entry of the repository's own");
        assert!(
            refused.contains("the repository's own directory"),
            "{refused}"
        );
    }
    let held = fs::read_dir(&top).expect("the checkout lists").count();
    assert_eq!(held, 0, "a refused name writes nothing");
}

/// The fixture reads each file it planted through no link: a recorded checkout whose catalog is
/// a link to a file outside the scratch checkout ends the fixture at that read, before a byte
/// of the file outside is taken.
#[test]
fn the_fixture_reads_its_planted_files_through_no_link() {
    let (scratch, _removed) = CommandLine.scratch();
    let (top, outside) = (scratch.join("checkout"), scratch.join("outside"));
    for directory in [&top, &outside] {
        fs::create_dir(directory).expect("a scratch directory is made");
    }
    fs::write(outside.join("kept.json"), "{}").expect("the file outside is written");
    let Value::Object(recorded) = document(ADMIT) else {
        panic!("the recorded file holds an object");
    };
    let Some(Value::Object(checkout)) = recorded.get("checkout") else {
        panic!("the recorded file holds its checkout");
    };
    let mut checkout = checkout.clone();
    let link = json::parse(r#"{"link": "../../outside/kept.json"}"#).expect("a link");
    checkout.insert(CATALOG, link);
    let reading = std::panic::AssertUnwindSafe(|| built(&top, &checkout));
    let refused = std::panic::catch_unwind(reading);
    let refused = refused.expect_err("a read through a link is refused");
    let said = refused.downcast_ref::<String>().map(String::as_str);
    let by_read = said.is_some_and(|said| said.contains("is reached through the symbolic link"));
    assert!(by_read, "the read refuses the link: {said:?}");
}

/// A question that Git cannot answer is a crash and no answer: where the test of a check's
/// commit against `HEAD` fails, the run ends with a crash that names the question, and with no
/// refusal that calls the commit one the head does not reach. The stand-in for Git fails that
/// one question and hands every other to Git.
#[test]
fn a_question_git_cannot_answer_ends_the_run_with_a_crash() {
    use std::os::unix::fs::PermissionsExt;
    let credited = Case {
        head: &[CREDIT],
        ..ON_F
    };
    assert_eq!(difference(&credited, &ran(&credited)), None);
    let (scratch, _removed) = CommandLine.scratch();
    let (top, bin) = (scratch.join("checkout"), scratch.join("bin"));
    for directory in [&top, &bin] {
        fs::create_dir(directory).expect("a scratch directory is made");
    }
    fixture(&top);
    let run = |words: &[&str]| {
        let printed = git(&top, words).expect("git runs in the checkout");
        String::from_utf8(printed).expect("git prints UTF-8")
    };
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "the root"]);
    let root = run(&["rev-parse", "HEAD"]).trim().to_owned();
    apply(&top, &[CREDIT], &[("{root}", root)]);
    let stand_in = "#!/bin/sh\ncase \"$*\" in *'merge-base --is-ancestor'*) echo 'fatal: a failed read' >&2; exit 128;; esac\nPATH=/usr/bin:/bin exec git \"$@\"\n";
    let script = bin.join("git");
    fs::write(&script, stand_in).expect("the stand-in is written");
    let mode = fs::Permissions::from_mode(0o755);
    fs::set_permissions(&script, mode).expect("the stand-in may run");
    let mut search = bin.into_os_string();
    search.push(":/usr/bin:/bin");
    let args = ["admit", "--ledger", F].map(OsString::from);
    let (code, stdout, _) = CommandLine.run(&top, &args, &[("PATH".into(), search)]);
    let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
    let report = json::parse(&stdout).unwrap_or(Value::Null);
    let crash = json::line(member(&report, "crash"));
    let held = code == 2 && crash.contains("git merge-base cannot answer: fatal: a failed read");
    assert!(held, "exit {code}, report {stdout}");
}
