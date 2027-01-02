//! The pointer rule's cases at the command line: one table over one fixture family. Each case
//! builds a checkout from the recorded admission checkout, the checkout's own Quint models, the
//! binder's runner and the binder's record of the catalog, with two verification ledgers and a
//! formal ledger, commits it as the root and runs the built tool on it. A row copies a further
//! file of the checkout where a case of its record reads one. A case states the
//! falsifier it refutes, what the admission would pass without the rule, and the refusals the
//! report holds by code, record and a part of the reason.
//!
//! A falsifier that opens with a label speaks of that point of the rule:
//! - PT1: a row's `judge` names its own ledger and id, and a record of the catalog under its job.
//! - PT2: a lane-backed property's record and files stand, and a held status has its evidence form.
//! - PT3: a run reads the ledgers named or listed, none otherwise, and drops no ledger or line.
//! - PT4: against the merge base, a credit keeps its items, enters at the low status, rises alone.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use super::json::{self, Object, Value};
use super::runner::{Seam, beneath, document, git, manifests, plant, planted, snapshot};
use super::{ADMIT, CommandLine};
use crate::row_support::each_row;
use Edit::{Append, Aside, Bytes, Copied, Cut, Link, Remove, Set, Sparse, Without, Write};

/// The checkout the fixture copies the Quint models, the binder's runner and the binder's record
/// from.
pub(super) const REAL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const CATALOG: &str = "verification/obligations.json";
pub(super) const RECORD: &str = "binder-unlink-only-after-restores-model";
const E: &str = "verification/e/ledger.json";
const B: &str = "verification/b/ledger.json";
const F: &str = "formal/ledger.json";
const E_PROJECT: &str = "verification/e/project.yaml";
const E_FROZEN: &str = "verification/e/statements/one.md";
const FILED: &str = "formal/records/properties/e-unlink-only-after-restores.json";
const LIST: &str = "verification/ledgers.txt";
const MODEL: &str = "quint/binder.qnt";
const RUNNER: &str = "crates/kestrike-tools/src/quint_check/binder.rs";
const JOIN_RUNNER: &str = "crates/kestrike-tools/src/quint_check/join.rs";
const PROJECTION: &str = "crates/kestrike-tools/src/quint_check/projection.rs";
const STEPPED: &str = "crates/kestrike-tools/src/quint_check/stepped.rs";
/// The files of the Quint runner that give a value to what the listing states of a case under
/// a step, for the join and the loss family: the fixture copies each beside the binder's runner.
const STATING: [&str; 8] = [
    "crates/kestrike-tools/src/quint_check/case.rs",
    "crates/kestrike-tools/src/quint_check/coverage.rs",
    JOIN_RUNNER,
    "crates/kestrike-tools/src/quint_check/listing.rs",
    "crates/kestrike-tools/src/quint_check/loss.rs",
    PROJECTION,
    "crates/kestrike-tools/src/quint_check/settings.rs",
    STEPPED,
];
/// The line by which the projections' generator declares the depth of a safety case.
const DEPTH: &str = "        depth: Some(Depth::after(&bound)),\n";
pub(super) const EXPECTED: &str = "verification/quint/expected.json";
pub(super) const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
/// The steps the fixture gives the recorded workflow's `quint` job, so the gate takes the job.
pub(super) const QUINT_JOB: &str = "  quint:\n    timeout-minutes: 30\n    steps:\n      - name: Run the lane\n        run: timeout --kill-after=30s 10m bash scripts/rust-lane.sh quint\n      - name: Credit the lane\n        if: always()\n        run: bash scripts/tool.sh verify-receipts credit --job quint --evidence evidence\n      - name: Upload the evidence\n        if: always()\n        uses: actions/upload-artifact@v4\n        with:\n          if-no-files-found: error\n";

fn row(ledger: &str, id: &str, job: &str, record: &str) -> String {
    format!(
        r#"{{"id": "{id}", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger {ledger} --row {id} --job {job} --record {record}", "statement": {{"path": "verification/e/statements/one.md"}}, "mutant": {{"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}}}"#
    )
}

/// `write` writes `text` as the file at `path` below `top` through [`planted`], the replay
/// runner's writer of one entry, which follows no symbolic link.
pub(super) fn write(top: &Path, path: &str, text: &str) {
    planted(top, path, Value::String(text.into()));
}

fn copied(top: &Path, path: &str) {
    let text = fs::read_to_string(Path::new(REAL).join(path)).expect("the checkout holds the file");
    write(top, path, &text);
}

/// `fixture` writes the good checkout: every link of its three ledgers resolves, each row reads
/// `open` and the property `unchecked`.
pub(super) fn fixture(top: &Path) {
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
/// The recorded checkout's crate gets its manifest, by which the verifier roots the library
/// that a record of a lane that runs one crate's library is read from.
fn built(top: &Path, checkout: &Object) {
    plant(top, checkout).expect("the recorded checkout is written");
    manifests(top).expect("the checkout's crate gets its manifest");
    for entry in fs::read_dir(Path::new(REAL).join("quint")).expect("the models list") {
        let name = entry.expect("the models list").file_name();
        let name = name.to_str().expect("a model's name is UTF-8");
        if name.ends_with(".qnt") {
            copied(top, &format!("quint/{name}"));
        }
    }
    copied(top, EXPECTED);
    copied(top, RUNNER);
    for path in STATING {
        copied(top, path);
    }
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
    write(
        top,
        E_PROJECT,
        "frozen_paths:\n  - verification/e/statements/\n",
    );
    write(top, E_FROZEN, "the statement\n");
    let other = row(B, "e-unit-one-holds", "workspace", "unit-one");
    write(top, B, &format!(r#"{{"schema": 1, "rows": [{other}]}}"#));
    write(
        top,
        "verification/b/project.yaml",
        "frozen_paths:\n  - quint/binder.qnt\n",
    );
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
/// object lacks and the index behind an array's last item are added, and `-` in an index's
/// place is that index, whatever the array's length.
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
            let index: usize = match part {
                "-" => items.len(),
                part => part.parse().expect("an array's part is an index"),
            };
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
/// one past the merge base; `{side}`, the commit of a branch cut at the root that the head's line
/// merges behind the base, where the case holds edits for it; and `{tip}`, the commit `HEAD`
/// names where the case holds edits for it, behind the merge base and the merge of the side.
#[derive(Clone, Copy)]
enum Edit {
    /// Sets the member at a path of [`set`] in a JSON file to a JSON text.
    Set(&'static str, &'static str, &'static str),
    /// Takes out of the array under a name of a JSON file the one item whose `id` is the last
    /// text.
    Without(&'static str, &'static str, &'static str),
    Write(&'static str, &'static str),
    /// Writes bytes that are no text.
    Bytes(&'static str, &'static [u8]),
    Append(&'static str, &'static str),
    /// Takes the one place of a text out of a file.
    Cut(&'static str, &'static str),
    /// Writes the file as the checkout under [`REAL`] holds it.
    Copied(&'static str),
    Remove(&'static str),
    /// Puts a symbolic link to the second path at the first, in the place of a file there.
    Link(&'static str, &'static str),
    /// Moves the file to the name `aside` beside it and puts a link to that name in its place.
    Aside(&'static str),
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
            Without(path, list, id) => {
                let mut value = json::parse(&read(path)).expect("the edited file is JSON");
                let Value::Array(items) = member(&value, list) else {
                    panic!("{path} holds the array {list}");
                };
                let other = |item: &&Value| *member(item, "id") != Value::String(id.into());
                let kept: Vec<Value> = items.iter().filter(other).cloned().collect();
                assert_eq!(kept.len() + 1, items.len(), "{path} holds {id} once");
                set(&mut value, list, Value::Array(kept));
                write(top, path, &json::line(&value));
            }
            Write(path, text) => write(top, path, &placed(text)),
            Append(path, text) => write(top, path, &(read(path) + text)),
            Cut(path, text) => {
                let held = read(path);
                assert_eq!(held.matches(text).count(), 1, "{path} holds the text once");
                write(top, path, &held.replacen(text, "", 1));
            }
            Copied(path) => copied(top, path),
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
            Aside(path) => {
                let kept = read(path);
                let aside = path
                    .rsplit_once('/')
                    .map_or("aside".to_owned(), |(directory, _)| {
                        format!("{directory}/aside")
                    });
                write(top, &aside, &kept);
                planted(top, path, Value::Null);
                planted(top, path, parsed(r#"{"link": "aside"}"#));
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
    /// Committed on a branch cut at the root, which is merged behind the base.
    side: &'static [&'static [Edit]],
    /// Committed behind the root: the merge base of `origin/main` and `HEAD`.
    base: &'static [&'static [Edit]],
    /// Committed behind the base as `origin/main`, on a line that `HEAD` does not reach. With no
    /// such edit `origin/main` names the base, as at a landing.
    ahead: &'static [&'static [Edit]],
    /// Committed behind the base and the merge of the side on the head's own line, as `HEAD`.
    tip: &'static [&'static [Edit]],
    /// Whether the repository names its objects by SHA-256, where 40 digits are a part of an id.
    long: bool,
    /// Git commands run behind the last commit and ahead of the head's edits, each as its words:
    /// a mark of the index on a tracked file, or a file-system monitor for the repository.
    index: &'static [&'static [&'static str]],
    /// Left in the working tree.
    head: &'static [&'static [Edit]],
    /// Paths of the head's edits that the index takes behind them, as `git add` stages a change.
    staged: &'static [&'static str],
    /// The arguments behind `admit`.
    args: &'static [&'static str],
    /// Each refusal of the report in its order: the code, the record and a part of the reason,
    /// or with `$` behind it the reason's end.
    refused: &'static [(&'static str, &'static str, &'static str)],
    /// The report's `ledgers`, and none for a report without the member.
    read: &'static [&'static str],
    /// The end of the one notice line the run prints, and empty for a run that prints none.
    notice: &'static str,
    /// An empty `word` expects zero `ledger-word` lines; any other value specifies the required
    /// suffix of exactly one such line.
    word: &'static str,
}

/// What a run of the tool left: its exit status, its standard output and its standard error.
#[derive(Debug, PartialEq, Eq)]
struct Ran(u8, String, String);

/// `ran` builds the case's history over the fixture and runs `admit` with its arguments.
fn ran(case: &Case) -> Ran {
    ran_under(case, &[])
}

/// `ran_under` is [`ran`] with each variable of `more` in the environment of the tool's run.
fn ran_under(case: &Case, more: &[(&str, &str)]) -> Ran {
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
    if !case.side.is_empty() {
        run(&["checkout", "-q", "-b", "side"]);
        apply(&top, case.side, &commits);
        commits.push(("{side}", committed("the side")));
        run(&["checkout", "-q", "main"]);
    }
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
        run(&["merge", "-q", "--no-ff", "-m", "the merge", "side"]);
    }
    if !case.tip.is_empty() {
        apply(&top, case.tip, &commits);
        commits.push(("{tip}", committed("the tip")));
    }
    for words in case.index {
        run(words);
    }
    // A reader leaves the checkout as it found it. A sparse file past the read limit is not
    // read here either: it is written behind the first snapshot and taken away ahead of the
    // second, so every other file of the checkout is compared around the run.
    let sparse = |edit: &Edit| matches!(edit, Sparse(..));
    let edits = case.head.iter().copied().flatten().copied();
    let (large, rest): (Vec<Edit>, Vec<Edit>) = edits.partition(sparse);
    apply(&top, &[&rest], &commits);
    for path in case.staged {
        run(&["add", "--", path]);
    }
    let before = snapshot(&top);
    let index = || fs::read(top.join(".git/index")).expect("the repository's index reads");
    let marked = index();
    apply(&top, &[&large], &commits);
    let word = |word: &str| match word {
        NO_UTF8 => OsString::from_vec(b"verification/e/ledger\xff.json".to_vec()),
        word => OsString::from(word),
    };
    let args: Vec<OsString> = std::iter::once("admit")
        .chain(case.args.iter().copied())
        .map(word)
        .collect();
    let named = |(name, value): &(&str, &str)| (OsString::from(name), OsString::from(value));
    let mut environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
    environ.extend(more.iter().map(named));
    let (code, stdout, stderr) = CommandLine.run(&top, &args, &environ);
    for edit in &large {
        if let Sparse(path, _) = edit {
            planted(&top, path, Value::Null);
        }
    }
    let unchanged = snapshot(&top) == before;
    assert!(unchanged, "{}: the run changed the checkout", case.name);
    assert!(index() == marked, "{}: the run wrote the index", case.name);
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
    let worded: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("verify-receipts: ledger-word: "))
        .collect();
    let named = match case.word {
        "" => worded.is_empty(),
        end => worded.len() == 1 && worded[0].ends_with(end),
    };
    let holds = found == stated
        && reasons
        && lined
        && read == case.read
        && !unread
        && noticed
        && named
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
/// A file-system monitor that tells Git of no changed file, whatever the working tree holds: its
/// command prints a token and no path, and the index takes each tracked file as it stands.
const MONITOR: &[&[&str]] = &[
    &["config", "core.fsmonitor", "printf 'token\\0' #"],
    &["update-index", "--fsmonitor"],
    &["status", "--short"],
];
/// A project file whose list holds a second frozen path behind a comment line that opens with
/// U+001F, which one of the list's two readers takes as white space and the other does not.
const PROJECT_UNIT: &str = "frozen_paths:\n  - verification/e/statements/\n\u{1f}# a comment\n  - verification/e/others/\n";
/// The committed traces that `detect-replay` and `route-replay` both bind. The Quint runner
/// lists the inputs of either case only over a checkout that holds them.
const TRACES: &[Edit] = &[
    Copied("crates/kestrike/src/failover/detect_route_fixtures/conflict_ab.itf.json"),
    Copied("crates/kestrike/src/failover/detect_route_fixtures/conflict_ba.itf.json"),
    Copied("crates/kestrike/src/failover/detect_route_fixtures/gray.itf.json"),
    Copied("crates/kestrike/src/failover/detect_route_fixtures/incident.itf.json"),
];
const RECORD_TIP_THREE: &str = r#"{"status": "held-bounded", "bounds": "three binders", "check": "quint:binder-unlink-only-after-restores-model@{tip}"}"#;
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
const MODEL_EDIT: &[Edit] = &[Append(MODEL, "// a changed model\n")];
const BASE: &[&str] = &["--base", "origin/main"];
const QUINT_ROW: &str = "e-release-keeps-the-record";
const CREDITED: &str = r#""credited""#;
/// The reset of the credit that [`CREDIT`] writes.
const RESET: &[Edit] = &[
    Set(F, STATUS, r#""unchecked""#),
    Set(F, BOUNDS, "null"),
    Set(F, NOTED, "null"),
    Remove(FILED),
];
const OUTCOME_EDIT: &[Edit] = &[Set(
    EXPECTED,
    "cases/binder-reach-guarded-unlink/outcome",
    r#""ok""#,
)];
const RECORD_EDIT: &[Edit] = &[Set(
    CATALOG,
    "records/0/reference",
    r#""another reference""#,
)];
const FROZEN_EDIT: &[Edit] = &[Append(E_FROZEN, "changed\n")];
const ROW_CREDITED: &[Edit] = &[Set(E, "rows/1/status", CREDITED)];
/// A case that the binder's record names and the lane's expected-outcome file declares, with an
/// outcome, and that the Quint runner does not list: the catalog's admission passes it, and the
/// lane pins nothing for it.
const UNLISTED_CASE: &[Edit] = &[
    Set(CATALOG, "records/4/tests/-", r#""binder-no-such-case""#),
    Set(EXPECTED, "tests/-", r#""binder-no-such-case""#),
    Set(
        EXPECTED,
        "cases/binder-no-such-case",
        r#"{"outcome": "ok"}"#,
    ),
];
const UNLISTED: &str =
    r#"its record names the case "binder-no-such-case", which the Quint runner does not list$"#;
/// The fixture's first row alone, as the rows of its ledger.
const ONE_ROW: &str = r#"[{"id": "e-release-keeps-the-record", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-release-keeps-the-record --job quint --record binder-unlink-only-after-restores-model", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}]"#;
const ROW_OPEN: &[Edit] = &[Set(E, "rows/1/status", r#""open""#)];
/// A third row of the fixture's ledger, open.
const ROW_NEW: &str = r#"{"id": "e-new", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-new --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}"#;
/// The fixture's second row as [`ROW_CREDITED`] leaves it, with `bounds`, its keys and those of
/// its `bounds` in another order.
const ROW_MOVED: &str = r#"{"bounds": {"hosts": 1, "units": 4}, "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}, "status": "credited", "id": "e-unit-one-holds"}"#;
/// The expected outcome of a case that the binder's record names as a control's test.
const CONTROL_EDIT: &[Edit] = &[Set(
    EXPECTED,
    "cases/binder-mutant-release-skips-network/outcome",
    r#""ok""#,
)];
const FROZEN: &str = "\"verification/e/statements/one.md\", under the base's frozen_paths, differs from the base, and these rows read credited: e-unit-one-holds";
/// A project file with an entry for a directory ahead of the fixture's own, and the name that
/// entry holds without its slash, which is no file under the directory.
const TWO_ENTRIES: &str =
    "frozen_paths:\n  - verification/e/others/\n  - verification/e/statements/\n";
const STEM: &str = "verification/e/others";
/// A row that reads credited under an id with a line feed, which no head's ledger can hold.
const LINE_FED: &str = r#"{"id": "x\ny", "status": "credited", "judge": "a judge"}"#;
const LINE_FED_SIBLING: &str = "a base row that reads credited under an id with a line feed, beside a credited row that the head drops";
/// The fixture's second row, credited and open, and the rows of its ledger with that row so.
const ROW_HELD: &str = r#"{"id": "e-unit-one-holds", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}"#;
const ROW_FREE: &str = r#"{"id": "e-unit-one-holds", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}"#;
const ROW_NO_STATEMENT: &str = r#"{"id": "e-unit-one-holds", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}"#;
const ROW_NO_MUTANT: &str = r#"{"id": "e-unit-one-holds", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}}"#;
/// The fixture's second row as credited with one member more: under a name that ends in an
/// unpaired surrogate, and under the name that ends in the six characters of its escape.
const ROW_LONE: &str = r#"{"id": "e-unit-one-holds", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}, "z\ud800": 1}"#;
const ROW_ESCAPED: &str = r#"{"id": "e-unit-one-holds", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}, "z\\ud800": 1}"#;
const ROWS_HELD: &str = r#"[{"id": "e-release-keeps-the-record", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-release-keeps-the-record --job quint --record binder-unlink-only-after-restores-model", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}, {"id": "e-unit-one-holds", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}]"#;
const ROWS_FREE: &str = r#"[{"id": "e-release-keeps-the-record", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-release-keeps-the-record --job quint --record binder-unlink-only-after-restores-model", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}, {"id": "e-unit-one-holds", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}]"#;
/// The fixture's target, a second target under its id with other bounds, and the fixture's
/// target alone as the targets of its ledger.
const TARGET_OWN: &str = r#"{"id": "e-binder-restore-model", "backend": "quint", "kind": "model", "artifact": "quint", "bounds": "two binders", "paths": ["quint/binder.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]}"#;
const TARGET_TWICE: &str = r#"{"id": "e-binder-restore-model", "backend": "quint", "kind": "model", "artifact": "quint", "bounds": "three binders", "paths": ["quint/binder.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]}"#;
const TARGETS_ONE: &str = r#"[{"id": "e-binder-restore-model", "backend": "quint", "kind": "model", "artifact": "quint", "bounds": "two binders", "paths": ["quint/binder.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]}]"#;
const UNLINKED: &str = r#""the owner's statement""#;
/// The credit of the fixture's property at the tip commit, and the properties of its ledger as
/// that property alone, held at the tip commit.
const CREDIT_TIP: &[Edit] = &[
    Set(F, STATUS, HELD),
    Set(F, BOUNDS, r#""two binders""#),
    Set(F, NOTED, CHECK_TIP),
    Write(FILED, RECORD_TIP),
];
const HELD_ALONE: &str = r#"[{"id": "e-unlink-only-after-restores", "target": "e-binder-restore-model", "name": "UnlinkOnlyAfterRestores", "status": "held-bounded", "bounds": "two binders", "check": "quint:binder-unlink-only-after-restores-model@{tip}", "intent": {"kind": "design-doc", "ref": "verification/obligations.json, record binder-unlink-only-after-restores-model"}}]"#;
/// The credit of both properties of a ledger that holds [`SECOND`], at the tip commit.
const CREDIT_BOTH: &[Edit] = &[
    Set(F, STATUS, HELD),
    Set(F, BOUNDS, r#""two binders""#),
    Set(F, NOTED, CHECK_TIP),
    Write(FILED, RECORD_TIP),
    Set(F, "properties/1/status", HELD),
    Set(F, "properties/1/bounds", r#""two binders""#),
    Set(F, "properties/1/check", CHECK_TIP),
    Write("formal/records/properties/e-second.json", RECORD_TIP),
];
const OTHER_TARGET: &str = r#"{"id": "e-other", "backend": "quint", "kind": "model", "artifact": "quint",
 "bounds": "two binders",
 "paths": ["quint/binder.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]}"#;
/// The paths of a target that holds another family's model in the place of the binder's.
const PATHS_BOARD: &str =
    r#"["quint/board.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]"#;
/// A case of the family of joined models beside the binder's record's own: the runner lists
/// `capture.qnt` and `suffix.qnt` as its inputs, and its family names `joins.qnt`, which the
/// target's paths gain here.
const JOINED: &[Edit] = &[
    Set(
        CATALOG,
        "records/4/tests/-",
        r#""join-capture-suffix-safety""#,
    ),
    Set(
        F,
        "targets/0/paths",
        r#"["quint/binder.qnt", "quint/joins.qnt", "crates/kestrike-tools/src/quint_check/binder.rs"]"#,
    ),
];
/// The binder's record with one test, the projection that runs its own step, on a target whose
/// paths hold each model the record's cases read and the join family's own file of the runner.
const JOIN_PINNED: &[Edit] = &[
    Set(
        CATALOG,
        "records/4/tests",
        r#"["join-prefix-saturation-safety"]"#,
    ),
    Set(
        F,
        "targets/0/paths",
        r#"["quint/binder.qnt", "quint/joins.qnt", "quint/prefix.qnt", "quint/saturation.qnt", "crates/kestrike-tools/src/quint_check/join.rs"]"#,
    ),
];
/// The refusals of a changed model under the held status that [`CREDIT`] writes: the head's
/// rule at the check's commit, and the comparison with the merge base.
const MODEL_REFUSED: &[(&str, &str, &str)] = &[
    ("ledger-held", P, "the file quint/binder.qnt at the commit"),
    (
        "ledger-change",
        P,
        "the file quint/binder.qnt differs from the base's",
    ),
];

/// The good fixture with no argument and no refusal, and the same with one ledger named, alone
/// or behind the base: each row of the table starts from one of them.
#[rustfmt::skip]
const GOOD: Case = Case {
    name: "", falsifier: "", side: &[], base: &[], ahead: &[], tip: &[], long: false, index: &[], head: &[], staged: &[], args: &[], refused: &[], read: &[], notice: "", word: "",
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
/// The judge of the same row in its second selection form, exact tests of one cargo target; the
/// same for a lane that takes no such selection; one with a test named twice; the row's own
/// judge with the fixture's project file named behind the ledger; and the same with a file the
/// fixture lacks.
const J_TESTS: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --package replay --target lib --test unit::one --test unit::two""#;
const J_TESTS_OTHER: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --package replay --target shared_it --test unit::one""#;
const J_TESTS_JOB: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job quint --package replay --target lib --test unit::one""#;
const J_TESTS_TWICE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --package replay --target lib --test unit::one --test unit::one""#;
/// The judge of the same row over exact tests with a module, which no judge of the `workspace`
/// lane names; and its judge over the record of another job with a module that misfits the
/// job it names, which meets the refusal of its record and not the module's.
const J_TESTS_MODULE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --module credit_model --package replay --target lib --test unit::one""#;
const J_JOB_MODULE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job quint --module credit_model --record unit-one""#;
/// The judge of the same row over exact tests of the library of a package that the inventory
/// does not list, and over one test of the library of the package it lists.
const J_TESTS_GHOST: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --package ghost --target lib --test unit::one""#;
const J_TESTS_ONE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --package replay --target lib --test unit::one""#;
/// The judge of the same row over a record whose id opens with a slash, and over one whose id
/// holds a slash behind a colon; and the judge of a row under an id of each form.
const J_SLASHED: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record /unit-one""#;
const J_COLONED: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit:/one""#;
const J_ROW_CACHE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row r:/cache --job workspace --record unit-one""#;
const J_ROW_GROUP: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row group:/one --job workspace --record unit-one""#;
const J_PROJECT: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/e/project.yaml --row e-unit-one-holds --job workspace --record unit-one""#;
const J_PROJECT_GONE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/e/other.yaml --row e-unit-one-holds --job workspace --record unit-one""#;
const J_RENAMED: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-renamed --job workspace --record unit-one""#;
/// A project file that stands apart from the one beside the fixture's ledger, the one file
/// under the directory it freezes, which that other project file does not freeze, and the
/// judge of the fixture's second row with this project file named.
const NAMED: &str = "verification/e/named.yaml";
const NAMED_FROZEN: &str = "verification/e/kept/one.md";
const J_NAMED: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/e/named.yaml --row e-unit-one-holds --job workspace --record unit-one""#;
/// A base whose second row reads credited under [`J_NAMED`], with the project file and the
/// file it freezes, and a change of that file.
const NAMED_BASE: &[Edit] = &[
    Write(NAMED, "frozen_paths:\n  - verification/e/kept/\n"),
    Write(NAMED_FROZEN, "kept\n"),
    Set(E, JUDGE, J_NAMED),
    Set(E, "rows/1/status", CREDITED),
];
const NAMED_EDIT: &[Edit] = &[Append(NAMED_FROZEN, "changed\n")];
/// The flow-form list of a project file, which the rule reads as no list, and the refusal of a
/// ledger a row of which names [`NAMED`] with that list.
const FLOW_LIST: &[Edit] = &[Write(NAMED, "frozen_paths: []\n")];
const FLOW_REFUSED: &[(&str, &str, &str)] = &[(
    "ledger-project",
    E,
    "verification/e/named.yaml: its line \"frozen_paths: []\" holds text behind the key or spells it otherwise, which the list's two readers read differently$",
)];
/// A third row of the fixture's ledger that reads open under a judge that names [`NAMED`].
const ROW_NAMED_OPEN: &str = r#"{"id": "e-named-open", "status": "open", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/e/named.yaml --row e-named-open --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}"#;
/// A third row of the fixture's ledger that reads credited under a judge that names [`NAMED`].
const ROW_NAMED_TOO: &str = r#"{"id": "e-named-too", "status": "credited", "judge": "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/e/named.yaml --row e-named-too --job workspace --record unit-one", "statement": {"path": "verification/e/statements/one.md"}, "mutant": {"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "c"}}"#;
/// The judge of that row with the project file beside the fixture's other verification ledger
/// named in the place of [`NAMED`]: a file of the tree whose list freezes nothing under the
/// directory that [`NAMED`] freezes. And the one refusal of a row that reads `credited` at the
/// base and at the head under another judge.
const J_NAMED_ELSE: &str = r#""scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --project verification/b/project.yaml --row e-unit-one-holds --job workspace --record unit-one""#;
const JUDGE_KEPT: &[(&str, &str, &str)] = &[(
    "ledger-change",
    ROW,
    "its judge differs from the base's, where the row reads credited, and the head's row does not read open$",
)];
/// The fixture's second row as a sampled row that assumes the catalog's record `ledger-one`
/// beside an assumption that names no record; a change of that record; that record taken out
/// of the catalog and out of the list of records with no control, as the admission holds a
/// record's removal; and the two refusals of a credited row over an assumed record that the
/// catalog no longer holds, the head's and the comparison's with the merge base.
const ASSUMES: &[Edit] = &[
    Set(E, "rows/1/strength", r#""sampled""#),
    Set(
        E,
        "rows/1/assumptions",
        r#"["one caller", "verification/obligations.json, record ledger-one"]"#,
    ),
];
const ASSUMED_EDIT: &[Edit] = &[Set(
    CATALOG,
    "records/2/reference",
    r#""another reference""#,
)];
const ASSUMED_REMOVED: &[Edit] = &[
    Without(CATALOG, "records", "ledger-one"),
    Write("verification/control-less.json", "[\n  \"unit-two\"\n]\n"),
];
const ASSUMED_GONE: &[(&str, &str, &str)] = &[
    (
        "ledger-link",
        ROW,
        "its assumptions name the record \"ledger-one\", which verification/obligations.json lacks$",
    ),
    (
        "ledger-change",
        ROW,
        "the assumed record \"ledger-one\" differs from the base's, where the row reads credited, and the head's row does not read open$",
    ),
];

/// The table: each falsifier of PT1 to PT4 and of the readings beside them (what a named file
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
    Case { name: "a row selects exact tests of one cargo target for the workspace lane",
        falsifier: "PT1: a judge of the second selection form is refused",
        head: &[&[Set(E, JUDGE, J_TESTS)]], ..ON_E },
    Case { name: "a credited row selects exact tests of a target that the inventory lists for another package alone",
        falsifier: "PT1: a row passes as credited whose exact tests the command row always refuses: the lane's run reports a target by its executable's name, which the inventory lists for the judge's package and for no other",
        head: &[&[Set("scripts/test-inventory.json", "ordinary/other", r#"{"targets": ["shared_it"]}"#), Set(E, JUDGE, J_TESTS_OTHER)], ROW_CREDITED],
        refused: &[("ledger-link", ROW, "the lane's run names no one target for the judge's replay shared_it: scripts/test-inventory.json lists no target shared_it for the package replay$")], ..ON_E },
    Case { name: "a row selects exact tests for another lane",
        falsifier: "PT1: a selection of exact tests passes for a lane whose judge reads none",
        head: &[&[Set(E, JUDGE, J_TESTS_JOB)]],
        refused: &[("ledger-link", ROW, "its judge selects exact tests, which the rule reads for the jobs workspace and loom alone")], ..ON_E },
    Case { name: "a row selects one test twice",
        falsifier: "PT1: a judge outside the forms passes",
        head: &[&[Set(E, JUDGE, J_TESTS_TWICE)]],
        refused: &[("ledger-no-link", ROW, "its judge is not")], ..ON_E },
    Case { name: "a row of the workspace lane selects exact tests with a module",
        falsifier: "PT1: a row passes with a module that misfits its job: a module keys no record of the workspace lane, and the command row refuses the judge's words",
        head: &[&[Set(E, JUDGE, J_TESTS_MODULE)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the job \"workspace\" takes no --module, which keys the records of another job, and its judge names the module \"credit_model\"$")], ..ON_E },
    Case { name: "a row names another job than its record's, with a module that misfits that job",
        falsifier: "PT1: the module's refusal stands ahead of the refusal of a record that is not of the judge's job",
        head: &[&[Set(E, JUDGE, J_JOB_MODULE)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: verification/obligations.json holds no record unit-one of the job quint, which its judge names$")], ..ON_E },
    Case { name: "an open row's mutant expects a text that ends in a space",
        falsifier: "PT1: a row passes on which the command row ends at exit 2 at every commit: the command takes no rejection by an expected text with white space at an end, and the admission holds the text to the command's own reading of its form",
        head: &[&[Set(E, "rows/1/mutant", r#"{"expect": "moved by 2 "}"#)]],
        refused: &[("ledger-link", ROW, "the command row takes no rejection by its mutant.expect: it holds a mutant whose expected text, its mutant.expect, opens or ends with white space, which a report's line does not keep at its ends$")], ..ON_E },
    Case { name: "an open row's mutant expects a text with no white space at its ends",
        falsifier: "PT1: a row whose expected text the command takes is refused for holding a mutant",
        head: &[&[Set(E, "rows/1/mutant", r#"{"path": "quint/binder.qnt", "old": "a", "new": "b", "expect": "moved by 2"}"#)]], ..ON_E },
    Case { name: "an open row's mutant expects a text that opens with a slash",
        falsifier: "PT1: a row passes on which the command row ends at exit 2 at every commit: a rejection's detail holds the row's expected text as words of its own, and no receipt's key holds a word that opens with a slash, so the admission holds the text to the command's own reading of its form",
        head: &[&[Set(E, "rows/1/mutant", r#"{"expect": "/src/lib.rs:6:5"}"#)]],
        refused: &[("ledger-link", ROW, "the command row takes no rejection by its mutant.expect: it holds a mutant whose expected text, its mutant.expect, holds an absolute path, which no receipt's key holds$")], ..ON_E },
    Case { name: "an open row holds no statement",
        falsifier: "PT1: a row passes on which the command row ends at exit 2 at every commit: the command reads the row's statement.path, and a refusal that names no member tells a ledger's author nothing to write",
        head: &[&[Set(E, "rows/1", ROW_NO_STATEMENT)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it lacks statement.path: a row holds statement.path and mutant.path, each a path below the top with no white space in it, and the texts mutant.old, mutant.new and mutant.expect$")], ..ON_E },
    Case { name: "an open row states its statement as a text",
        falsifier: "PT1: a row passes whose statement is a text with no path, which the command row refuses at every commit",
        head: &[&[Set(E, "rows/1/statement", r#""a unit holds""#)]],
        refused: &[("ledger-link", ROW, "the command row gives no verdict on the row: it lacks statement.path: a row holds statement.path and mutant.path, each a path below the top")], ..ON_E },
    Case { name: "an open row's statement names an absolute path",
        falsifier: "PT1: a row passes whose statement.path is no path below the top, which the command row refuses at every commit",
        head: &[&[Set(E, "rows/1/statement/path", r#""/verification/e/statements/one.md""#)]],
        refused: &[("ledger-link", ROW, "the command row gives no verdict on the row: it lacks statement.path: a row holds statement.path and mutant.path, each a path below the top")], ..ON_E },
    Case { name: "an open row holds no mutant",
        falsifier: "PT1: a row passes with no mutant, on which the command row ends at exit 2 at every commit, or is refused by a sentence that names none of the four members it lacks",
        head: &[&[Set(E, "rows/1", ROW_NO_MUTANT)]],
        refused: &[("ledger-link", ROW, "the command row gives no verdict on the row: it lacks mutant.path, mutant.old, mutant.new, mutant.expect: a row holds statement.path and mutant.path, each a path below the top with no white space in it, and the texts mutant.old, mutant.new and mutant.expect$")], ..ON_E },
    Case { name: "an open row's mutant states its expected text under the name expected",
        falsifier: "PT1: a row passes whose mutant holds its expected text under another name than expect, which the command row reads as no expected text",
        head: &[&[Set(E, "rows/1/mutant", r#"{"path": "quint/binder.qnt", "old": "a", "new": "b", "expected": "c"}"#)]],
        refused: &[("ledger-link", ROW, "the command row gives no verdict on the row: it lacks mutant.expect: a row holds statement.path and mutant.path, each a path below the top")], ..ON_E },
    Case { name: "an open row's mutant states its expected text as a number",
        falsifier: "PT1: a row passes whose mutant.expect is no text: the rule holds an expected text to the command's reading only where it is a text",
        head: &[&[Set(E, "rows/1/mutant/expect", "7")]],
        refused: &[("ledger-link", ROW, "the command row gives no verdict on the row: it lacks mutant.expect: a row holds statement.path and mutant.path, each a path below the top")], ..ON_E },
    Case { name: "an open row's mutant holds an old text of two lines",
        falsifier: "PT1: a row passes whose mutant is no one line, which the command row refuses at every commit, or is refused by a sentence that does not say which text holds the line feed",
        head: &[&[Set(E, "rows/1/mutant/old", r#""a\nA""#)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it holds a mutant whose mutant.old holds a line feed: a mutant is one line$")], ..ON_E },
    Case { name: "an open row's mutant holds a new text that ends in a line feed",
        falsifier: "PT1: a row passes whose mutant's new text holds a line feed, which the command row refuses at every commit",
        head: &[&[Set(E, "rows/1/mutant/new", r#""b\n""#)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it holds a mutant whose mutant.new holds a line feed: a mutant is one line$")], ..ON_E },
    Case { name: "an open row's mutant holds an empty old text",
        falsifier: "PT1: a row passes whose mutant's old text is empty, on which the command row ends at exit 2 at every commit: an empty text stands once in no file",
        head: &[&[Set(E, "rows/1/mutant/old", r#""""#)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it holds a mutant whose mutant.old is empty, which stands once in no file$")], ..ON_E },
    Case { name: "an open row's mutant holds a new text that is its old text",
        falsifier: "PT1: a row passes whose mutant changes nothing, on which the command row ends at exit 2 at every commit",
        head: &[&[Set(E, "rows/1/mutant/new", r#""a""#)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it holds a mutant whose mutant.new is its mutant.old, so it changes nothing$")], ..ON_E },
    Case { name: "an open row's statement names a path that holds a space",
        falsifier: "PT1: a row passes whose statement.path holds white space, which the command row refuses at every commit, or is refused by a sentence that says nothing of white space: a check that the path opens with no slash, in the place of the command's reading of a path, passes it",
        head: &[&[Set(E, "rows/1/statement/path", r#""verification/e/statements/my one.md""#)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it lacks statement.path: a row holds statement.path and mutant.path, each a path below the top with no white space in it, and the texts mutant.old, mutant.new and mutant.expect$")], ..ON_E },
    Case { name: "an open row's mutant names a path that leads above the top",
        falsifier: "PT1: a row passes whose mutant.path is no path below the top, which the command row refuses at every commit: a reading of mutant.path with no check of its form passes it",
        head: &[&[Set(E, "rows/1/mutant/path", r#""../a.rs""#)]],
        refused: &[("ledger-link", ROW, "row e-unit-one-holds: the command row gives no verdict on the row: it lacks mutant.path: a row holds statement.path and mutant.path, each a path below the top with no white space in it, and the texts mutant.old, mutant.new and mutant.expect$")], ..ON_E },
    Case { name: "a credited row selects exact tests of the library of a package that the inventory does not list",
        falsifier: "PT1: a row passes as credited whose exact tests the command row refuses at every commit: the lane's run reports a library by its executable's name, and the inventory lists no target for the judge's package under which it could",
        head: &[&[Set(E, JUDGE, J_TESTS_GHOST)], ROW_CREDITED],
        refused: &[("ledger-link", ROW, "the lane's run names no one target for the judge's ghost lib: scripts/test-inventory.json lists no target for the package ghost that it lists for no other package$")], ..ON_E },
    Case { name: "a credited row selects exact tests of the library of a package that the inventory lists with a target of its own",
        falsifier: "PT1: a row of a listed package's library is refused, whose own name is Cargo's to give and not the inventory's",
        head: &[&[Set("scripts/test-inventory.json", "ordinary/other", r#"{"targets": ["other_it"]}"#), Set(E, JUDGE, J_TESTS_ONE)], ROW_CREDITED], ..ON_E },
    Case { name: "a row's judge names its record by an id that opens with a slash",
        falsifier: "PT1: a row passes whose judge the command row refuses at every commit: the command's words hold an absolute path, which no receipt's key holds, and the catalog holds a record of that id under the judge's job",
        head: &[&[Set(CATALOG, "records/0/id", r#""/unit-one""#), Set(E, JUDGE, J_SLASHED)]],
        refused: &[("ledger-no-link", ROW, "its judge holds an absolute path, /unit-one, which no receipt's key holds, so the command row gives no verdict on the row$")], ..ON_E },
    Case { name: "a row's judge names its record by an id with a slash behind a colon",
        falsifier: "PT1: a row passes whose judge's record the reader of a detail's absolute paths takes as a place outside the tree: that reader cuts a word at a colon",
        head: &[&[Set(CATALOG, "records/0/id", r#""unit:/one""#), Set(E, JUDGE, J_COLONED)]],
        refused: &[("ledger-no-link", ROW, "its judge holds an absolute path, unit:/one, which no receipt's key holds, so the command row gives no verdict on the row$")], ..ON_E },
    Case { name: "a row stands under an id with a slash behind a colon",
        falsifier: "PT1: a row passes under an id that the command row refuses among its words as an absolute path, so that no run of the row writes a receipt",
        head: &[&[Set(E, "rows/1/id", r#""r:/cache""#), Set(E, JUDGE, J_ROW_CACHE)]],
        refused: &[("ledger-no-link", "r:/cache", "its judge holds an absolute path, r:/cache, which no receipt's key holds, so the command row gives no verdict on the row$")], ..ON_E },
    Case { name: "a row stands under an id of two words with a slash behind their colon",
        falsifier: "PT1: a row passes under an id whose part behind a colon opens with a slash, which the command row refuses among its words",
        head: &[&[Set(E, "rows/1/id", r#""group:/one""#), Set(E, JUDGE, J_ROW_GROUP)]],
        refused: &[("ledger-no-link", "group:/one", "its judge holds an absolute path, group:/one, which no receipt's key holds, so the command row gives no verdict on the row$")], ..ON_E },
    Case { name: "a row's judge names a project file of the tree",
        falsifier: "PT1: a judge that names its project file is refused",
        head: &[&[Set(E, JUDGE, J_PROJECT)]], ..ON_E },
    Case { name: "a row's judge names a project file the tree lacks",
        falsifier: "PT1: a judge passes that names a project file which is no file",
        head: &[&[Set(E, JUDGE, J_PROJECT_GONE)]],
        refused: &[("ledger-link", ROW, "its judge names the project file verification/e/other.yaml, which is no file of the tree"),
            ("ledger-project", E, "verification/e/other.yaml: the tree holds no such file$")], ..ON_E },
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
    Case { name: "the commit a check names holds no such property",
        falsifier: "PT2: a check passes on a commit older than its entry, with no item compared",
        head: &[CREDIT, &[Set(F, "properties/0/id", r#""e-renamed""#), Write("formal/records/properties/e-renamed.json", RECORD_FILE)]],
        refused: &[("ledger-held", "e-renamed", "holds no such property in this ledger")], ..ON_F },
    Case { name: "a file differs at the commit a check names",
        falsifier: "PT2: a check passes at whose commit a file of the target differs",
        head: &[CREDIT, MODEL_EDIT],
        refused: &[("ledger-held", P, "the file quint/binder.qnt at the commit")], ..ON_F },
    Case { name: "the obligation record differs at the commit a check names",
        falsifier: "PT2: a check passes at whose commit the record differs",
        head: &[CREDIT, &[Set(CATALOG, "records/4/reference", r#""another reference""#)]],
        refused: &[("ledger-held", P, "the obligation record at the commit")], ..ON_F },
    Case { name: "an expected outcome differs at the commit a check names",
        falsifier: "PT2: a check passes at whose commit a named case's expected entry differs",
        head: &[CREDIT, &[Set(EXPECTED, "cases/binder-reach-guarded-unlink/outcome", r#""ok""#)]],
        refused: &[("ledger-held", P, "the expected outcome of the case binder-reach-guarded-unlink at the commit")], ..ON_F },
    Case { name: "the target's bounds differ at the commit a check names",
        falsifier: "PT2: a check passes at whose commit the target differs",
        head: &[CREDIT, &[Set(F, "targets/0/bounds", r#""three binders""#), Set(F, BOUNDS, r#""three binders""#),
            Set(FILED, "bounds", r#""three binders""#)]],
        refused: &[("ledger-held", P, "its target's bounds at the commit")], ..ON_F },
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
        refused: &[("ledger-no-link", "guest::binds", "scripts/test-registry.json: row guest::binds: its judge is not"),
            ("ledger-project", "scripts/test-registry.json", "scripts/project.yaml: the tree holds no such file")], ..GOOD },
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
    Case { name: "a changed model under a standing held status",
        falsifier: "PT4: a changed compared item passes while the status stands",
        base: &[CREDIT], head: &[MODEL_EDIT], refused: MODEL_REFUSED, ..BASE_F },
    Case { name: "a changed model against a reset",
        falsifier: "PT4: the reset that passes is refused",
        base: &[CREDIT], head: &[MODEL_EDIT, RESET], ..BASE_F },
    Case { name: "a changed model against a fresh credit at a commit that holds the change",
        falsifier: "PT4: the fresh credit that passes is refused",
        base: &[CREDIT], tip: &[MODEL_EDIT, RESET],
        head: &[CREDIT, &[Set(F, NOTED, CHECK_TIP), Set(FILED, "check", CHECK_TIP)]], ..BASE_F },
    Case { name: "a changed model on a merged tree: the credit and the change come from two parents",
        falsifier: "PT4: a changed compared item passes on a merged tree",
        side: &[MODEL_EDIT], base: &[CREDIT], refused: MODEL_REFUSED, ..BASE_F },
    Case { name: "a changed expected outcome under a standing held status",
        falsifier: "PT4: a changed expected entry of a named case passes while the status stands",
        base: &[CREDIT], head: &[OUTCOME_EDIT],
        refused: &[("ledger-held", P, "the expected outcome of the case binder-reach-guarded-unlink at the commit"),
            ("ledger-change", P, "the expected outcome of the case binder-reach-guarded-unlink differs")], ..BASE_F },
    Case { name: "a property the base lacks enters held",
        falsifier: "PT4: an entry the base lacks enters under a held status",
        base: &[&[Set(F, "properties", "[]")]], head: &[&[Write(F, FORMAL)], CREDIT],
        refused: &[("ledger-change", P, "enters as held-bounded, not unchecked")], ..BASE_F },
    Case { name: "a changed record under a credited row",
        falsifier: "PT4: a credited row passes whose obligation record changed",
        base: &[ROW_CREDITED], head: &[RECORD_EDIT],
        refused: &[("ledger-change", ROW, "the obligation record differs from the base's")], ..BASE_E },
    Case { name: "a changed record under a row that reads open again",
        falsifier: "PT4: the reset that passes is refused",
        base: &[ROW_CREDITED], head: &[RECORD_EDIT, ROW_OPEN], ..BASE_E },
    Case { name: "a changed expected outcome under a credited row of a Quint record",
        falsifier: "PT4: a credited row passes whose named expected entry changed",
        base: &[&[Set(E, "rows/0/status", CREDITED)]], head: &[OUTCOME_EDIT],
        refused: &[("ledger-link", QUINT_ROW, "the expected outcome of the case binder-reach-guarded-unlink is not the entry the lane pins for it"),
            ("ledger-change", QUINT_ROW, "the expected outcome of the case binder-reach-guarded-unlink differs")], ..BASE_E },
    Case { name: "a credited row leaves under another id",
        falsifier: "PT4: a credited row sheds its standing by a new id",
        base: &[ROW_CREDITED], head: &[&[Set(E, "rows/1/id", r#""e-renamed""#), Set(E, JUDGE, J_RENAMED)]],
        refused: &[("ledger-change", ROW, "the head holds no such row"),
            ("ledger-change", "e-renamed", "enters as credited, not open")], ..BASE_E },
    Case { name: "a file under the base's frozen paths differs beside a credited row",
        falsifier: "PT4: a row reads credited where a frozen file differs",
        base: &[ROW_CREDITED], head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, differs from the base, and these rows read credited: e-unit-one-holds")], ..BASE_E },
    Case { name: "a frozen file differs and every row reads open",
        falsifier: "PT4: a freeze that resets its rows is refused",
        base: &[ROW_CREDITED], head: &[FROZEN_EDIT, ROW_OPEN], ..BASE_E },
    Case { name: "a row the base lacks enters credited",
        falsifier: "PT4: an entry the base lacks enters credited",
        base: &[&[Set(E, "rows", "[]")]],
        head: &[&[Set(E, "rows/0", ROW_HELD)]],
        refused: &[("ledger-change", ROW, "enters as credited, not open")], ..BASE_E },
    Case { name: "a status rises beside another edit of the ledger",
        falsifier: "PT4: a status rises beside another edit",
        head: &[ROW_CREDITED, &[Set(E, "rows/0/oracle", r#""a new oracle""#)]],
        refused: &[("ledger-change", E, "the status of the row e-unit-one-holds rises beside another edit")], ..BASE_E },
    Case { name: "a status rises alone",
        falsifier: "PT4: a credit change that changes statuses alone is refused",
        head: &[ROW_CREDITED], ..BASE_E },
    Case { name: "a row the base holds comes to read a word that is no status of a row",
        falsifier: "PT4: a row of the base passes under a misspelled status, which no rule of a credit reads as open or as credited, where a row that enters under it is refused",
        head: &[&[Set(E, "rows/1/status", r#""creditted""#)]],
        refused: &[("ledger-change", ROW, "row e-unit-one-holds: the base holds the row, and it reads \"creditted\", not open or credited$")], ..BASE_E },
    Case { name: "a credited row of the base comes to read a status that is no text",
        falsifier: "PT4: a credited row sheds its status for a value that no rule reads, and no refusal names it",
        base: &[ROW_CREDITED], head: &[&[Set(E, "rows/1/status", "7")]],
        refused: &[("ledger-change", ROW, "row e-unit-one-holds: the base holds the row, and it reads no text, not open or credited$")], ..BASE_E },
    Case { name: "a row the base holds comes to read a status of two lines",
        falsifier: "PT4: the refusal of a status prints the word as the ledger holds it, so a status with a line feed makes a refusal of two lines, of which the second reads as a line of the run's own",
        head: &[&[Set(E, "rows/1/status", r#""open\nverify-receipts: credited""#)]],
        refused: &[("ledger-change", ROW, r#"row e-unit-one-holds: the base holds the row, and it reads "open\nverify-receipts: credited", not open or credited$"#)], ..BASE_E },
    Case { name: "a row's assumption is the id of a record in one word",
        falsifier: "a row that names a record by its id alone assumes none, and the run says nothing of the form by which a row names one",
        head: &[&[Set(E, "rows/1/assumptions", r#"["one caller", "ledger-one"]"#)]],
        word: "ledger-word: verification/e/ledger.json: row e-unit-one-holds: its assumptions hold \"ledger-one\", the id of a record of verification/obligations.json in one word, which names no record to the rule: a row assumes a record as `verification/obligations.json, record <record id>`", ..ON_E },
    Case { name: "a row's assumption is one word that is no record's id, beside one of several words that holds an id",
        falsifier: "the note of a record's id in one word is printed for a word that names no record of the catalog, or for an id inside a sentence",
        head: &[&[Set(E, "rows/1/assumptions", r#"["DURABLE", "the record ledger-one holds"]"#)]], ..ON_E },
    Case { name: "a property's intent.ref is the id of a record in one word",
        falsifier: "a property that names its record by the id alone links none, and the run says nothing of the form by which a property links one",
        head: &[&[Set(F, REF, r#""binder-unlink-only-after-restores-model""#)]],
        notice: "the formal validator: e-unlink-only-after-restores",
        word: "ledger-word: formal/ledger.json: property e-unlink-only-after-restores: its intent.ref is \"binder-unlink-only-after-restores-model\", the id of a record of verification/obligations.json in one word, which links no record: a property links its record as `verification/obligations.json, record <record id>`", ..ON_F },
    Case { name: "a project file whose opening line holds a comment behind the key",
        falsifier: "the frozen paths read empty, and a credited row passes beside a frozen change",
        head: &[&[Write(E_PROJECT, "frozen_paths: # the frozen files\n  - verification/e/statements/\n")]],
        refused: &[("ledger-project", E, "holds text behind the key")], ..ON_E },
    Case { name: "a project file with an item in quotes",
        falsifier: "a frozen path is read with its quotes and compared with no file",
        head: &[&[Write(E_PROJECT, "frozen_paths:\n  - \"verification/e/statements/\"\n")]],
        refused: &[("ledger-project", E, "takes a form the list's two readers read differently")], ..ON_E },
    Case { name: "a base whose project file gives no frozen paths, beside a credited row",
        falsifier: "PT4: a row reads credited over frozen paths the rule could not read",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n")]],
        refused: &[("ledger-project", E, "reads empty"),
            ("ledger-change", E, "gives no frozen_paths to compare")], ..BASE_E },
    Case { name: "a base with no project file, beside a credited row",
        falsifier: "PT4: a row reads credited where the base froze nothing the rule can read",
        base: &[ROW_CREDITED, &[Remove(E_PROJECT)]],
        refused: &[("ledger-project", E, "verification/e/project.yaml: the tree holds no such file"),
            ("ledger-change", E, "gives no frozen_paths to compare: the base holds no such file")], ..BASE_E },
    Case { name: "a ledger of rows comes to hold targets and properties",
        falsifier: "PT4: a credited row leaves with its ledger's kind",
        base: &[ROW_CREDITED], head: &[&[Write(E, r#"{"schema": 1, "targets": [], "properties": []}"#)]],
        refused: &[("ledger-change", E, "the head holds none of its entries that stand under a credit: e-unit-one-holds")], ..BASE_E },
    Case { name: "a reset that drops the link and keeps the record file",
        falsifier: "PT4: a held property sheds its standing by giving up its link",
        base: &[CREDIT], head: &[MODEL_EDIT, &[Set(F, REF, UNLINKED), Set(F, STATUS, r#""unchecked""#), Set(F, NOTED, "null")]],
        refused: &[("ledger-change", P, "its intent.ref differs from the base's")], notice: "the formal validator: e-unlink-only-after-restores", ..BASE_F },
    Case { name: "a property's status rises alone",
        falsifier: "PT4: the credit of a property is refused as an edit beside its own status",
        head: &[CREDIT], ..BASE_F },
    Case { name: "a property's status rises beside an edit outside its entries",
        falsifier: "PT4: a status rises beside another edit",
        head: &[CREDIT, &[Set(F, "hypotheses", r#"["h"]"#)]],
        refused: &[("ledger-change", F, "the status of the property e-unlink-only-after-restores rises beside another edit")], ..BASE_F },
    Case { name: "a standing row beside an edit of another row, with no status raised",
        falsifier: "PT4: an edit beside a standing credit is refused as a rise",
        base: &[ROW_CREDITED], head: &[&[Set(E, "rows/0/oracle", r#""a new oracle""#)]], ..BASE_E },
    Case { name: "a frozen file differs in the head's commit, with a clean tree",
        falsifier: "PT4: the frozen paths are compared with the head commit, not the base",
        base: &[ROW_CREDITED], tip: &[FROZEN_EDIT], refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a frozen file differs and the head's project file lists a further path",
        falsifier: "PT4: the frozen paths are read from the head's project file",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/other/\n")]],
        head: &[FROZEN_EDIT, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/other/\n  - verification/e/statements/\n")]],
        ..BASE_E },
    Case { name: "the head's list of frozen paths lacks a path of the base's, beside a credited row",
        falsifier: "PT4: a frozen path leaves the list in one change and its file changes in the next",
        base: &[ROW_CREDITED], head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/other/\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths lack verification/e/statements/, which the base's list holds, and these rows read credited: e-unit-one-holds")], ..BASE_E },
    Case { name: "the head's list of frozen paths holds a narrower entry in a path's place",
        falsifier: "PT4: a frozen directory is narrowed to one of its files beside a credited row",
        base: &[ROW_CREDITED], head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/one.md\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths lack verification/e/statements")], ..BASE_E },
    Case { name: "the head's list of frozen paths only gains a path, beside a credited row",
        falsifier: "PT4: a list that grows resets the rows",
        base: &[ROW_CREDITED], head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n  - verification/e/other/\n")]],
        ..BASE_E },
    Case { name: "a frozen file differs beside a row the head credits",
        falsifier: "PT4: the frozen paths hold the rows credited at the base alone",
        head: &[FROZEN_EDIT, ROW_CREDITED], refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a frozen file is removed beside a credited row",
        falsifier: "PT4: a row reads credited where a frozen file is gone",
        base: &[ROW_CREDITED], head: &[&[Remove(E_FROZEN)]], refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a file enters a frozen directory in the head's commit",
        falsifier: "PT4: a row reads credited where a frozen directory gains a file",
        base: &[ROW_CREDITED], tip: &[&[Write("verification/e/statements/two.md", "new\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/two.md\", under the base's frozen_paths")], ..BASE_E },
    Case { name: "a file Git does not track stands in a frozen directory",
        falsifier: "PT4: a row reads credited where a frozen directory gains a file outside the index",
        base: &[ROW_CREDITED], head: &[&[Write("verification/e/statements/two.md", "new\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/two.md\", under the base's frozen_paths, is a file Git does not track")], ..BASE_E },
    Case { name: "a frozen file changes behind a mark of the index that hides it from Git's comparison",
        falsifier: "PT4: a frozen file changes under a mark of the index and the row stays credited",
        base: &[ROW_CREDITED], index: &[&["update-index", "--assume-unchanged", E_FROZEN]], head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, stands in the index as unchanged")], ..BASE_E },
    Case { name: "a frozen file changes behind a file-system monitor that reports no change",
        falsifier: "PT4: a frozen file changes where a monitor vouches for it and the row stays credited",
        base: &[ROW_CREDITED], index: MONITOR, head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a frozen file changes behind a skip-worktree mark of the index",
        falsifier: "PT4: a frozen file changes under a mark of the index and the row stays credited",
        base: &[ROW_CREDITED], index: &[&["update-index", "--skip-worktree", E_FROZEN]], head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, stands in the index as unchanged")], ..BASE_E },
    Case { name: "a file Git ignores stands in a frozen directory",
        falsifier: "PT4: a row reads credited where a frozen directory gains a file an ignore rule hides",
        base: &[ROW_CREDITED, &[Write(".gitignore", "*.tmp\n")]], head: &[&[Write("verification/e/statements/two.tmp", "new\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/two.tmp\", under the base's frozen_paths, is a file Git does not track")], ..BASE_E },
    Case { name: "a frozen file's change stands in the index, staged",
        falsifier: "PT4: a frozen change that the index holds is compared with the index and passes",
        base: &[ROW_CREDITED], head: &[FROZEN_EDIT], staged: &[E_FROZEN],
        refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a file under a second frozen path changes, behind a line that opens with U+001F",
        falsifier: "PT4: a comment line that one reader takes as white space ends the list for the other, and a frozen file behind it changes beside a credited row",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, PROJECT_UNIT), Write("verification/e/others/one.md", "one\n")]],
        head: &[&[Append("verification/e/others/one.md", "changed\n")]],
        refused: &[("ledger-project", E, "opens with white space other than a space"),
            ("ledger-change", E, "gives no frozen_paths to compare")], ..BASE_E },
    Case { name: "a linked property that never read held-bounded leaves the ledger",
        falsifier: "the rule's stated limit: a property under no credit is held to nothing when it leaves",
        base: &[&[Set(F, STATUS, r#""undecided""#)]], head: &[&[Set(F, "properties", "[]")]], ..BASE_F },
    Case { name: "a ledger changes kind over a linked property that never read held-bounded",
        falsifier: "the rule's stated limit: a ledger changes kind where no entry of the base stands under a credit, and is refused for that change",
        base: &[&[Set(F, STATUS, r#""undecided""#)]], head: &[&[Write(F, r#"{"rows": []}"#)]],
        refused: &[("ledger-project", F, "the tree holds no such file")], ..BASE_F },
    Case { name: "a check of the base's commit that names another record, beside a changed item",
        falsifier: "PT4: a check string of another record at the base's commit releases the comparison",
        base: &[CREDIT], head: &[MODEL_EDIT, &[Set(F, NOTED, CHECK_RECORD)]],
        refused: &[("ledger-held", P, "its check is not"),
            ("ledger-change", P, "the file quint/binder.qnt differs from the base's")], ..BASE_F },
    Case { name: "a property's status rises beside a change of another property's check",
        falsifier: "PT4: the check of a property the rule leaves changes beside a rise",
        base: &[&[Set(F, "properties/1", THIRD)]], head: &[CREDIT, &[Set(F, "properties/1/check", r#""a note of the owner""#)]],
        refused: &[("ledger-change", F, "the status of the property e-unlink-only-after-restores rises beside another edit")],
        notice: "the formal validator: e-third", ..BASE_F },
    Case { name: "a fresh check at another commit, with bounds that are not the target's",
        falsifier: "PT2: a fresh credit against a base carries bounds of its own",
        base: &[CREDIT], tip: &[MODEL_EDIT],
        head: &[&[Set(F, BOUNDS, r#""three binders""#), Set(F, NOTED, CHECK_TIP), Write(FILED, RECORD_TIP_THREE)]],
        refused: &[("ledger-held", P, "its bounds are not its target's bounds text")], ..BASE_F },
    Case { name: "two ledgers whose rows come to read credited, and nothing else of either changes",
        falsifier: "PT4: a rise in one ledger refuses a rise in another",
        head: &[ROW_CREDITED, &[Set(B, "rows/0/status", CREDITED)]],
        args: &["--base", "origin/main", "--ledger", E, "--ledger", B], read: &[E, B], ..GOOD },
    Case { name: "a base's entry for a file stands in the head's list as a directory of that name",
        falsifier: "PT4: a written entry of the base's list gives way to another form of its name beside a credited row",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/one.md\n")]],
        head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/one.md/\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths lack verification/e/statements/one.md, which")], ..BASE_E },
    Case { name: "a base's entry for a directory stands in the head's list without its slash",
        falsifier: "PT4: a written entry of the base's list gives way to another form of its name beside a credited row",
        base: &[ROW_CREDITED], head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths lack verification/e/statements/, which")], ..BASE_E },
    Case { name: "the head's list keeps one of the base's two paths",
        falsifier: "PT4: the head's list is held to the first path of the base's alone",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/other/\n  - verification/e/statements/\n")]],
        head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/other/\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths lack verification/e/statements/, which")], ..BASE_E },
    Case { name: "the head's list of frozen paths holds a wider entry in a path's place",
        falsifier: "PT4: a frozen directory gives way to the directory above it beside a credited row",
        base: &[ROW_CREDITED], head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths lack verification/e/statements/, which")], ..BASE_E },
    Case { name: "the head holds no project file beside a credited row",
        falsifier: "PT4: a head whose list cannot be read keeps a credited row",
        base: &[ROW_CREDITED], head: &[&[Remove(E_PROJECT)]],
        refused: &[("ledger-project", E, "verification/e/project.yaml: the tree holds no such file"),
            ("ledger-change", E, "the head's frozen_paths lack verification/e/statements/, which")], ..BASE_E },
    Case { name: "the head's list gains a path where the base freezes its own project file",
        falsifier: "PT4: a list that grows passes where the project file is itself frozen",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n  - verification/e/project.yaml\n")]],
        head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n  - verification/e/project.yaml\n  - verification/e/other/\n")]],
        refused: &[("ledger-change", E, "\"verification/e/project.yaml\", under the base's frozen_paths, differs from the base")], ..BASE_E },
    Case { name: "a file that only the project file a credited row's judge names freezes differs",
        falsifier: "PT4: a row reads credited where a file differs that the project file its judge names freezes and the one beside its ledger does not",
        base: &[NAMED_BASE], head: &[NAMED_EDIT],
        refused: &[("ledger-change", E, "\"verification/e/kept/one.md\", under the base's frozen_paths of verification/e/named.yaml, differs from the base, and these rows, whose judges name that project file, read credited: e-unit-one-holds$")], ..BASE_E },
    Case { name: "a file frozen by a named project file differs and its row reads open",
        falsifier: "PT4: a freeze by a named project file that resets its row is refused",
        base: &[NAMED_BASE], head: &[NAMED_EDIT, ROW_OPEN], ..BASE_E },
    Case { name: "a credited row's judge drops the project file it names beside a change of a file that only that project file freezes",
        falsifier: "PT4: a credited row's judge drops the project file it names, whose frozen paths the comparison reads from the head's rows, and a file under them changes while the status stands",
        base: &[NAMED_BASE], head: &[NAMED_EDIT, &[Set(E, JUDGE, J_OWN)]],
        refused: JUDGE_KEPT, ..BASE_E },
    Case { name: "a credited row's judge names another project file beside a change of a file that only the base's named project file freezes",
        falsifier: "PT4: a credited row's judge comes to name a project file with another list, and a file that the base's named project file freezes changes while the status stands",
        base: &[NAMED_BASE], head: &[NAMED_EDIT, &[Set(E, JUDGE, J_NAMED_ELSE)]],
        refused: JUDGE_KEPT, ..BASE_E },
    Case { name: "the head's list of a named project file lacks a path of the base's",
        falsifier: "PT4: a path leaves the list of a project file that a credited row's judge names, and its file changes in the next change",
        base: &[NAMED_BASE], head: &[&[Write(NAMED, "frozen_paths:\n  - verification/e/other/\n")]],
        refused: &[("ledger-change", E, "the head's frozen_paths of verification/e/named.yaml lack verification/e/kept/, which the base's list holds, and these rows, whose judges name that project file, read credited: e-unit-one-holds$")], ..BASE_E },
    Case { name: "a row comes to read credited under a project file that its judge names and the base lacks",
        falsifier: "PT4: a row reads credited over a named project file whose frozen paths no base held",
        base: &[&[Set(E, JUDGE, J_NAMED)]], head: &[&[Write(NAMED, "frozen_paths:\n  - verification/e/kept/\n")], ROW_CREDITED],
        refused: &[("ledger-change", E, "the base's verification/e/named.yaml gives no frozen_paths to compare: the base holds no such file, and these rows, whose judges name that project file, read credited: e-unit-one-holds$")], ..BASE_E },
    Case { name: "a credited row's judge names the project file beside its ledger, and a frozen file differs",
        falsifier: "PT4: the project file beside the ledger is compared a second time for a judge that names it",
        base: &[ROW_CREDITED, &[Set(E, JUDGE, J_PROJECT)]], head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a file differs that the project file beside the ledger and a named one both freeze",
        falsifier: "PT4: a named project file is passed over where the one beside the ledger refuses, or names a credited row whose judge does not name it",
        base: &[NAMED_BASE, &[Write(NAMED, "frozen_paths:\n  - verification/e/statements/one.md\n"), Set(E, "rows/0/status", CREDITED)]],
        head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, differs from the base, and these rows read credited: e-release-keeps-the-record, e-unit-one-holds$"),
            ("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths of verification/e/named.yaml, differs from the base, and these rows, whose judges name that project file, read credited: e-unit-one-holds$")], ..BASE_E },
    Case { name: "a record that a credited sampled row assumes leaves the catalog",
        falsifier: "PT1, PT4: a row reads credited where the catalog no longer holds a record its assumptions name, on which the command row gives no verdict",
        base: &[ASSUMES, ROW_CREDITED], head: &[ASSUMED_REMOVED],
        refused: ASSUMED_GONE, ..BASE_E },
    Case { name: "a row assumes a record of the catalog",
        falsifier: "PT1: a row that assumes a record the catalog holds is refused",
        head: &[ASSUMES], ..ON_E },
    Case { name: "a row assumes a record the catalog lacks",
        falsifier: "PT1: a row passes whose assumptions name a record that is none of the catalog",
        head: &[&[Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record no-such-record"]"#)]],
        refused: &[("ledger-link", ROW, "its assumptions name the record \"no-such-record\", which verification/obligations.json lacks$")], ..ON_E },
    Case { name: "a row that is not sampled assumes a record of the catalog",
        falsifier: "PT1: a row passes that assumes a record under another strength than sampled, on which the command row gives no verdict",
        head: &[&[Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record ledger-one"]"#)]],
        refused: &[("ledger-link", ROW, "its assumptions name a record, which a row of strength sampled alone may$")], ..ON_E },
    Case { name: "a row that is not sampled comes to read credited over a record it assumed at the base",
        falsifier: "PT1, PT4: a status rises alone on a row that assumes a record under another strength than sampled, on which the command row gives no verdict",
        base: &[&[Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record ledger-one"]"#)]], head: &[ROW_CREDITED],
        refused: &[("ledger-link", ROW, "its assumptions name a record, which a row of strength sampled alone may$")], ..BASE_E },
    Case { name: "a row of exact tests that is not sampled assumes a record of the catalog",
        falsifier: "PT1: a row that selects exact tests passes where it assumes a record under another strength than sampled",
        head: &[&[Set(E, JUDGE, J_TESTS), Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record ledger-one"]"#)]],
        refused: &[("ledger-link", ROW, "its assumptions name a record, which a row of strength sampled alone may$")], ..ON_E },
    Case { name: "a sampled row assumes a record by an id that holds the mark that parts a detail's entries",
        falsifier: "PT1: a row passes whose assumed record's id the command row refuses by its form, since a detail would hold it as two entries",
        head: &[&[Set(E, "rows/1/strength", r#""sampled""#), Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record ledger-one; unit::two ... ok"]"#)]],
        refused: &[("ledger-no-link", ROW, "its assumptions name a record by the id \"ledger-one; unit::two ... ok\", which is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :, so the rule reads no record of it$")], ..ON_E },
    Case { name: "a sampled row assumes a record of the catalog by an id that opens with a slash",
        falsifier: "PT1: a row passes whose assumed record's id the command row refuses by its form, since a detail that ends in that id holds an absolute path, which no key holds",
        head: &[&[Set(CATALOG, "records/2/id", r#""/ledger-one""#), Write("verification/control-less.json", "[\n  \"/ledger-one\",\n  \"unit-two\"\n]\n"), Set(E, "rows/1/strength", r#""sampled""#), Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record /ledger-one"]"#)]],
        refused: &[("ledger-no-link", ROW, "its assumptions name a record by the id \"/ledger-one\", which is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :, so the rule reads no record of it$")], ..ON_E },
    Case { name: "a sampled row assumes a record of the catalog by an id with a slash inside it",
        falsifier: "PT1: a row that assumes a record the catalog holds is refused for a slash that opens no id",
        head: &[&[Set(CATALOG, "records/2/id", r#""ledger/one""#), Write("verification/control-less.json", "[\n  \"ledger/one\",\n  \"unit-two\"\n]\n"), Set(E, "rows/1/strength", r#""sampled""#), Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record ledger/one"]"#)]],
        ..ON_E },
    Case { name: "a sampled row assumes a record of the catalog by an id with a rooted part behind a colon",
        falsifier: "PT1: a row passes whose assumed record's id the reader of a detail's absolute paths takes as a place outside the tree: that reader cuts a word at a colon, so the row's credited verdict would be refused at its key",
        head: &[&[Set(CATALOG, "records/2/id", r#""ledger:/one""#), Write("verification/control-less.json", "[\n  \"ledger:/one\",\n  \"unit-two\"\n]\n"), Set(E, "rows/1/strength", r#""sampled""#), Set(E, "rows/1/assumptions", r#"["verification/obligations.json, record ledger:/one"]"#)]],
        refused: &[("ledger-no-link", ROW, "its assumptions name a record by the id \"ledger:/one\", which is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :, so the rule reads no record of it$")], ..ON_E },
    Case { name: "a row's assumptions are a text that names a record",
        falsifier: "an assumed record that the rule cannot read as a link passes",
        head: &[&[Set(E, "rows/1/assumptions", r#""verification/obligations.json, record no-such-record""#)]],
        refused: &[("ledger-no-link", ROW, "its assumptions are no list of texts, so the rule reads no record they name$")], ..ON_E },
    Case { name: "a changed assumed record under a credited row",
        falsifier: "PT4: a credited row passes where a record its assumptions name changed",
        base: &[ASSUMES, ROW_CREDITED], head: &[ASSUMED_EDIT],
        refused: &[("ledger-change", ROW, "the assumed record \"ledger-one\" differs from the base's, where the row reads credited")], ..BASE_E },
    Case { name: "a changed assumed record under a row that reads open again",
        falsifier: "PT4: the reset that passes is refused over an assumed record",
        base: &[ASSUMES, ROW_CREDITED], head: &[ASSUMED_EDIT, ROW_OPEN], ..BASE_E },
    Case { name: "a row comes to read credited beside a change of a record it assumes",
        falsifier: "PT4: a row's first credit passes where a record its assumptions name differs from the base's",
        base: &[ASSUMES], head: &[ASSUMED_EDIT, ROW_CREDITED],
        refused: &[("ledger-change", ROW, "the row comes to read credited, and the assumed record \"ledger-one\" differs from the base's")], ..BASE_E },
    Case { name: "a linked property of another status than held-bounded rises beside another edit",
        falsifier: "PT4: a base status that is no credit counts as one, and a first credit passes beside another edit",
        base: &[&[Set(F, STATUS, r#""undecided""#)]], head: &[CREDIT, &[Set(F, "hypotheses", r#"["h"]"#)]],
        refused: &[("ledger-change", F, "the status of the property e-unlink-only-after-restores rises beside another edit")], ..BASE_F },
    Case { name: "a base's check that names no commit, beside a head's check and a changed item",
        falsifier: "PT4: a check string written again passes as a fresh credit",
        base: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""three binders""#), Set(F, "targets/0/bounds", r#""three binders""#),
            Set(F, NOTED, r#""quint:binder-unlink-only-after-restores-model@{root}x""#), Write(FILED, "{}")]],
        head: &[CREDIT, &[Set(F, "targets/0/bounds", r#""two binders""#)]],
        refused: &[("ledger-change", P, "its target's bounds differs from the base's")], ..BASE_F },
    Case { name: "a property's status rises beside a change of another property's bounds",
        falsifier: "PT4: a member of a property the rule leaves changes beside a rise",
        base: &[&[Set(F, "properties/1", THIRD)]], head: &[CREDIT, &[Set(F, "properties/1/bounds", r#""a bound""#)]],
        refused: &[("ledger-change", F, "the status of the property e-unlink-only-after-restores rises beside another edit")],
        notice: "the formal validator: e-third", ..BASE_F },
    Case { name: "a row's status rises in one ledger beside an edit of another ledger's row",
        falsifier: "PT4: a status rises beside an edit of an entry of another ledger the run reads",
        head: &[ROW_CREDITED, &[Set(B, "rows/0/oracle", r#""a new oracle""#)]],
        args: &["--base", "origin/main", "--ledger", E, "--ledger", B], read: &[E, B],
        refused: &[("ledger-change", B, "the status of the row e-unit-one-holds of verification/e/ledger.json rises beside another edit of this ledger")], ..GOOD },
    Case { name: "a base's ledger holds an entry with no id beside a credited row that the head drops",
        falsifier: "PT4: one malformed entry of the base sheds the credit of every other",
        base: &[ROW_CREDITED, &[Set(E, "rows/2", r#"{"status": "open"}"#)]], head: &[&[Set(E, "rows", ONE_ROW)]],
        refused: &[("ledger-change", ROW, "the head holds no such row")], ..BASE_E },
    Case { name: "a held property's name changes beside a target file past the read limit",
        falsifier: "a file behind a differing item is read, and a large one ends the judgment with no report",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/name", r#""Another""#), Sparse("formal/large.bin", PAST_LIMIT),
            Set(F, "targets/0/paths/2", r#""formal/large.bin""#)]],
        refused: &[("ledger-held", P, "its name at the commit"), ("ledger-change", P, "its name differs from the base's")], ..BASE_F },
    Case { name: "a case of a credited row's record comes to be blocked",
        falsifier: "a credited row stands over a case the lane withholds from credit",
        base: &[&[Set(E, "rows/0/status", CREDITED)]], head: &[&[Set(EXPECTED, BLOCKED, r#""an external gate""#)]],
        refused: &[("ledger-link", QUINT_ROW, "holds a blocked case, which the lane withholds from credit"),
            ("ledger-change", QUINT_ROW, "the block of the case binder-reach-guarded-unlink differs from the base's")], ..BASE_E },
    Case { name: "a complete reset that drops the link",
        falsifier: "PT4: a property that reads unchecked with no check, bounds or record file is held to its old link",
        base: &[CREDIT], head: &[MODEL_EDIT, &[Set(F, REF, UNLINKED), Set(F, STATUS, r#""unchecked""#), Set(F, NOTED, "null"),
            Set(F, BOUNDS, "null"), Remove(FILED)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..BASE_F },
    Case { name: "a changed runner file under a standing held status",
        falsifier: "PT4: the runner's bytes change while it stays present and the status stands",
        base: &[CREDIT], head: &[&[Append(RUNNER, "// a changed runner\n")]],
        refused: &[("ledger-held", P, "the file crates/kestrike-tools/src/quint_check/binder.rs at the commit"),
            ("ledger-change", P, "the file crates/kestrike-tools/src/quint_check/binder.rs differs from the base's")], ..BASE_F },
    Case { name: "a named case's count of states changes while its outcome stands",
        falsifier: "PT4: a member of a named case's entry other than its outcome changes while the status stands",
        base: &[CREDIT], head: &[&[Set(EXPECTED, "cases/binder-unlink-only-after-restores/distinct", "7")]],
        refused: &[("ledger-held", P, "the expected outcome of the case binder-unlink-only-after-restores at the commit"),
            ("ledger-change", P, "the expected outcome of the case binder-unlink-only-after-restores differs from the base's")], ..BASE_F },
    Case { name: "a new check at a commit that lacks the head's change of the model",
        falsifier: "PT4: a check at another commit passes while an item differs at that commit",
        base: &[CREDIT], tip: &[&[Write("notes.md", "a note\n")]],
        head: &[MODEL_EDIT, &[Set(F, NOTED, CHECK_TIP), Write(FILED, RECORD_TIP)]],
        refused: &[("ledger-held", P, "the file quint/binder.qnt at the commit")], ..BASE_F },
    Case { name: "a member inside a credited row's witness changes",
        falsifier: "PT4: a credited row's witness is compared by its presence alone",
        base: &[ROW_CREDITED, &[Set(E, "rows/1/witness", r#"{"expect": "a line", "command": "a command"}"#)]],
        head: &[&[Set(E, "rows/1/witness/expect", r#""another line""#)]],
        refused: &[("ledger-change", ROW, "its witness differs from the base's")], ..BASE_E },
    Case { name: "a member inside a credited row's mutant changes",
        falsifier: "PT4: a credited row's mutant is compared by its presence alone",
        base: &[ROW_CREDITED],
        head: &[&[Set(E, "rows/1/mutant/new", r#""c""#)]],
        refused: &[("ledger-change", ROW, "its mutant differs from the base's")], ..BASE_E },
    Case { name: "the base ref's tip holds the head's change of a record under a credited row",
        falsifier: "PT4: an item is compared with the tip of the base ref, which the head does not reach",
        base: &[ROW_CREDITED], ahead: &[RECORD_EDIT], head: &[RECORD_EDIT],
        refused: &[("ledger-change", ROW, "the obligation record differs from the base's")], ..BASE_E },
    Case { name: "the base ref's tip holds the head's change of a frozen file",
        falsifier: "PT4: the frozen paths are compared with the tip of the base ref",
        base: &[ROW_CREDITED], ahead: &[FROZEN_EDIT], head: &[FROZEN_EDIT],
        refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a merged tree: the credit comes from one parent and the change from the base's",
        falsifier: "PT4: a credit passes on a merged tree whose other parent changed its item",
        side: &[CREDIT], base: &[MODEL_EDIT],
        refused: &[("ledger-held", P, "the file quint/binder.qnt at the commit")], ..BASE_F },
    Case { name: "a ledger the base lacks enters with a credited row",
        falsifier: "PT4: an entry enters credited in a ledger the base lacks",
        base: &[&[Remove(E)]],
        head: &[&[Write(E, r#"{"rows": []}"#), Set(E, "rows/0", ROW_HELD)]],
        refused: &[("ledger-change", ROW, "enters as credited, not open")], ..BASE_E },
    Case { name: "a row the base lacks enters open",
        falsifier: "PT4: every entry the base lacks is refused",
        base: &[&[Set(E, "rows", "[]")]],
        head: &[&[Set(E, "rows/0", ROW_FREE)]], ..BASE_E },
    Case { name: "a property the base lacks enters unchecked",
        falsifier: "PT4: every entry the base lacks is refused",
        base: &[&[Set(F, "properties", "[]")]], head: &[&[Write(F, FORMAL)]], ..BASE_F },
    Case { name: "a property with no link enters under a status of the formal validator's",
        falsifier: "PT4: a property the rule leaves to the formal validator is held to the low status",
        base: &[&[Set(F, "properties", "[]")]],
        head: &[&[Write(F, FORMAL), Set(F, REF, UNLINKED), Set(F, STATUS, r#""proved-model""#)]],
        notice: "the formal validator: e-unlink-only-after-restores", ..BASE_F },
    Case { name: "a fresh credit at a commit that does not hold the change",
        falsifier: "PT4: a credit written again at the old commit passes as a fresh credit",
        base: &[CREDIT], tip: &[MODEL_EDIT, RESET], head: &[CREDIT], refused: MODEL_REFUSED, ..BASE_F },
    Case { name: "a control's expected outcome differs at the commit a check names",
        falsifier: "PT2: a check passes at whose commit a control's expected entry differs",
        head: &[CREDIT, CONTROL_EDIT],
        refused: &[("ledger-held", P, "the expected outcome of the case binder-mutant-release-skips-network at the commit")], ..ON_F },
    Case { name: "the property's name differs at the commit a check names",
        falsifier: "PT2: a check passes at whose commit the property's own member differs",
        head: &[CREDIT, &[Set(F, "properties/0/name", r#""Another""#)]],
        refused: &[("ledger-held", P, "its name at the commit")], ..ON_F },
    Case { name: "a changed expected outcome of a control under a credited row of a Quint record",
        falsifier: "PT4: a credited row passes whose record's control weakens",
        base: &[&[Set(E, "rows/0/status", CREDITED)]], head: &[CONTROL_EDIT],
        refused: &[("ledger-link", QUINT_ROW, "the expected outcome of the case binder-mutant-release-skips-network is not the entry the lane pins for it"),
            ("ledger-change", QUINT_ROW, "the expected outcome of the case binder-mutant-release-skips-network differs")], ..BASE_E },
    Case { name: "another record changes under a credited row",
        falsifier: "the rule's stated limit: a row is held to its own record's items",
        base: &[&[Set(E, "rows/0/status", CREDITED)]], head: &[RECORD_EDIT], ..BASE_E },
    Case { name: "the target's artifact changes under a standing held status",
        falsifier: "PT4: a held property passes whose target stands elsewhere",
        base: &[CREDIT], head: &[&[Set(F, "targets/0/artifact", r#""crates""#)]],
        refused: &[("ledger-link", P, "its target's artifact is not quint"),
            ("ledger-change", P, "its target's artifact differs from the base's")], ..BASE_F },
    Case { name: "the property's target changes to another of the same content under a standing held status",
        falsifier: "PT4: a held property passes on another target",
        base: &[CREDIT], head: &[&[Set(F, "targets/1", OTHER_TARGET), Set(F, "properties/0/target", r#""e-other""#)]],
        refused: &[("ledger-held", P, "its target at the commit"),
            ("ledger-change", P, "its target differs from the base's")], ..BASE_F },
    Case { name: "a held property's own bounds change under a standing held status",
        falsifier: "PT4: a held property's bounds are rewritten with its record file while its check stands",
        base: &[CREDIT], head: &[&[Set(F, BOUNDS, r#""three binders""#), Set(FILED, "bounds", r#""three binders""#)]],
        refused: &[("ledger-held", P, "its bounds are not its target's bounds text"),
            ("ledger-change", P, "its bounds differs from the base's")], ..BASE_F },
    Case { name: "a held property comes to hold a text under a standing held status",
        falsifier: "PT4: a text, which says what a held property's check is about, is written into the property while the status stands",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/text", r#""a text""#)]],
        refused: &[("ledger-held", P, "its text at the commit"),
            ("ledger-change", P, "its text differs from the base's")], ..BASE_F },
    Case { name: "a held property comes to hold a form under a standing held status",
        falsifier: "PT4: a form of its statement is written into a held property while the status stands",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/form", r#""always""#)]],
        refused: &[("ledger-held", P, "its form at the commit"),
            ("ledger-change", P, "its form differs from the base's")], ..BASE_F },
    Case { name: "the kind of a held property's intent changes under a standing held status",
        falsifier: "PT4: the kind of source that a held property's statement rests on is rewritten while the status stands",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/intent/kind", r#""doc""#)]],
        refused: &[("ledger-held", P, "its intent.kind at the commit"),
            ("ledger-change", P, "its intent.kind differs from the base's")], ..BASE_F },
    Case { name: "a held property comes to hold a statement under a standing held status",
        falsifier: "PT4: a statement is written into a held property while the status stands",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/statement", r#""a written statement""#)]],
        refused: &[("ledger-held", P, "its statement at the commit"),
            ("ledger-change", P, "its statement differs from the base's")], ..BASE_F },
    Case { name: "a new check at a commit that lacks the head's change of the property's statement",
        falsifier: "PT2: a check at another commit, which the comparison with the merge base releases, passes while the property's statement differs at that commit",
        base: &[CREDIT], tip: &[&[Write("notes.md", "a note\n")]],
        head: &[&[Set(F, "properties/0/statement", r#""a written statement""#), Set(F, NOTED, CHECK_TIP), Write(FILED, RECORD_TIP)]],
        refused: &[("ledger-held", P, "its statement at the commit")], ..BASE_F },
    Case { name: "a held property comes to hold a text against a reset",
        falsifier: "PT4: the reset that passes is refused for the text the property comes to hold",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/text", r#""a text""#)], RESET], ..BASE_F },
    Case { name: "a held property comes to hold a text against a fresh credit at a commit that holds it",
        falsifier: "PT4: the fresh credit that passes is refused for the text the property comes to hold",
        base: &[CREDIT], tip: &[&[Set(F, "properties/0/text", r#""a text""#)], RESET],
        head: &[CREDIT, &[Set(F, NOTED, CHECK_TIP), Set(FILED, "check", CHECK_TIP)]], ..BASE_F },
    Case { name: "a held property comes to write its statement as null, where the base and the check's commit hold no such member",
        falsifier: "a member that one side lacks and the other writes as null is a changed item, and a ledger that writes the null out loses its credit",
        base: &[CREDIT], head: &[&[Set(F, "properties/0/statement", "null")]], ..BASE_F },
    Case { name: "a credited row's witness changes",
        falsifier: "PT4: a credited row's witness is rewritten while its status stands",
        base: &[ROW_CREDITED], head: &[&[Set(E, "rows/1/witness", r#""another witness""#)]],
        refused: &[("ledger-change", ROW, "its witness differs from the base's")], ..BASE_E },
    Case { name: "a credited row's mutant changes",
        falsifier: "PT4: a credited row's mutant is rewritten while its status stands",
        base: &[ROW_CREDITED], head: &[&[Set(E, "rows/1/mutant", r#"{"path": "quint/binder.qnt", "old": "a", "new": "another line", "expect": "c"}"#)]],
        refused: &[("ledger-change", ROW, "its mutant differs from the base's")], ..BASE_E },
    Case { name: "a credited row's witness changes and the row reads open",
        falsifier: "PT4: the reset that passes is refused",
        base: &[ROW_CREDITED], head: &[ROW_OPEN, &[Set(E, "rows/1/witness", r#""another witness""#)]], ..BASE_E },
    Case { name: "a credited row's statement is rewritten",
        falsifier: "PT4: a credited row's statement is rewritten while its status stands",
        base: &[ROW_CREDITED, &[Set(E, "rows/1/statement/text", r#""a unit holds""#)]],
        head: &[&[Set(E, "rows/1/statement/text", r#""a unit holds, mostly""#)]],
        refused: &[("ledger-change", ROW, "its statement differs from the base's")], ..BASE_E },
    Case { name: "a credited row's bounds are rewritten",
        falsifier: "PT4: a credited row's bounds are rewritten while its status stands",
        base: &[ROW_CREDITED, &[Set(E, "rows/1/bounds", r#"{"units": 4}"#)]],
        head: &[&[Set(E, "rows/1/bounds/units", "1")]],
        refused: &[("ledger-change", ROW, "its bounds differs from the base's")], ..BASE_E },
    Case { name: "a credited row gains a member",
        falsifier: "PT4: a credited row is compared by the members the base's row holds alone",
        base: &[ROW_CREDITED], head: &[&[Set(E, "rows/1/oracle", r#""a new oracle""#)]],
        refused: &[("ledger-change", ROW, "its oracle differs from the base's")], ..BASE_E },
    Case { name: "a credited row's statement is rewritten and the row reads open",
        falsifier: "PT4: the reset that passes is refused",
        base: &[ROW_CREDITED, &[Set(E, "rows/1/statement/text", r#""a unit holds""#)]],
        head: &[ROW_OPEN, &[Set(E, "rows/1/statement/text", r#""a unit holds, mostly""#)]], ..BASE_E },
    Case { name: "a credited row's members stand in another order",
        falsifier: "PT4: a credited row is compared as the text of its file, where the order of its keys counts",
        base: &[ROW_CREDITED, &[Set(E, "rows/1/bounds", r#"{"units": 4, "hosts": 1}"#)]],
        head: &[&[Set(E, "rows/1", ROW_MOVED)]], ..BASE_E },
    Case { name: "a credited row stands beside a row that the head adds and a row that it amends",
        falsifier: "the rule's stated limit: a row is compared by itself, and no sibling's change resets it",
        base: &[ROW_CREDITED],
        head: &[&[Set(E, "rows/0/statement/text", r#""another statement""#), Set(E, "rows/2", ROW_NEW)]], ..BASE_E },
    Case { name: "a row comes to read credited beside a change of its record",
        falsifier: "PT4: a row's first credit changes the record it rests on in the same change",
        head: &[ROW_CREDITED, RECORD_EDIT],
        refused: &[("ledger-change", ROW, "the row comes to read credited, and the obligation record differs from the base's")], ..BASE_E },
    Case { name: "a row comes to read credited beside a change of a named case's expected outcome",
        falsifier: "PT4: a row's first credit changes a named expected entry in the same change",
        head: &[&[Set(E, "rows/0/status", CREDITED)], OUTCOME_EDIT],
        refused: &[("ledger-link", QUINT_ROW, "the expected outcome of the case binder-reach-guarded-unlink is not the entry the lane pins for it"),
            ("ledger-change", QUINT_ROW, "the row comes to read credited, and the expected outcome of the case binder-reach-guarded-unlink differs from the base's")], ..BASE_E },
    Case { name: "a row comes to read credited beside a case of its record that comes to be blocked",
        falsifier: "PT4: a row's first credit stands over a case the same change withholds from credit",
        head: &[&[Set(E, "rows/0/status", CREDITED), Set(EXPECTED, BLOCKED, r#""an external gate""#)]],
        refused: &[("ledger-link", QUINT_ROW, "holds a blocked case, which the lane withholds from credit"),
            ("ledger-change", QUINT_ROW, "the row comes to read credited, and the block of the case binder-reach-guarded-unlink differs from the base's")], ..BASE_E },
    Case { name: "a row comes to read credited beside a change of a record it does not name",
        falsifier: "the rule's stated limit: a rising row is held to its own record's items",
        head: &[&[Set(E, "rows/0/status", CREDITED)], RECORD_EDIT], ..BASE_E },
    Case { name: "two held properties of one commit",
        falsifier: "a commit's side, kept for the next property, judges it by another's items",
        tip: &[&[Set(F, "properties/1", SECOND)]], head: &[CREDIT_BOTH], ..ON_F },
    Case { name: "two held properties of one commit, the second with a changed name",
        falsifier: "a commit's side, kept for the next property, passes it unread",
        tip: &[&[Set(F, "properties/1", SECOND)]], head: &[CREDIT_BOTH, &[Set(F, "properties/1/name", r#""Another""#)]],
        refused: &[("ledger-held", "e-second", "its name at the commit")], ..ON_F },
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
        refused: &[("ledger-held", P, "that names no step or a step of which the runner's listing states no scripted turn, the model's whole step, the model's own init, unreduced inputs and a depth pinned at the bound plus one$")], ..ON_F },
    Case { name: "a held status on a record whose one test is a search behind a scripted prefix",
        falsifier: "PT2: a held status stands on a tlc case that searches the states behind the one prefix its step scripts",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["suffix-handoff-safety"]"#), Set(F, "targets/0/paths/2", r#""quint/suffix.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a held status on a record whose one test names no step",
        falsifier: "a held status is refused over a record whose one test is a tlc case that expects ok with no mutation, no recipe and no step",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["binder-unlink-only-after-restores"]"#)]],
        head: &[CREDIT_TIP], ..ON_F },
    Case { name: "a held status on a record whose one test runs the model's whole step under a wrapper that scripts no turn",
        falsifier: "a held status is refused over a record whose one test the runner lists under a step of no scripted turn, the model's whole step, the model's own init, unreduced inputs and a pinned depth",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["loss-safety-init"]"#), Set(F, "targets/0/paths/2", r#""quint/loss.qnt""#)]],
        head: &[CREDIT_TIP], ..ON_F },
    Case { name: "a held status on a record whose one test names a projection's own step, with no prefix and no reduction",
        falsifier: "a held status is refused over a record whose one test names the whole step of an unreduced projection, which the runner lists with no scripted turn",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["join-prefix-saturation-safety"]"#), Set(F, "targets/0/paths/2", r#""quint/joins.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/prefix.qnt""#), Set(F, "targets/0/paths/4", r#""quint/saturation.qnt""#)]],
        head: &[CREDIT_TIP], ..ON_F },
    Case { name: "a held status on a projection's own step, checked at a commit whose generator declared no depth for the case",
        falsifier: "PT2: a check made at a commit whose runner declared the case with no depth is credited by the depth the head's runner declares, where no path of the target names the generator",
        tip: &[JOIN_PINNED, &[Cut(PROJECTION, DEPTH)]],
        head: &[CREDIT_TIP, &[Copied(PROJECTION)]],
        refused: &[("ledger-held", P, "the file crates/kestrike-tools/src/quint_check/projection.rs, which states what the Quint runner declares of the step of the case \"join-prefix-saturation-safety\", at the commit")], ..ON_F },
    Case { name: "a held status on a projection's own step, with each file that states the case's step unchanged since the check's commit",
        falsifier: "a held status is refused over a stepped test whose generator the check's commit and the tree hold alike, on a target that names another file of the runner",
        tip: &[JOIN_PINNED],
        head: &[CREDIT_TIP], ..ON_F },
    Case { name: "a held status on a projection's own step, in a checkout that lacks the file that writes the listing's statement of a step",
        falsifier: "PT2: a file that states the step of a held property's test and that neither the check's commit nor the tree holds compares as unchanged",
        tip: &[JOIN_PINNED, &[Remove(STEPPED)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "the file crates/kestrike-tools/src/quint_check/stepped.rs, which states what the Quint runner declares of the step of the case \"join-prefix-saturation-safety\", is no file")], ..ON_F },
    Case { name: "a held status on a test that names no step, beside a stepped test whose generator changed since the check's commit",
        falsifier: "a held status that a test with no step earns is refused for a change of the generator of a stepped test beside it",
        tip: &[JOIN_PINNED, &[Set(CATALOG, "records/4/tests", r#"["binder-unlink-only-after-restores", "join-prefix-saturation-safety"]"#), Cut(PROJECTION, DEPTH)]],
        head: &[CREDIT_TIP, &[Copied(PROJECTION)]], ..ON_F },
    Case { name: "a held status on a record whose one test is a search behind a wrapper that scripts five turns",
        falsifier: "PT2: a held status stands on a tlc case whose step the runner lists with a script of turns ahead of the model's step",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["loss-safety-opened"]"#), Set(F, "targets/0/paths/2", r#""quint/loss.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a held status on a record whose tests search a narrower action from a start of their own, behind no turn and behind a script",
        falsifier: "PT2: a held status stands on a tlc case that searches a narrower action from a start its own text defines, with or without a scripted prefix",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["tenure-reclaim-serving-h3", "tenure-reclaim-takenOver-h3", "tenure-reclaim-ended-h3", "tenure-reclaim-paused-h3"]"#),
            Set(F, "targets/0/paths/2", r#""quint/tenure.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a held status on a record whose one test is a projection over a reduced source, behind a script of eight turns",
        falsifier: "PT2: a held status stands on a tlc case with no mutation whose runner rewrites a constant of a source model and scripts a prefix",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["join-capture-suffix-safety"]"#), Set(F, "targets/0/paths/2", r#""quint/joins.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/capture.qnt""#), Set(F, "targets/0/paths/4", r#""quint/suffix.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a held status on a record whose one test runs a narrower action of the model to no pinned depth",
        falsifier: "PT2: a held status stands on a tlc case under an action narrower than the model's step, whose depth no declaration pins",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["detect-declared-progress"]"#), Set(F, "targets/0/paths/2", r#""quint/detect.qnt""#),
            Set(EXPECTED, "blocked", "{}")]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a held status on a record whose one test names a step of which the runner states nothing",
        falsifier: "PT2: a held status stands on a tlc case whose step is a relation of the model at a site that states nothing of it",
        tip: &[&[Set(CATALOG, "records/4/tests", r#"["tenure-takeover-NoEpochReuse"]"#), Set(F, "targets/0/paths/2", r#""quint/tenure.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "names no test that the Quint runner lists as an exhaustive check that passes")], ..ON_F },
    Case { name: "a record whose tests hold a name that is no text of the language",
        falsifier: "PT2: one test name with a lone surrogate empties the list of tests, and the record's other cases pass",
        head: &[&[Set(CATALOG, "records/4/tests/3", r#""binder-safety\ud800""#)]],
        refused: &[("nonexistent-test", RECORD, ""),
            ("ledger-link", P, r#"its record names the case "binder-safety\\ud800", which is no text of the language, so the Quint runner lists none under it"#)], ..ON_F },
    Case { name: "a record with a control whose test is a name that is no text of the language",
        falsifier: "PT2: a control's test with a lone surrogate is dropped, and the record's other cases pass",
        head: &[&[Set(CATALOG, "records/4/controls/0/test", r#""binder-mutant\ud800""#)]],
        refused: &[("nonexistent-test", RECORD, ""),
            ("ledger-link", P, r#"its record names the case "binder-mutant\\ud800", which is no text of the language"#)], ..ON_F },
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
    Case { name: "a named ledger the head deletes, whose base holds a row with no id beside a credited row",
        falsifier: "PT3: a deleted ledger whose base holds an entry the head's reader would refuse passes as a path that names none",
        base: &[ROW_CREDITED, &[Set(E, "rows/2", r#"{"status": "open"}"#)]], head: &[&[Remove(E)]], read: &[],
        refused: &[("ledger-deleted", E, "the base holds this ledger")], ..BASE_E },
    Case { name: "a listed ledger the head deletes, whose base holds a row with no id beside a credited row",
        falsifier: "PT3: a deleted ledger whose base holds an entry the head's reader would refuse is refused as a listed path that is missing",
        base: &[ROW_CREDITED, &[Write(LIST, "verification/e/ledger.json\n"), Set(E, "rows/2", r#"{"status": "open"}"#)]],
        head: &[&[Remove(E)]], args: BASE,
        refused: &[("ledger-deleted", E, "the base holds this ledger")], ..GOOD },
    Case { name: "a base that holds a row's id twice, open then credited, beside a head that keeps the credited row",
        falsifier: "PT4: the first of two base rows of one id decides whether a status rises, so a repair is refused by the order of the base's rows",
        base: &[&[Set(E, "rows/2", ROW_HELD)]], head: &[&[Set(E, "rows", ROWS_HELD)]], ..BASE_E },
    Case { name: "a base that holds a row's id twice, credited then open, beside a head that keeps the credited row",
        falsifier: "PT4: the first of two base rows of one id decides whether a status rises, so a repair is refused by the order of the base's rows",
        base: &[ROW_CREDITED, &[Set(E, "rows/2", ROW_FREE)]], head: &[&[Set(E, "rows", ROWS_HELD)]], ..BASE_E },
    Case { name: "a base that holds a target's id twice, the held property's own first, beside a head that keeps that one",
        falsifier: "PT4: the first of two base targets of one id supplies a held property's compared items",
        base: &[CREDIT, &[Set(F, "targets/1", TARGET_TWICE)]], head: &[&[Set(F, "targets", TARGETS_ONE)]],
        refused: &[("ledger-change", P, "its target's artifact differs from the base's")], ..BASE_F },
    Case { name: "a base that holds a target's id twice, the held property's own second, beside a head that keeps that one",
        falsifier: "PT4: the first of two base targets of one id supplies a held property's compared items",
        base: &[CREDIT, &[Set(F, "targets/1", TARGET_OWN), Set(F, "targets/0", TARGET_TWICE)]], head: &[&[Set(F, "targets", TARGETS_ONE)]],
        refused: &[("ledger-change", P, "its target's artifact differs from the base's")], ..BASE_F },
    Case { name: "a base row that reads credited under an empty id, beside a head without it",
        falsifier: "a base's credited entry under an id that no head's ledger can hold is demanded of every head",
        base: &[&[Set(E, "rows/2", r#"{"id": "", "status": "credited", "judge": "a judge"}"#)]],
        head: &[&[Set(E, "rows", ROWS_FREE)]], ..BASE_E },
    Case { name: "a base row that reads credited under an id with a line feed, beside a head without it",
        falsifier: "a base's credited entry under an id with a control character, which no head's ledger can hold, is demanded of every head",
        base: &[&[Set(E, "rows/2", LINE_FED)]], head: &[&[Set(E, "rows", ROWS_FREE)]], ..BASE_E },
    Case { name: LINE_FED_SIBLING,
        falsifier: "a base entry whose id holds a line feed sheds the credit of its valid sibling, or stands in a refusal as it is written",
        base: &[ROW_CREDITED, &[Set(E, "rows/2", LINE_FED)]], head: &[&[Set(E, "rows", ONE_ROW)]],
        refused: &[("ledger-change", ROW, "the head holds no such row")], ..BASE_E },
    Case { name: "a row comes to read credited over a record with a case that is blocked at the base and at the head",
        falsifier: "PT4: a row's first credit stands over a case the lane withholds, since the block is the same on both sides",
        base: &[&[Set(EXPECTED, BLOCKED, r#""an external gate""#)]], head: &[&[Set(E, "rows/0/status", CREDITED)]],
        refused: &[("ledger-link", QUINT_ROW, "its record binder-unlink-only-after-restores-model holds a blocked case")], ..BASE_E },
    Case { name: "a row reads credited at the base and at the head over a record with a case that is blocked on both",
        falsifier: "PT4: a credited row stands over a case the lane withholds, since the block is the same on both sides",
        base: &[&[Set(E, "rows/0/status", CREDITED), Set(EXPECTED, BLOCKED, r#""an external gate""#)]],
        refused: &[("ledger-link", QUINT_ROW, "holds a blocked case, which the lane withholds from credit")], ..BASE_E },
    Case { name: "a row comes to read credited over a record whose control's test is blocked on both sides",
        falsifier: "PT4: a block of a control's test, which the lane withholds its record for, stands under a row's credit",
        base: &[&[Set(EXPECTED, "blocked/binder-mutant-release-skips-network", r#""an external gate""#)]],
        head: &[&[Set(E, "rows/0/status", CREDITED)]],
        refused: &[("ledger-link", QUINT_ROW, "holds a blocked case")], ..BASE_E },
    Case { name: "an open row over a record with a blocked case",
        falsifier: "a blocked case refuses a row that claims no credit",
        head: &[&[Set(EXPECTED, BLOCKED, r#""an external gate""#)]], ..ON_E },
    Case { name: "a base's check of 40 digits that name no commit, beside a head's check at a commit that holds a changed item",
        falsifier: "PT4: a base's check that names no commit of the repository releases the comparison as an earlier credit would",
        base: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""two binders""#), Set(F, NOTED, UNREACHED), Write(FILED, "{}")]],
        tip: &[&[Set(F, "properties/0/name", r#""Another""#)]], head: &[&[Set(F, NOTED, CHECK_TIP), Write(FILED, RECORD_TIP)]],
        refused: &[("ledger-change", P, "its name differs from the base's")], ..BASE_F },
    Case { name: "a file of the name that a frozen entry for a directory holds without its slash",
        falsifier: "PT4: an entry for a directory counts a file of the directory's own name, which is no file under it",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n  - verification/e/others/\n")]],
        head: &[&[Write("verification/e/others", "a file\n")]], ..BASE_E },
    Case { name: "a file of the name that a frozen entry holds with no slash",
        falsifier: "PT4: a row reads credited where a frozen file that Git does not track comes to stand",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n  - verification/e/others\n")]],
        head: &[&[Write("verification/e/others", "a file\n")]],
        refused: &[("ledger-change", E, "\"verification/e/others\", under the base's frozen_paths, is a file Git does not track")], ..BASE_E },
    Case { name: "a tracked file of a directory entry's own name changes beside a file under a second entry",
        falsifier: "PT4: a tracked file at the bare name of an entry for a directory counts as a file under it, and its change is the one the refusal names",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, TWO_ENTRIES), Write(STEM, "a file\n")]],
        head: &[&[Append(STEM, "changed\n")], FROZEN_EDIT],
        refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a tracked link of a directory entry's own name changes beside a file under a second entry",
        falsifier: "PT4: a link at the bare name of an entry for a directory counts as a file under it, and its change is the one the refusal names",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, TWO_ENTRIES), Link(STEM, "statements/one.md")]],
        head: &[&[Link(STEM, "ledger.json")], FROZEN_EDIT],
        refused: &[("ledger-change", E, FROZEN)], ..BASE_E },
    Case { name: "a marked file of a directory entry's own name beside a marked file under a second entry",
        falsifier: "PT4: an entry the index marks at the bare name of an entry for a directory counts as a file under it, and is the one the refusal names",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, TWO_ENTRIES), Write(STEM, "a file\n")]],
        index: &[&["update-index", "--assume-unchanged", STEM, E_FROZEN]],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, stands in the index as unchanged, skipped or unmerged")], ..BASE_E },
    Case { name: "a marked file of a directory entry's own name holds other bytes than the base's",
        falsifier: "a file at the bare name of an entry for a directory is held to the base's bytes as a file under it, where the index's mark keeps Git's comparison from it",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, TWO_ENTRIES), Write(STEM, "a file\n")]],
        index: &[&["update-index", "--assume-unchanged", STEM]], head: &[&[Append(STEM, "changed\n")]], ..BASE_E },
    Case { name: "a marked link of a directory entry's own name names another target than the base's",
        falsifier: "a link at the bare name of an entry for a directory is held to the base's target as a link under it, where the index's mark keeps Git's comparison from it",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, TWO_ENTRIES), Link(STEM, "statements/one.md")]],
        index: &[&["update-index", "--assume-unchanged", STEM]], head: &[&[Link(STEM, "ledger.json")]], ..BASE_E },
    Case { name: "a file Git does not track whose name differs from a frozen file's by the case of its letters, in a repository that folds case",
        falsifier: "PT4: a setting that folds the case of names hides a new file of a frozen directory from Git's listing",
        base: &[ROW_CREDITED], index: &[&["config", "core.ignoreCase", "true"]],
        head: &[&[Write("verification/e/statements/ONE.md", "another\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/ONE.md\", under the base's frozen_paths, is a file Git does not track")], ..BASE_E },
    Case { name: "a submodule's entry comes to stand under a frozen directory, where the configuration leaves submodules out of a comparison",
        falsifier: "PT4: a setting hides a submodule's entry under a frozen path from Git's comparison, and the files under it are listed nowhere",
        base: &[ROW_CREDITED],
        index: &[&["config", "diff.ignoreSubmodules", "all"],
            &["update-index", "--add", "--cacheinfo", "160000,0123456789012345678901234567890123456789,verification/e/statements/sub"]],
        head: &[&[Write("verification/e/statements/sub/inner.md", "inner\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/sub\", under the base's frozen_paths, differs from the base")], ..BASE_E },
    Case { name: "a frozen file rewritten with other line endings, in a repository that converts them",
        falsifier: "PT4: a conversion of the checkout hides a frozen file's changed bytes from Git's comparison, and the row stays credited",
        base: &[ROW_CREDITED], index: &[&["config", "core.autocrlf", "true"]], head: &[&[Write(E_FROZEN, "the statement\r\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, is not held with the bytes and the execute bit of the base's entry")], ..BASE_E },
    Case { name: "a frozen file with the base's bytes, in a repository that converts line endings",
        falsifier: "the comparison of bytes refuses a frozen file that stands as the base holds it",
        base: &[ROW_CREDITED], index: &[&["config", "core.autocrlf", "true"]], ..BASE_E },
    Case { name: "a frozen file rewritten behind a clean filter that gives Git the base's bytes",
        falsifier: "PT4: a clean filter hides a frozen file's changed bytes from Git's comparison, and the row stays credited",
        base: &[ROW_CREDITED, &[Write(".gitattributes", "verification/e/statements/*.md filter=kept\n")]],
        index: &[&["config", "filter.kept.clean", "printf 'the statement\\n'"]], head: &[&[Write(E_FROZEN, "another statement\n")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths, is not held with the bytes and the execute bit of the base's entry")], ..BASE_E },
    Case { name: "a frozen file with the base's bytes behind a clean filter",
        falsifier: "the comparison of bytes refuses a frozen file that stands as the base holds it",
        base: &[ROW_CREDITED, &[Write(".gitattributes", "verification/e/statements/*.md filter=kept\n")]],
        index: &[&["config", "filter.kept.clean", "printf 'the statement\\n'"]], ..BASE_E },
    Case { name: "a link in a frozen file's place",
        falsifier: "PT4: a row reads credited where a link stands in a frozen file's place",
        base: &[ROW_CREDITED], head: &[&[Link(E_FROZEN, "two.md")]],
        refused: &[("ledger-change", E, "\"verification/e/statements/one.md\", under the base's frozen_paths")], ..BASE_E },
    Case { name: "a held status on a record with a projection, beside a change of one of the two models the projection joins",
        falsifier: "PT2: a model that a projection's case reads changes under a held status, and no path of the target shows it",
        tip: &[&[Set(CATALOG, "records/4/tests/3", r#""join-capture-suffix-safety""#), Set(F, "targets/0/paths/2", r#""quint/joins.qnt""#),
            Set(F, "targets/0/paths/3", r#""quint/capture.qnt""#), Set(F, "targets/0/paths/4", r#""quint/suffix.qnt""#)]],
        head: &[&[Set(F, STATUS, HELD), Set(F, BOUNDS, r#""two binders""#), Set(F, NOTED, CHECK_TIP), Write(FILED, RECORD_TIP),
            Append("quint/suffix.qnt", "// a changed model\n")]],
        refused: &[("ledger-held", P, "the file quint/suffix.qnt at the commit")], ..ON_F },
    Case { name: "a held status over a case whose expected outcome is another than the runner's, at the check's commit and in the tree",
        falsifier: "PT4: an entry of the expected-outcome file that the lane could not hold compares equal on both sides and holds a credit",
        tip: &[OUTCOME_EDIT], head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "the expected outcome of the case binder-reach-guarded-unlink is not the entry the lane pins for it")], ..ON_F },
    Case { name: "a held status over an exhaustive case whose expected outcome pins no count of states, at the check's commit and in the tree",
        falsifier: "PT4: an entry with no count of states for a case the lane counts holds a credit",
        tip: &[&[Set(EXPECTED, "cases/binder-unlink-only-after-restores", r#"{"outcome": "ok UnlinkOnlyAfterRestores"}"#)]], head: &[CREDIT_TIP],
        refused: &[("ledger-held", P, "the expected outcome of the case binder-unlink-only-after-restores is not the entry the lane pins for it: the outcome \"ok UnlinkOnlyAfterRestores\" with a positive count of states")], ..ON_F },
    Case { name: "a row credited on both sides over a case whose expected outcome is another than the runner's on both",
        falsifier: "PT4: a credited row stands over an entry of the expected-outcome file that the lane could not hold",
        base: &[&[Set(E, "rows/0/status", CREDITED)], OUTCOME_EDIT],
        refused: &[("ledger-link", QUINT_ROW, "the expected outcome of the case binder-reach-guarded-unlink is not the entry the lane pins for it")], ..BASE_E },
    Case { name: "a base ledger of the other kind that holds a credited id twice, with a line feed in it",
        falsifier: "a refusal names a base's standing id once for each time the base holds it, and prints a line of the id's own",
        base: &[&[Set(E, "rows/2", r#"{"id": "x\ny", "status": "credited", "judge": "a judge"}"#),
            Set(E, "rows/3", r#"{"id": "x\ny", "status": "credited", "judge": "a judge"}"#)]],
        head: &[&[Write(E, r#"{"targets": [], "properties": []}"#)]],
        refused: &[("ledger-change", E, r#"none of its entries that stand under a credit: "x\ny"$"#)], ..BASE_E },
    Case { name: "a check at a commit whose ledger holds a property with no id beside the held one",
        falsifier: "PT2: an unrelated entry with no id at the commit a check names makes the held property read as absent there",
        tip: &[&[Set(F, "properties/1", r#"{"status": "unchecked"}"#)]],
        head: &[&[Set(F, "properties", HELD_ALONE), Write(FILED, RECORD_TIP)]], ..ON_F },
    Case { name: "a credited row over a record that names a case the lane declares and the Quint runner does not list",
        falsifier: "PT1: a row reads credited over a case the Quint runner does not list, for which the lane pins no outcome",
        head: &[&[Set(E, "rows/0/status", CREDITED)], UNLISTED_CASE],
        refused: &[("ledger-link", QUINT_ROW, UNLISTED)], ..ON_E },
    Case { name: "a row that comes to read credited, alone, over a case the base declares and the Quint runner does not list",
        falsifier: "PT4: a case enters a record beside an open row, and the next change credits the row over it with nothing else changed",
        base: &[UNLISTED_CASE], head: &[&[Set(E, "rows/0/status", CREDITED)]],
        refused: &[("ledger-link", QUINT_ROW, UNLISTED)], ..BASE_E },
    Case { name: "an open row over a record that names a case the lane declares and the Quint runner does not list",
        falsifier: "a row under no credit is refused for a case of its record that the Quint runner does not list",
        head: &[UNLISTED_CASE], ..ON_E },
    Case { name: "a list that comes to name a ledger whose file the base holds with a credited row",
        falsifier: "PT4: a ledger lands outside the list with a credited row, a later change lists it, and the credit stands as one the base holds",
        base: &[ROW_CREDITED], head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-change", ROW, "the base's list does not name this ledger, so the row enters with it, and it enters as credited, not open$")], ..GOOD },
    Case { name: "a list that comes to name a formal ledger whose file the base holds with a held property",
        falsifier: "PT4: a formal ledger lands outside the list with a held property, a later change lists it, and the status stands as one the base holds",
        base: &[CREDIT], head: &[&[Write(LIST, "formal/ledger.json\n")]], args: BASE, read: &[F],
        refused: &[("ledger-change", P, "the base's list does not name this ledger, so the property enters with it, and it enters as held-bounded, not unchecked$")], ..GOOD },
    Case { name: "a list that comes to name a ledger whose file the base holds with open rows",
        falsifier: "a ledger that stood outside the list is refused when a change lists it, whatever its rows read",
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E], ..GOOD },
    Case { name: "a list of the base that names a ledger with a credited row, which the head keeps",
        falsifier: "a credit that stands in a ledger the base's list names is refused as one that enters",
        base: &[ROW_CREDITED, &[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E], ..GOOD },
    Case { name: "a ledger the command names, whose file the base holds with a credited row and whose path no list names",
        falsifier: "a run that names its ledgers holds a ledger outside the list to no file of the base, and refuses its standing credit as one that enters",
        base: &[ROW_CREDITED], ..BASE_E },
    Case { name: "a ledger and its line of the list enter in one change, over a base with no file at the path, with a credited row",
        falsifier: "PT4: a ledger enters the list with the change that writes its file, and its row enters credited",
        base: &[&[Remove(E)]],
        head: &[&[Write(E, r#"{"rows": []}"#), Set(E, "rows/0", ROW_HELD),
            Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-change", ROW, "the base's list does not name this ledger, so the row enters with it, and it enters as credited, not open$")], ..GOOD },
    Case { name: "a ledger and its line of the list enter in one change, over a base with no file at the path, with open rows",
        falsifier: "a ledger that enters the list with the change that writes its file is refused, whatever its rows read",
        base: &[&[Remove(E)]],
        head: &[&[Write(E, r#"{"rows": []}"#), Set(E, "rows/0", ROW_FREE),
            Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E], ..GOOD },
    Case { name: "a list that names another ledger at the base comes to name a ledger whose file the base holds with a credited row",
        falsifier: "PT4: a base's list that names another ledger stands for the ledger that enters, and its credit stands as one the base holds",
        base: &[ROW_CREDITED, &[Write(LIST, "verification/b/ledger.json\n")]],
        head: &[&[Write(LIST, "verification/b/ledger.json\nverification/e/ledger.json\n")]], args: BASE, read: &[B, E],
        refused: &[("ledger-change", ROW, "the base's list does not name this ledger, so the row enters with it, and it enters as credited, not open$")], ..GOOD },
    Case { name: "a list that is empty at the base comes to name a ledger whose file the base holds with a credited row",
        falsifier: "PT4: a base's list that names no ledger stands for the ledger that enters, and its credit stands as one the base holds",
        base: &[ROW_CREDITED, &[Write(LIST, "")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-change", ROW, "the base's list does not name this ledger, so the row enters with it, and it enters as credited, not open$")], ..GOOD },
    Case { name: "a list that comes to name a ledger with open rows, beside a status that rises in another listed ledger",
        falsifier: "PT4: a ledger enters the list in the change that raises a status of another listed ledger, and counts as no edit of that change",
        base: &[&[Write(LIST, "verification/e/ledger.json\n")]],
        head: &[ROW_CREDITED, &[Write(LIST, "verification/e/ledger.json\nverification/b/ledger.json\n")]], args: BASE, read: &[E, B],
        refused: &[("ledger-change", B, "the status of the row e-unit-one-holds of verification/e/ledger.json rises beside another edit of this ledger")], ..GOOD },
    Case { name: "a base's list with no final line feed, which the head only repairs, over a ledger whose file the base holds with a credited row",
        falsifier: "PT4: a base's list that no run reads, since its last line ends with no line feed, stands for the ledger its line names, and the head that adds the line feed keeps the credit as one the base holds",
        base: &[ROW_CREDITED, &[Write(LIST, "verification/e/ledger.json")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E],
        refused: &[("ledger-change", ROW, "the base's list does not name this ledger, so the row enters with it, and it enters as credited, not open$")], ..GOOD },
    Case { name: "a base's list with a line that is no path, which the head only repairs, over a formal ledger whose file the base holds with a held property",
        falsifier: "PT4: a base's list that no run reads, since one of its lines is no path, stands for the formal ledger another line names, and the head that drops the line keeps the held status as one the base holds",
        base: &[CREDIT, &[Write(LIST, "formal/ledger.json\nno path \n")]],
        head: &[&[Write(LIST, "formal/ledger.json\n")]], args: BASE, read: &[F],
        refused: &[("ledger-change", P, "the base's list does not name this ledger, so the property enters with it, and it enters as held-bounded, not unchecked$")], ..GOOD },
    Case { name: "a base's list with no final line feed, which the head only repairs, over a ledger whose file the base holds with open rows",
        falsifier: "a ledger that a base's malformed list names is refused when the head repairs the list, whatever its rows read",
        base: &[&[Write(LIST, "verification/e/ledger.json")]],
        head: &[&[Write(LIST, "verification/e/ledger.json\n")]], args: BASE, read: &[E], ..GOOD },
    Case { name: "a frozen file that stands as the base holds it, beside a credited row, in a repository that names its objects by SHA-256",
        falsifier: "a frozen file is held to its entry's id as a digest of 40 digits alone, so a credit in a repository of longer ids is refused over a file nobody changed",
        long: true, base: &[ROW_CREDITED], ..BASE_E },
    Case { name: "a check at a commit whose blocked mapping the lane refuses, beside a head that repairs the mapping",
        falsifier: "PT2: a blocked mapping that is no object at the commit a check names reads as no block there, equals the head's repaired mapping, and the held status stands over a commit whose mapping the lane refuses",
        tip: &[&[Set(EXPECTED, "blocked", "[]")]],
        head: &[CREDIT_TIP, &[Set(EXPECTED, "blocked", "{}")]],
        refused: &[("ledger-held", P, "the block of the case binder-unlink-only-after-restores at the commit")], ..ON_F },
    Case { name: "a held property over a base whose blocked mapping the lane refuses, beside a head that repairs the mapping",
        falsifier: "PT4: a blocked mapping that is no object at the merge base reads as no block there, equals the head's repaired mapping, and the held status stands as one whose items the base holds",
        base: &[CREDIT, &[Set(EXPECTED, "blocked", "[]")]],
        head: &[&[Set(EXPECTED, "blocked", "{}")]],
        refused: &[("ledger-change", P, "the block of the case binder-unlink-only-after-restores differs from the base's")], ..BASE_F },
    Case { name: "a credited row whose member is renamed from a name with an unpaired surrogate to the six characters of its escape",
        falsifier: "PT4: two member names that a refusal shows alike are one compared item, and the head keeps a credit over the renamed member",
        base: &[&[Set(E, "rows/1", ROW_LONE)]], head: &[&[Set(E, "rows/1", ROW_ESCAPED)]],
        refused: &[("ledger-change", ROW, r"its z\ud800 differs from the base's, where the row reads credited")], ..BASE_E },
    Case { name: "a project file with a second list under a double-quoted key whose escape spells the list's key",
        falsifier: "a second frozen_paths key under an escaped spelling passes the guard on a second key, and the rule compares the list one reader gives where the other reads another",
        head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n\"frozen\\x5fpaths\":\n  - verification/e/others/\n")]],
        refused: &[("ledger-project", E, "holds a double-quoted key with a backslash")], ..ON_E },
    Case { name: "a target that omits the model of its record's family, which the tree lacks",
        falsifier: "PT2: the runner is started for the inputs of a record's cases over a family model that the target omits and the tree lacks, and the run ends as a crash where the rule names the model",
        head: &[&[Set(F, "targets/0/paths", PATHS_BOARD), Remove(MODEL)]],
        refused: &[("ledger-link", P, "its target's paths hold no quint/binder.qnt, a model that a case of its record reads$")], ..ON_F },
    Case { name: "a target that omits the model of its record's family, which the tree holds as a link to nothing",
        falsifier: "PT2: the runner is started for the inputs of a record's cases over a family model that the target omits and the tree holds as a link, and reads through the link or ends the run as a crash",
        head: &[&[Set(F, "targets/0/paths", PATHS_BOARD), Link(MODEL, "no-such-model.qnt")]],
        refused: &[("ledger-link", P, "its target's paths hold no quint/binder.qnt, a model that a case of its record reads$")], ..ON_F },
    Case { name: "a record with a case of two joined models, one of which the target omits and the tree lacks",
        falsifier: "PT2: a model that only the runner's listing of a case's inputs names is absent, and the run ends as a crash where the rule refuses the link by the runner's own sentence",
        head: &[JOINED, &[Remove("quint/capture.qnt")]],
        refused: &[("ledger-link", P, "the Quint runner refuses to list the inputs of the cases its record names: ")], ..ON_F },
    Case { name: "a record with a case of two joined models, one of which the target omits and the tree holds as a link",
        falsifier: "PT2: a model that only the runner's listing of a case's inputs names is a link, and the runner reads through it to name the case's inputs",
        head: &[JOINED, &[Link("quint/capture.qnt", "suffix.qnt")]],
        refused: &[("ledger-link", P, r#"the models' directory holds "quint/capture.qnt", which is no regular file of the tree, so the Quint runner, which reads a case's models by their paths, is asked for no case's inputs$"#)], ..ON_F },
    Case { name: "a project file with a second list under a tagged key",
        falsifier: "a second frozen_paths key behind a tag is no key to the guard on a second key, and the rule compares the list one reader gives where the other reads another",
        head: &[&[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n!!str frozen_paths:\n  - verification/e/others/\n")]],
        refused: &[("ledger-project", E, "is no plain key with its colon directly behind it")], ..ON_E },
    Case { name: "a file changes whose name an item of the frozen paths writes as a word that a YAML reader takes for a Boolean",
        falsifier: "PT4: a reader that leaves out an item it takes for no plain text drops the file of that name from the frozen paths, and the file changes beside a credited row",
        base: &[ROW_CREDITED, &[Write(E_PROJECT, "frozen_paths:\n  - verification/e/statements/\n  - true\n"), Write("true", "a frozen file\n")]],
        head: &[&[Append("true", "changed\n")]],
        refused: &[("ledger-change", E, "\"true\", under the base's frozen_paths, differs from the base, and these rows read credited: e-unit-one-holds")], ..BASE_E },
    Case { name: "a credited row's judge names a project file whose list reads empty in a flow form, with no base",
        falsifier: "a head judged alone passes a credited row whose judge names a project file with no list the rule reads, on which the command row gives no verdict",
        head: &[&[Write(NAMED, "frozen_paths: []\n"), Set(E, JUDGE, J_NAMED)], ROW_CREDITED],
        refused: &[("ledger-project", E, "verification/e/named.yaml: its line \"frozen_paths: []\" holds text behind the key or spells it otherwise, which the list's two readers read differently$")], ..ON_E },
    Case { name: "two credited rows' judges name one project file whose list the rule cannot read, with no base",
        falsifier: "a head judged alone passes a named project file with no list the rule reads, or refuses it once for each credited row that names it",
        head: &[&[Write(NAMED, "frozen_paths:\n"), Set(E, JUDGE, J_NAMED), Set(E, "rows/2", ROW_NAMED_TOO)], ROW_CREDITED],
        refused: &[("ledger-project", E, "verification/e/named.yaml: its list frozen_paths reads empty or holds over 512 items$")], ..ON_E },
    Case { name: "a credited row's judge names a project file with a list both readers give alike, with no base",
        falsifier: "a head judged alone refuses a credited row over a named project file whose list the rule reads",
        head: &[&[Write(NAMED, "frozen_paths:\n  - verification/e/kept/\n"), Set(E, JUDGE, J_NAMED)], ROW_CREDITED], ..ON_E },
    Case { name: "an open row's judge names a project file whose list reads empty in a flow form, with no base",
        falsifier: "a head judged alone passes an open row whose judge names a project file with no list the rule reads, on which the command row gives no verdict in any mode",
        head: &[FLOW_LIST, &[Set(E, JUDGE, J_NAMED)]],
        refused: FLOW_REFUSED, ..ON_E },
    Case { name: "an open row's judge names a project file whose list reads empty in a flow form, against a base",
        falsifier: "a head judged against a base passes an open row whose judge names a project file with no list the rule reads, on which the command row gives no verdict in any mode",
        head: &[FLOW_LIST, &[Set(E, JUDGE, J_NAMED)]],
        refused: FLOW_REFUSED, ..BASE_E },
    Case { name: "two open rows' judges name one project file whose list the rule cannot read",
        falsifier: "the head's rule passes a project file that open rows alone name, or refuses it once for each row that names it",
        head: &[&[Write(NAMED, "frozen_paths:\n"), Set(E, JUDGE, J_NAMED), Set(E, "rows/2", ROW_NAMED_OPEN)]],
        refused: &[("ledger-project", E, "verification/e/named.yaml: its list frozen_paths reads empty or holds over 512 items$")], ..ON_E },
    Case { name: "an open row's judge names a project file with a list both readers give alike",
        falsifier: "the head's rule refuses an open row over a named project file whose list the rule reads",
        head: &[&[Write(NAMED, "frozen_paths:\n  - verification/e/kept/\n"), Set(E, JUDGE, J_NAMED)]], ..ON_E },
    Case { name: "an open row's judge names a project file the base lacks, beside a credited row",
        falsifier: "PT4: the comparison with the base holds a project file that no credited row's judge names to the base's list, and refuses a head whose open row comes to name a new one",
        base: &[ROW_CREDITED], head: &[&[Write(NAMED, "frozen_paths:\n  - verification/e/kept/\n"), Set(E, "rows/2", ROW_NAMED_OPEN)]], ..BASE_E },
    Case { name: "a held status on a record with the replay of the detect traces, on a target without the route model",
        falsifier: "PT2: a target omits the route model, whose committed traces the replay of the detect traces binds beside its own family's, and a change of that model touches no path under the held status",
        tip: &[TRACES, &[Set(CATALOG, "records/4/tests/3", r#""detect-replay""#), Set(F, "targets/0/paths/2", r#""quint/detect.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-link", P, "its target's paths hold no quint/route.qnt, a model that a case of its record reads$")], ..ON_F },
    Case { name: "a held status on a record with the replay of the route traces, on a target without the detect model",
        falsifier: "PT2: a target omits the detect model, whose committed traces the replay of the route traces binds beside its own family's, and a change of that model touches no path under the held status",
        tip: &[TRACES, &[Set(CATALOG, "records/4/tests/3", r#""route-replay""#), Set(F, "targets/0/paths/2", r#""quint/route.qnt""#)]],
        head: &[CREDIT_TIP],
        refused: &[("ledger-link", P, "its target's paths hold no quint/detect.qnt, a model that a case of its record reads$")], ..ON_F },
    Case { name: "a held status on a record with the replays of the detect and the route traces, on a target that holds both models",
        falsifier: "a target that lists every model its record's cases read is refused",
        tip: &[TRACES, &[Set(CATALOG, "records/4/tests/3", r#""detect-replay""#), Set(CATALOG, "records/4/tests/4", r#""route-replay""#),
            Set(F, "targets/0/paths/2", r#""quint/detect.qnt""#), Set(F, "targets/0/paths/3", r#""quint/route.qnt""#)]],
        head: &[CREDIT_TIP], ..ON_F },
];

/// Fails unless each of `cases` runs as it states. `run` gives a case's run, and the failure names each case whose
/// run departs from it, in the table's order, with the run's exit status and both its streams. The cases run side
/// by side: each writes below a scratch directory of its own and hands its working directory and environment to its
/// children alone.
fn each_runs_as_stated(cases: &[Case], run: impl Fn(&Case) -> Ran + Sync) {
    let departing = each_row(cases, |case| difference(case, &run(case)));
    let differences: Vec<String> = departing.into_iter().flatten().collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn the_pointer_rule_refuses_each_falsifier_by_name() {
    each_runs_as_stated(CASES, ran);
    for (at, case) in CASES.iter().enumerate() {
        let named_once = CASES[..at].iter().all(|other| other.name != case.name);
        assert!(named_once && !case.falsifier.is_empty(), "{}", case.name);
    }
}

/// The planted mutation: the rule left out of the admission's run. The row's case names its ledger to the
/// admission; the planted run names none and the case's repository holds no list `verification/ledgers.txt`, so
/// the admission reads no ledger and the rule checks no link. The run
/// over the row that names a record the catalog lacks then ends at exit 0 with no refusal. It is held to the
/// row's statement of its refusal with no ledger read, so that the lost refusal and the exit status alone depart
/// from it: the premise holds the same run to the statement of a run that refuses nothing. The assertion of
/// [`each_runs_as_stated`] fails with the case's name. Ahead of the plant the control holds the row's own run,
/// which names its ledger, to the row's statement: an admission that checks no link of a named ledger loses
/// the refusal there too, and the control then fails by that premise's words.
#[test]
#[should_panic(expected = "a row names a record the catalog lacks: exit 0, report ")]
fn negative_control_a_run_that_leaves_the_rule_out_loses_the_refusal_of_a_row_s_link() {
    let unlinked = |case: &&Case| case.name == "a row names a record the catalog lacks";
    let case = CASES
        .iter()
        .find(unlinked)
        .expect("the table holds the row");
    assert!(
        difference(case, &ran(case)).is_none(),
        "premise: the run that names the row's ledger holds the row's statement of its refusal"
    );
    let stated = Case { read: &[], ..*case };
    let unrefused = Case {
        refused: &[],
        ..stated
    };
    let planted = |case: &Case| {
        let run = ran(&Case { args: &[], ..*case });
        assert!(
            difference(&unrefused, &run).is_none(),
            "premise: the planted run holds the statement of a run that refuses nothing"
        );
        run
    };
    each_runs_as_stated(&[stated], planted);
}

/// A base entry whose id holds a line feed stands in no refusal, as it is written or in an
/// escaped form: the refusal of the row's case names the entry's valid sibling alone.
#[test]
fn a_base_id_with_a_line_feed_stands_in_no_refusal() {
    let sibling = CASES.iter().find(|case| case.name == LINE_FED_SIBLING);
    let Ran(code, stdout, _) = ran(sibling.expect("the table holds the row"));
    let shown = ["x\ny", r"x\ny", r"x\\ny"]
        .iter()
        .any(|id| stdout.contains(id));
    assert!(code == 1 && !shown, "exit {code}, report {stdout}");
}

/// `alike_under_each_pathspec_mode` holds each of `cases` to the judgment it states without a
/// variable and under each variable that sets Git's pathspec mode.
fn alike_under_each_pathspec_mode(cases: &[Case]) {
    for case in cases {
        assert_eq!(difference(case, &ran(case)), None);
        for mode in [
            "GIT_LITERAL_PATHSPECS",
            "GIT_GLOB_PATHSPECS",
            "GIT_NOGLOB_PATHSPECS",
            "GIT_ICASE_PATHSPECS",
        ] {
            let under = ran_under(case, &[(mode, "1")]);
            assert_eq!(difference(case, &under), None, "{mode}");
        }
    }
}

/// The rule's reads of a commit stand under each variable that sets Git's pathspec mode, of
/// which Git refuses two beside the literal mode the rule's children ask for: at the command
/// line, the read of a held property's files at the commit its check names gives the judgment
/// it gives without the variable, a pass and a refusal.
#[test]
fn a_pathspec_mode_of_the_environment_changes_no_judgment_at_a_check_s_commit() {
    alike_under_each_pathspec_mode(&[
        Case {
            name: "a held property whose files stand as at its check's commit",
            head: &[CREDIT],
            ..ON_F
        },
        Case {
            name: "a held property whose model differs at its check's commit",
            head: &[CREDIT, MODEL_EDIT],
            refused: &[("ledger-held", P, "the file quint/binder.qnt at the commit")],
            ..ON_F
        },
    ]);
}

/// The environment's pathspec modes change no judgment against a base and end no admission:
/// the admission's own read of the base's contract, which stands ahead of the rule and lists
/// the base's tree by its paths, runs without those variables, as the rule's reads do. At the
/// command line, `admit --base` reaches the comparison of the frozen paths and gives the
/// judgment it gives without a variable, a pass where the frozen file stands as the base holds
/// it beside a credited row and the refusal that names the file where it differs. With the
/// caller's variables handed to that read, the run under the glob mode and under the mode that
/// folds case ends as a crash of the base's tree, at exit 2, ahead of any judgment.
#[test]
fn a_pathspec_mode_of_the_environment_changes_no_judgment_against_a_base() {
    alike_under_each_pathspec_mode(&[
        Case {
            name: "a frozen file stands as the base holds it, beside a credited row",
            base: &[ROW_CREDITED],
            ..BASE_E
        },
        Case {
            name: "a frozen file differs from the base, beside a credited row",
            base: &[ROW_CREDITED],
            head: &[FROZEN_EDIT],
            refused: &[("ledger-change", E, FROZEN)],
            ..BASE_E
        },
    ]);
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
    const REMOVED: &[&[Edit]] = &[&[
        Remove(E),
        Remove(E_PROJECT),
        Remove(E_FROZEN),
        Remove(B),
        Remove("verification/b/project.yaml"),
        Remove(F),
    ]];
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

/// Neither the admission nor the rule reads the expected outcomes through a link below the top. Behind a link
/// at the file, the admission's own read of the declaration, which the catalog's lookup asks
/// for over the fixture's Quint record, ends the run in the crash of an unreadable declaration
/// that names the link: with no credit, beside a held status with and without a gate in the
/// linked file, and beside a credited row whose record that gate would block. The rule's own refusal of
/// the link stands behind that crash at the command line; two cases of the library hold it,
/// `a_held_property_s_expected_outcomes_behind_a_link_are_the_rule_s_own_crash` for a held
/// property and `a_credited_row_s_blocked_cases_behind_a_link_are_the_rule_s_own_crash` for a
/// credited row. An outcome that both sides lack would compare equal, so a credit whose
/// judgment reaches the outcome of a case that the working tree's file lacks is a crash of the
/// rule; in a judgment with no base, a gate that withholds the case ends it in its refusal
/// first.
#[test]
fn an_expected_outcome_file_behind_a_link_is_a_crash_beside_a_credit() {
    const GATE: Edit = Set(EXPECTED, BLOCKED, r#""an external gate""#);
    let linked = [
        Case {
            head: &[&[Aside(EXPECTED)]],
            ..ON_F
        },
        Case {
            head: &[CREDIT, &[Aside(EXPECTED)]],
            ..ON_F
        },
        Case {
            head: &[&[GATE], CREDIT, &[Aside(EXPECTED)]],
            ..ON_F
        },
        Case {
            head: &[
                &[GATE, Set(E, "rows/0/status", CREDITED)],
                &[Aside(EXPECTED)],
            ],
            ..ON_E
        },
    ];
    let reason =
        "verification/quint/expected.json: 'verification/quint/expected.json' is a symbolic link";
    for case in &linked {
        let ended = ran(case);
        let named = ended.1.contains(reason) || ended.2.contains(reason);
        assert!(ended.0 == 2 && named, "{ended:?}");
    }
    let missing = ran(&Case {
        head: &[
            CREDIT,
            &[Set(EXPECTED, "cases/binder-reach-guarded-unlink", "null")],
        ],
        ..ON_F
    });
    let reason = "holds no outcome of the case binder-reach-guarded-unlink";
    let named = missing.1.contains(reason) || missing.2.contains(reason);
    assert!(missing.0 == 2 && named, "{missing:?}");
    // An entry that is no object with a text `outcome` is no expected outcome either: in the
    // working tree alone; at the commit a check names and in the working tree alike, where the
    // two entries would compare equal; and under a credited row, at the base and at the head.
    const PIN: &str = "cases/binder-reach-guarded-unlink";
    const AT_TIP: &[Edit] = &[
        Set(F, STATUS, HELD),
        Set(F, BOUNDS, r#""two binders""#),
        Set(F, NOTED, CHECK_TIP),
        Write(FILED, RECORD_TIP),
    ];
    let unusable = [
        Case {
            head: &[CREDIT, &[Set(EXPECTED, PIN, "{}")]],
            ..ON_F
        },
        Case {
            head: &[CREDIT, &[Set(EXPECTED, PIN, r#"{"outcome": 7}"#)]],
            ..ON_F
        },
        Case {
            tip: &[&[Set(EXPECTED, PIN, "{}")]],
            head: &[AT_TIP],
            ..ON_F
        },
        Case {
            base: &[&[Set(E, "rows/0/status", CREDITED), Set(EXPECTED, PIN, "7")]],
            ..BASE_E
        },
    ];
    for case in &unusable {
        let ended = ran(case);
        let named = ended.1.contains(reason) || ended.2.contains(reason);
        assert!(ended.0 == 2 && named, "{ended:?}");
    }
}

/// The block of a case of a Quint record that a credited row assumes is read from the `blocked`
/// mapping as the lane validates it, at the head as at the base. A head whose mapping is no
/// object is none the lane credits a case under, so it ends the run with the lane's own crash,
/// under a credit that stands and under one that a row comes to, where a mapping read as it is
/// written would hold no block of the case, as the base's empty one. A gate that the lane
/// validates on such a case, the same at the base and at the head, refuses nothing of the row
/// that assumes the record, and a gate that the head alone holds is a changed item.
#[test]
fn a_head_s_blocked_mapping_that_is_no_object_is_a_crash_under_a_credit_that_assumes_a_quint_record()
 {
    const ASSUMES_QUINT: &[Edit] = &[
        Set(E, "rows/1/strength", r#""sampled""#),
        Set(
            E,
            "rows/1/assumptions",
            r#"["verification/obligations.json, record binder-unlink-only-after-restores-model"]"#,
        ),
    ];
    const EMPTY: &[Edit] = &[Set(EXPECTED, "blocked", "{}")];
    const LISTED: &[Edit] = &[Set(EXPECTED, "blocked", "[]")];
    const GATED: &[Edit] = &[Set(EXPECTED, BLOCKED, r#""an external gate""#)];
    let reason = "Crash: the blocked mapping names an undeclared case or empty gate";
    let unvalidated = [
        Case {
            base: &[ASSUMES_QUINT, ROW_CREDITED, EMPTY],
            head: &[LISTED],
            ..BASE_E
        },
        Case {
            base: &[ASSUMES_QUINT, EMPTY],
            head: &[ROW_CREDITED, LISTED],
            ..BASE_E
        },
    ];
    for case in &unvalidated {
        let ended = ran(case);
        let named = ended.1.contains(reason) || ended.2.contains(reason);
        assert!(ended.0 == 2 && named, "{ended:?}");
    }
    let gated = Case {
        base: &[ASSUMES_QUINT, ROW_CREDITED, GATED],
        ..BASE_E
    };
    assert_eq!(difference(&gated, &ran(&gated)), None);
    let changed = Case {
        base: &[ASSUMES_QUINT, ROW_CREDITED, EMPTY],
        head: &[GATED],
        refused: &[(
            "ledger-change",
            ROW,
            "the block of the case binder-reach-guarded-unlink differs from the base's, where the row reads credited, and the head's row does not read open$",
        )],
        ..BASE_E
    };
    assert_eq!(difference(&changed, &ran(&changed)), None);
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
        Append("formal/kept.txt", "more"),
        Append("leaf", "more"),
        Aside("formal/kept.txt"),
        Aside("leaf"),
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

/// `a_base_of_an_enclosing_repository_names_no_commit` runs `admit` with `words` behind it in a
/// checkout that holds no repository of its own and stands inside another one, whose one commit
/// holds the fixture at its own top as well, so a read through the enclosing repository finds a
/// catalog at that commit. A word `{root}` stands for the commit's id. It fails unless the run
/// ends at exit 2 with the crash by which the contract comparison says that the base names no
/// commit of the checkout.
fn a_base_of_an_enclosing_repository_names_no_commit(words: &[&str]) {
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
    let args: Vec<OsString> = std::iter::once("admit")
        .chain(words.iter().copied())
        .map(|word| OsString::from(word.replace("{root}", &root)))
        .collect();
    let (code, stdout, _) =
        CommandLine.run(&top, &args, &[("PATH".into(), "/usr/bin:/bin".into())]);
    let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
    let report = json::parse(&stdout).unwrap_or(Value::Null);
    let crash = json::line(member(&report, "crash"));
    let unnamed = format!("--base '{root}' names no commit of this checkout");
    assert!(
        code == 2 && crash.contains(&unnamed),
        "{words:?}: exit {code}, crash {crash}"
    );
}

/// The same holds for the comparison's base, in a run that reads the list of ledgers. The
/// contract comparison stands ahead of the rule and resolves the base in the checkout's own
/// repository alone, as the rule's reads do: Git's search ends at the checkout's top, so the
/// base names no commit of the checkout and the run ends with that crash. A comparison that
/// resolved the base through the enclosing repository would hold the checkout's catalog to
/// that repository's commit.
#[test]
fn a_base_of_an_enclosing_repository_names_no_commit_to_a_run_that_reads_the_list() {
    a_base_of_an_enclosing_repository_names_no_commit(&["--base", "{root}"]);
}

/// A run that names the base and its ledgers ends the same way, at the contract comparison's
/// first question of the base. A comparison that resolved the base through the enclosing
/// repository would compare the checkout's catalog with that repository's, ahead of the rule's
/// first read of a named ledger at the base.
#[test]
fn a_base_of_an_enclosing_repository_names_no_commit_to_a_run_that_names_its_ledgers() {
    let words = ["--base", "{root}", "--ledger", E, "--ledger", F];
    a_base_of_an_enclosing_repository_names_no_commit(&words);
}

/// A checkout below a directory whose name holds a colon cannot end Git's search at its top by
/// the variable that ends it, which separates its entries by colons. The contract comparison and
/// the rule then ask Git
/// which repository it finds from the top. A checkout with a repository of its own is judged as
/// any other: a held status at its root commit passes, and so does a run with a base and no
/// ledger. A checkout there with no repository of its own, inside another one, is judged by no
/// commit of that other repository: a held status ends the run with a crash that names the
/// directory, and with no pass and no refusal. The same holds where the repository above names
/// the checkout as its work tree by `core.worktree`: Git then prints the checkout's own path as
/// that repository's top level, and the checkout holds no `.git` entry that names it, so
/// neither the comparison nor the rule reads a check's commit or a base of it.
#[test]
fn a_checkout_below_a_directory_with_a_colon_is_judged_in_its_own_repository_alone() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("a:b").join("checkout");
    let bare = scratch.join("c:d").join("checkout");
    let claimed = scratch.join("e:f").join("checkout");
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
    // A repository above the checkout that names the checkout as its work tree: its commit
    // holds the fixture at the paths the checkout's own would, and Git prints the checkout's
    // path as its top level.
    fs::create_dir_all(&claimed).expect("the checkout's directory is made");
    fixture(&claimed);
    let above = scratch.join("e:f");
    let started = [
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ];
    git(&above, &started).expect("git makes the repository above");
    let work = claimed.to_str().expect("the scratch path is UTF-8");
    git(&above, &["config", "core.worktree", work]).expect("git takes the work tree");
    for words in [&["add", "-A"][..], &["commit", "-q", "-m", "the root"]] {
        git(&claimed, words).expect("git runs from the claimed work tree");
    }
    let printed = git(&claimed, &["rev-parse", "HEAD"]).expect("git names the commit");
    let root = String::from_utf8(printed).expect("git prints UTF-8");
    let root = root.trim().to_owned();
    let level = git(&claimed, &["rev-parse", "--show-toplevel"]).expect("git names a top");
    assert_eq!(
        String::from_utf8(level).expect("git prints UTF-8").trim(),
        work,
        "the repository above prints the checkout as its top level"
    );
    apply(&claimed, &[CREDIT], &[("{root}", root.clone())]);
    for args in [
        &["admit", "--ledger", F][..],
        &["admit", "--base", &root, "--ledger", E],
    ] {
        let (code, stdout) = ran(&claimed, args);
        let report = json::parse(&stdout).unwrap_or(Value::Null);
        let crash = json::line(member(&report, "crash"));
        assert!(
            code == 2 && crash.contains("holds a colon"),
            "{args:?} under a repository above that claims the checkout: exit {code}, report {stdout}"
        );
    }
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
    crate::stand_in::executable(&script, stand_in);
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

/// The frozen comparison reads the repository's own index, whatever index the environment names.
/// An index of the environment that marks a changed frozen file as unchanged does not stand in
/// for the repository's: the file is refused as one that differs from the base, which is the
/// comparison's own answer, and not by the mark of an index the comparison does not read.
#[test]
fn the_frozen_comparison_reads_no_index_that_the_environment_names() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    fixture(&top);
    let run = |words: &[&str]| {
        git(&top, words).expect("git runs in the checkout");
    };
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    apply(&top, &[ROW_CREDITED], &[]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "the base"]);
    run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let named = scratch.join("index");
    run(&["update-index", "--assume-unchanged", E_FROZEN]);
    fs::copy(top.join(".git/index"), &named).expect("the marked index is copied");
    run(&["update-index", "--no-assume-unchanged", E_FROZEN]);
    apply(&top, &[FROZEN_EDIT], &[]);
    let args = ["admit", "--base", "origin/main", "--ledger", E].map(OsString::from);
    let environ = [
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_INDEX_FILE".into(), named.into_os_string()),
    ];
    let (code, stdout, _) = CommandLine.run(&top, &args, &environ);
    let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
    let compared = stdout.contains("under the base's frozen_paths, differs from the base");
    assert!(code == 1 && compared, "exit {code}, report {stdout}");
}

/// `based` makes the fixture a repository whose one commit, the base that `origin/main` names,
/// holds the fixture's second row as credited, with `staged` run as a Git command ahead of the
/// commit, and returns the run of `admit` against that base over the first ledger, behind
/// `left`, which leaves its change in the working tree; `after` runs behind the tool and ahead
/// of the scratch directory's removal.
fn based(staged: &[&str], left: impl FnOnce(&Path), after: impl FnOnce(&Path)) -> (u8, String) {
    based_on(|_| (), staged, left, after)
}

/// `based_on` is [`based`] behind `first`, which runs over the fixture ahead of the repository's
/// making, so the base's commit holds each file it leaves in the checkout.
fn based_on(
    first: impl FnOnce(&Path),
    staged: &[&str],
    left: impl FnOnce(&Path),
    after: impl FnOnce(&Path),
) -> (u8, String) {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    fixture(&top);
    first(&top);
    let run = |words: &[&str]| {
        git(&top, words).expect("git runs in the checkout");
    };
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    apply(&top, &[ROW_CREDITED], &[]);
    run(&["add", "-A"]);
    if !staged.is_empty() {
        run(staged);
    }
    run(&["commit", "-q", "-m", "the base"]);
    run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    left(&top);
    let args = ["admit", "--base", "origin/main", "--ledger", E].map(OsString::from);
    let environ = [("PATH".into(), "/usr/bin:/bin".into())];
    let (code, stdout, _) = CommandLine.run(&top, &args, &environ);
    after(&top);
    (
        code,
        String::from_utf8(stdout).expect("the report is UTF-8"),
    )
}

/// A replacement object of the caller's repository stands in for no object of the base. The
/// base's project file freezes two directories, a `refs/replace` entry puts a blob that lists
/// the first of them alone in the place of that file's blob, and the head's list holds that
/// one alone. The comparison reads the blob the base's tree names as the repository stores it,
/// so the head is refused for the entry its list lacks, where a read through the replacement
/// finds the two lists alike and passes the head.
#[test]
fn a_replacement_object_stands_in_for_no_project_file_of_the_base() {
    const BOTH: &str =
        "frozen_paths:\n  - verification/e/statements/\n  - verification/e/others/\n";
    const ONE: &str = "frozen_paths:\n  - verification/e/statements/\n";
    let left = |top: &Path| {
        let said = |words: &[&str]| {
            let printed = git(top, words).expect("git runs in the checkout");
            let printed = String::from_utf8(printed).expect("git prints UTF-8");
            printed.trim().to_owned()
        };
        let stored = said(&["rev-parse", &format!("HEAD:{E_PROJECT}")]);
        write(top, E_PROJECT, ONE);
        let replacement = said(&["hash-object", "-w", "--", E_PROJECT]);
        said(&["replace", &stored, &replacement]);
        let replaced = said(&["cat-file", "blob", &stored]);
        assert_eq!(replaced, ONE.trim(), "the repository reads the replacement");
    };
    let (code, stdout) = based_on(|top| write(top, E_PROJECT, BOTH), &[], left, |_| ());
    let lacked = stdout.contains(
        "the head's frozen_paths lack verification/e/others/, which the base's list holds",
    );
    assert!(code == 1 && lacked, "exit {code}, report {stdout}");
}

/// A submodule's entry under a frozen path is refused beside a credited row, with no change of
/// the commit it names: Git lists the files under such an entry nowhere and compares none of
/// them, so a file that comes to stand there would pass unseen.
#[test]
fn a_submodule_s_entry_under_a_frozen_path_is_refused_beside_a_credited_row() {
    let entry = "160000,0123456789012345678901234567890123456789,verification/e/statements/sub";
    let left = |top: &Path| write(top, "verification/e/statements/sub/inner.md", "inner\n");
    let staged = ["update-index", "--add", "--cacheinfo", entry];
    let (code, stdout) = based(&staged, left, |_| ());
    let named = stdout.contains(
        r#"\"verification/e/statements/sub\", under the base's frozen_paths, is a submodule's entry"#,
    );
    assert!(code == 1 && named, "exit {code}, report {stdout}");
}

/// A submodule's entry stands in a directory's place, so a frozen entry written for a directory
/// holds it at the directory's own name, where a file or a link of that name is no file under
/// the directory. The base freezes `verification/e/sub/` and holds a submodule's entry at
/// `verification/e/sub`. A head whose index keeps the entry while a file comes to stand under
/// it is refused by the entry's name, and so is a head whose index drops the entry, which the
/// base's tree still lists: Git's comparison names the path in both, and by its name alone it
/// is no file under the directory. A file at that name, changed at the head, stays outside the
/// entry and passes.
#[test]
fn a_submodule_s_entry_at_a_frozen_directory_s_own_name_is_refused_beside_a_credited_row() {
    const SUB: &str = "verification/e/sub";
    let entry = format!("160000,0123456789012345678901234567890123456789,{SUB}");
    let staged = ["update-index", "--add", "--cacheinfo", entry.as_str()];
    let frozen = |top: &Path| {
        let listed = "frozen_paths:\n  - verification/e/statements/\n  - verification/e/sub/\n";
        write(top, E_PROJECT, listed);
    };
    let named = |stdout: &str| {
        stdout.contains(
            r#"\"verification/e/sub\", under the base's frozen_paths, is a submodule's entry"#,
        )
    };
    let left = |top: &Path| write(top, "verification/e/sub/inner.md", "inner\n");
    let (code, stdout) = based_on(frozen, &staged, left, |_| ());
    assert!(
        code == 1 && named(&stdout),
        "the index keeps the entry: exit {code}, report {stdout}"
    );
    let left = |top: &Path| {
        git(top, &["update-index", "--force-remove", SUB]).expect("the index drops the entry");
    };
    let (code, stdout) = based_on(frozen, &staged, left, |_| ());
    assert!(
        code == 1 && named(&stdout),
        "the base's tree alone lists the entry: exit {code}, report {stdout}"
    );
    let filed = |top: &Path| {
        frozen(top);
        write(top, SUB, "a file\n");
    };
    let left = |top: &Path| write(top, SUB, "a changed file\n");
    let (code, stdout) = based_on(filed, &[], left, |_| ());
    assert_eq!(code, 0, "a file at the directory's own name: {stdout}");
}

/// A listing of Git that ends well and warns of a directory it could not read is no whole
/// listing: a frozen directory with a directory inside it that the run may search and not list
/// ends the run with a crash, where the listing's silence would pass the file that stands there.
/// The case states nothing where the mode does not bind the process, as for the superuser.
#[test]
fn a_listing_that_warns_of_a_directory_it_could_not_read_is_a_crash() {
    use std::os::unix::fs::PermissionsExt;
    let closed = "verification/e/statements/closed";
    let mode = |top: &Path, mode: u32| {
        let closed = top.join(closed);
        fs::set_permissions(closed, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    let mut bound = true;
    let left = |top: &Path| {
        write(top, &format!("{closed}/new.md"), "new\n");
        mode(top, 0o311);
        bound = fs::read_dir(top.join(closed)).is_err();
    };
    let (code, stdout) = based(&[], left, |top| mode(top, 0o755));
    if !bound {
        return;
    }
    let crashed = stdout.contains("git ls-files cannot compare with");
    assert!(code == 2 && crashed, "exit {code}, report {stdout}");
}

/// Git's tracing writes to the error stream of each Git child, which the frozen comparison
/// reads, for its two listings, as a warning of a directory a listing could not read. A trace
/// is no such warning: a credited row over frozen files that stand as the base holds them
/// passes under each of the environment's tracing variables as it passes with none, since the
/// listings' children are started with Git's tracing off.
#[test]
fn git_s_tracing_in_the_environment_is_no_warning_of_an_unread_directory() {
    let kept = Case {
        name: "a credited row over frozen files that stand as the base holds them, under Git's tracing",
        falsifier: "a trace of Git on a listing's error stream ends the run as a crash",
        base: &[ROW_CREDITED],
        ..BASE_E
    };
    let traced: [&[(&str, &str)]; 4] = [
        &[],
        &[("GIT_TRACE", "1")],
        &[("GIT_TRACE2", "1")],
        &[
            ("GIT_TRACE_SETUP", "1"),
            ("GIT_TRACE2_EVENT", "1"),
            ("GIT_TRACE2_PERF", "1"),
        ],
    ];
    for more in traced {
        assert_eq!(difference(&kept, &ran_under(&kept, more)), None, "{more:?}");
    }
}

/// Git's listings pass over an entry named `.git` wherever it stands, so a new file of that
/// name in a frozen directory is named by none of Git's answers, and it is no file of the
/// base's tree. The rule's own walk of the frozen directories names it, by its path and
/// unopened: directly in a frozen directory, and in a new directory there that holds nothing
/// else, which Git's listing of untracked files leaves out as an empty one. The same file
/// outside the frozen path changes nothing.
#[test]
fn an_entry_named_dot_git_under_a_frozen_path_is_refused_by_name() {
    let placed = |top: &Path, path: &str| {
        let place = top.join(path);
        let above = place.parent().expect("the entry stands in a directory");
        fs::create_dir_all(above).expect("the directory is made");
        fs::write(&place, "no repository\n").expect("the entry is written");
    };
    let refused = |path: &str, (code, stdout): (u8, String)| {
        let named = format!(
            r#"\"{path}\", under the base's frozen_paths, is an entry named `.git`, which no listing of Git names"#
        );
        assert!(
            code == 1 && stdout.contains(&named),
            "{path}: exit {code}, report {stdout}"
        );
    };
    for path in [
        "verification/e/statements/.git",
        "verification/e/statements/new/.git",
    ] {
        refused(path, based(&[], |top| placed(top, path), |_| ()));
    }
    let (code, stdout) = based(&[], |top| placed(top, "verification/e/.git"), |_| ());
    assert_eq!(code, 0, "an entry outside the frozen path: {stdout}");
}

/// Of several entries named `.git` under a frozen path the refusal names the least path,
/// whatever order the file system lists a directory in. One stands directly in a new directory
/// and one in a directory below it whose name sorts ahead of `.git`, so a walk that names the
/// first entry it meets names the greater path in every order of the listing.
#[test]
fn of_two_entries_named_dot_git_under_a_frozen_path_the_refusal_names_the_least_path() {
    let (above, below) = (
        "verification/e/statements/new/.git",
        "verification/e/statements/new/-first/.git",
    );
    assert!(
        below < above,
        "the entry of the lower directory is the least"
    );
    let placed = |top: &Path| {
        for path in [above, below] {
            let place = top.join(path);
            let directory = place.parent().expect("the entry stands in a directory");
            fs::create_dir_all(directory).expect("the directory is made");
            fs::write(&place, "no repository\n").expect("the entry is written");
        }
    };
    let (code, stdout) = based(&[], placed, |_| ());
    let named = format!(
        r#"\"{below}\", under the base's frozen_paths, is an entry named `.git`, which no listing of Git names"#
    );
    assert!(
        code == 1 && stdout.contains(&named),
        "exit {code}, report {stdout}"
    );
}

/// A frozen file rewritten with other bytes of the same count, behind the index's record of its
/// size and times, is refused by its bytes: in a repository that is set to compare a file with
/// the index by its size and the second of its last change alone, Git's comparison takes the
/// file as unchanged and names nothing, and the comparison with the base's blob names it. The
/// same settings and the same old time with the file's bytes as the base holds them pass.
#[test]
fn a_frozen_file_rewritten_behind_the_index_s_record_of_its_size_and_times_is_refused() {
    fn behind(top: &Path, text: &str) {
        let aged = || {
            let file = fs::File::options().write(true).open(top.join(E_FROZEN));
            let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
            let set = file.and_then(|file| file.set_modified(old));
            set.expect("the frozen file takes its old time");
        };
        for words in [
            &["config", "core.trustctime", "false"][..],
            &["config", "core.checkStat", "minimal"],
        ] {
            git(top, words).expect("git takes the setting");
        }
        aged();
        git(top, &["update-index", "--refresh"]).expect("the index takes the file's old time");
        write(top, E_FROZEN, text);
        aged();
        let unseen = git(top, &["diff", "--name-only", "HEAD"]).expect("git compares");
        assert!(unseen.is_empty(), "Git's comparison names no file");
    }
    let (code, stdout) = based(&[], |top| behind(top, "the statement\n"), |_| ());
    assert_eq!(code, 0, "the file with the base's bytes: {stdout}");
    let (code, stdout) = based(&[], |top| behind(top, "the statemenT\n"), |_| ());
    let named =
        stdout.contains("is not held with the bytes and the execute bit of the base's entry");
    assert!(code == 1 && named, "exit {code}, report {stdout}");
}

/// A frozen file is held to the execute bit of the base's entry, whatever the repository is set
/// to read of a file's mode: in a repository that is set to read none, Git's comparison names no
/// file whose execute bit alone changed, and the comparison with the base's entry names it. The
/// same repository with the file as the base holds it passes.
#[test]
fn a_frozen_file_whose_execute_bit_differs_from_the_base_s_entry_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let unread = |top: &Path| {
        git(top, &["config", "core.fileMode", "false"]).expect("git takes the setting");
    };
    let (code, stdout) = based(&[], unread, |_| ());
    assert_eq!(code, 0, "the file as the base holds it: {stdout}");
    let left = |top: &Path| {
        unread(top);
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(top.join(E_FROZEN), mode).expect("the mode is set");
        let unseen = git(top, &["diff", "--name-only", "HEAD"]).expect("git compares");
        assert!(unseen.is_empty(), "Git's comparison names no file");
    };
    let (code, stdout) = based(&[], left, |_| ());
    let named =
        stdout.contains("is not held with the bytes and the execute bit of the base's entry");
    assert!(code == 1 && named, "exit {code}, report {stdout}");
}

/// A link under a frozen path is held to its target: the base's blob of a link is the target's
/// text, and the link that stands at the name is read once against it. The base holds a link
/// whose target is the text of the frozen file's blob; behind the index's record of the link's
/// size and times, in a repository set to compare by size and the second of the last change
/// alone, Git's comparison names no change of the target, and the comparison with the blob names
/// it. The same settings with the base's target pass.
#[test]
fn a_link_under_a_frozen_path_is_held_to_the_target_the_base_s_blob_holds() {
    const LINK: &str = "verification/e/statements/link";
    // The id of the blob that holds the fixture's frozen file's text, which is the link's target.
    let entry = format!("120000,2deda64b907d9fa3b41eb3c9305ae2fc8729580f,{LINK}");
    let staged = ["update-index", "--add", "--cacheinfo", entry.as_str()];
    fn behind(top: &Path, target: &str) {
        let link = top.join(LINK);
        let placed = |target: &str| {
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(target, &link).expect("the link is made");
            let aged = std::process::Command::new("/usr/bin/touch")
                .args(["-h", "-d", "@1000000000"])
                .arg(&link)
                .status();
            assert!(
                aged.is_ok_and(|aged| aged.success()),
                "the link takes its old time"
            );
        };
        for words in [
            &["config", "core.trustctime", "false"][..],
            &["config", "core.checkStat", "minimal"],
        ] {
            git(top, words).expect("git takes the setting");
        }
        placed("the statement\n");
        git(top, &["update-index", "--refresh"]).expect("the index takes the link's old time");
        placed(target);
        let unseen = git(top, &["diff", "--name-only", "HEAD"]).expect("git compares");
        assert!(unseen.is_empty(), "Git's comparison names no file");
    }
    let (code, stdout) = based(&staged, |top| behind(top, "the statement\n"), |_| ());
    assert_eq!(code, 0, "the link with the base's target: {stdout}");
    let (code, stdout) = based(&staged, |top| behind(top, "the statemenT\n"), |_| ());
    let named = stdout.contains("is not the link the base holds");
    assert!(code == 1 && named, "exit {code}, report {stdout}");
}

/// A file or a link that the base lists under a frozen path by a name the rule reads as no path
/// is refused beside a credited row, by its name in an escaped form: the rule opens no file by
/// another spelling of such a name, and it leaves none to Git's comparison, which rests on the
/// index's record of a file. The cases: a name with a tab, rewritten with other bytes of the
/// same count behind the index's record of its size and times, where Git's comparison names
/// nothing; a name with a byte that is no UTF-8, held as the base holds it; a link under a name
/// with a tab; and the two files' names outside the frozen path, which change nothing. A file
/// that Git does not track under a name that is no UTF-8 is shown in the same form.
#[test]
fn a_frozen_entry_under_a_name_the_rule_reads_as_no_path_is_refused_by_its_escaped_name() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    const TABBED: &str = "verification/e/statements/a\tb.md";
    const NO_TEXT: &[u8] = b"verification/e/statements/a\xffb.md";
    fn held(top: &Path, name: &[u8], text: &str) {
        let written = fs::write(top.join(OsStr::from_bytes(name)), text);
        written.expect("the file is written");
    }
    fn unseen(top: &Path) {
        let named = git(top, &["diff", "--name-only", "HEAD"]).expect("git compares");
        assert!(named.is_empty(), "Git's comparison names no file");
    }
    fn behind(top: &Path) {
        let aged = || {
            let file = fs::File::options().write(true).open(top.join(TABBED));
            let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
            let set = file.and_then(|file| file.set_modified(old));
            set.expect("the frozen file takes its old time");
        };
        for words in [
            &["config", "core.trustctime", "false"][..],
            &["config", "core.checkStat", "minimal"],
        ] {
            git(top, words).expect("git takes the setting");
        }
        aged();
        git(top, &["update-index", "--refresh"]).expect("the index takes the file's old time");
        held(top, TABBED.as_bytes(), "the statemenT\n");
        aged();
        unseen(top);
    }
    let refused = |name: &str, stdout: &str| {
        let how = "under the base's frozen_paths, stands under a name the rule reads as no path";
        stdout.contains(&format!(r#"\"{name}\", {how}"#))
    };
    // Each case is run, and the departures are stated together, so one case that departs hides
    // no other.
    let mut departed: Vec<String> = Vec::new();
    let mut held_to = |case: &str, holds: bool, (code, stdout): (u8, String)| {
        if !holds {
            departed.push(format!("{case}: exit {code}, report {stdout}"));
        }
    };
    let tabbed = |top: &Path| held(top, TABBED.as_bytes(), "the statement\n");
    let ended = based_on(tabbed, &[], behind, |_| ());
    let named = refused(r"verification/e/statements/a\\tb.md", &ended.1);
    held_to("a name with a tab", ended.0 == 1 && named, ended);
    let no_text = |top: &Path| held(top, NO_TEXT, "the statement\n");
    let ended = based_on(no_text, &[], unseen, |_| ());
    let named = refused(r"verification/e/statements/a\\xffb.md", &ended.1);
    held_to("a name that is no UTF-8", ended.0 == 1 && named, ended);
    let linked = |top: &Path| {
        let link = top.join("verification/e/statements/l\tk");
        std::os::unix::fs::symlink("one.md", link).expect("the link is made");
    };
    let ended = based_on(linked, &[], unseen, |_| ());
    let named = refused(r"verification/e/statements/l\\tk", &ended.1);
    held_to("a link's name with a tab", ended.0 == 1 && named, ended);
    let outside = |top: &Path| {
        held(top, b"verification/e/a\tb.md", "the statement\n");
        held(top, b"verification/e/a\xffb.md", "the statement\n");
    };
    let ended = based_on(outside, &[], unseen, |_| ());
    held_to("the two names outside the frozen path", ended.0 == 0, ended);
    let untracked = |top: &Path| held(top, b"verification/e/statements/new\xff.md", "new\n");
    let ended = based(&[], untracked, |_| ());
    let named = ended.1.contains(
        r#"\"verification/e/statements/new\\xff.md\", under the base's frozen_paths, is a file Git does not track"#,
    );
    held_to("a file Git does not track", ended.0 == 1 && named, ended);
    assert!(departed.is_empty(), "{}", departed.join("\n"));
}
