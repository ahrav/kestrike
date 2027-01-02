//! A lane's receipt is one JSON object derived from the lane's evidence directory and the
//! committed inventory: the lane's completion, its selection verdict, the names its run executed
//! and failed, its execution count, and the SHA-256 of every evidence file and committed file the
//! judgment reads. [`build_receipt`] opens each evidence file whose digest the receipt binds by
//! its name below the evidence directory and rejects a symbolic link at that name. The caller
//! keeps every other writer out of the evidence directory during the call.

use std::borrow::Cow;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use super::completion::{Completion, interrupted};
use super::controls::control_runs;
use super::envelope::ARCHIVE_ROWS;
use super::evidence::{bytes_of, named, read_committed, recorded};
use super::fault::Fault;
use super::fuzz::{Logs, count, fuzz_completion_through};
use super::lane_evidence::lane_evidence;
use super::shared::{
    NUMBER_BYTES, READ_LIMIT, dict_of, json_of, pin_lines, positive, read_json, same_json,
};
use super::values::{holds, listed, member};
use crate::json::{self, Integer, Object, Text, Value};
use crate::text::{newlines, text};
use crate::{ownership, python, selector};

/// The receipt binds the digest of each listed file present in the lane's evidence directory.
const INPUTS: [&str; 18] = [
    "list.txt",
    "ignored.txt",
    "run.txt",
    "report.json",
    "selection.json",
    "exit.txt",
    "fuzz.json",
    "pins.txt",
    "failure.txt",
    "replay.txt",
    "qualified.json",
    "controls.txt",
    "guest.json",
    "unheld.txt",
    "contract.txt",
    "peak-rss.txt",
    "lab-test.txt",
    ARCHIVE_ROWS,
];

/// The evidence file that names the commit a lane ran on: the commit's id and one line feed.
pub(crate) const COMMIT_RECORD: &str = "commit.txt";

/// The members of a selection report in which a saved report can differ from the judged one.
const VERDICT_FIELDS: [&str; 6] = ["code", "credited", "cfg", "module", "rows", "targets"];

/// The words by which a report's reason or a refused run names a cancelled or timed-out run.
const CANCELLED: &str = "cancel or timeout marker";

/// The committed files every lane's judgment reads, as paths below the checkout.
pub(super) const COMMITTED: [&str; 3] =
    [selector::INVENTORY, selector::REGISTRY, selector::CATALOG];

/// The domains whose receipt carries the lane's `qualified.json`.
const ENVELOPED: [&str; 2] = ["asan", "qemu"];

/// The receipt records `assumptions(job)` as the scope and conditions of the lane's credit.
fn assumptions(job: &str) -> &'static [&'static str] {
    match job {
        "loom" => &[
            "covers the shimmed model only",
            "release profile: debug assertions disabled",
        ],
        "fuzz" => &["claims robustness only: parse never panics and accepted frames re-encode"],
        "fuzz-smoke" => &[
            "claims robustness only over the smoke budgets: parse never panics and accepted frames re-encode",
        ],
        "long-run" => &[
            "one fixed manifest, crates/kestrike/src/sim/long_run.manifest, pins the churn seed, its key collision and the mixed root; other seeds and roots are outside its evidence",
            "fixed scaled and suffix manifests: seeds 0 to 11 at 409,600 actions on three geometries; trees to depth 4 by 3 and 7 by 2",
            "workspace dev profile: opt-level 1, debug assertions and overflow checks on",
        ],
        "campaigns" => &["the worker's cases on one thread under the workspace dev profile"],
        "search" => &[
            "the pull-request bound: depth 5, one fault and one advance over the fixed two-peer core",
        ],
        "search-nightly" => &[
            "the nightly bound: depth 6, two faults and four advances over the fixed two-peer core",
            "the seeded bounds: depth 5, two faults and four advances from the pre-final-ACK and completed-held roots, each reached by a fixed prefix from the fresh core",
            "the reply-pressure bound: depth 7 at a batch of two with no fault and no advance from the fresh core; its staging lookahead polls six times, the other peer queuing every refusal it can draw before each poll",
        ],
        "asan" => &[
            "address sanitizer over the Rust and native code of the spdk-sys and kestrike library tests; leak detection is off and earns no credit",
            "the sanitized install's compilers and the Rust sanitizer runtime are recorded, and their compatibility is evidenced by the shim overflow control alone",
            "the unfiltered run attributes the bind, native and index modules; the three stay attributable beside it through the selection report",
        ],
        "qemu" => &[
            "one disposable QEMU guest over an emulated NVMe controller behind the guest IOMMU; physical DMA and containment stay with the hardware lanes",
            "the guest's test executable and kernel are runner inputs recorded by digest; the host listing at the same revision binds the guest's census",
            "the portable artifact reference is checked against the committed bindings, and the lane requires its install to select them and to hold the archives it names",
        ],
        "miri" => &[
            "interpreted heap and simulated-device paths only; the SPDK and DPDK pins are build-time inputs",
            "default Stacked Borrows and detectors, seed 0, one test thread",
            "one sampled schedule; weak-memory emulation is bounded and incomplete",
            "integer-to-pointer casts accepted without warning; strict provenance unestablished",
        ],
        "sweep" => &[
            "seeds are samples of the interpreter's schedules and weak-memory outcomes",
            "SC-fence weakening evidence belongs to the RC11 lanes",
            "removing the sequence bracket's Release fence went undetected over all 64 seeds",
            "the publication bracket's physical clock sample lies outside the kernels",
        ],
        _ => &[],
    }
}

/// The tool a lane's receipt names for a job outside the fuzz lanes.
fn tool_of(job: &str) -> &'static str {
    match job {
        "miri" | "sweep" => "cargo miri test",
        "asan" => "cargo test -Zbuild-std -Zsanitizer=address",
        "qemu" => "scripts/guest-binder.py",
        _ => "cargo test",
    }
}

/// `LaneRun` names one lane and the run whose evidence its receipt derives from.
#[derive(Clone, Copy, Debug)]
pub struct LaneRun<'a> {
    /// The checkout's top directory, which holds the committed inventory, registry and catalog.
    pub top: &'a Path,
    /// The value of the committed inventory file.
    pub inventory: &'a Value,
    pub job: &'a Text,
    /// A Loom lane's module or a checker lane's profile.
    pub module: Option<&'a Text>,
    pub revision: &'a Text,
    /// The run's `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `GITHUB_JOB`, each a text or null.
    pub ci: &'a Object,
}

/// `ci_of` reads the three variables of a workflow run from `variable`, each as text or as null
/// for an unset one.
pub fn ci_of(variable: impl Fn(&str) -> Option<OsString>) -> Object {
    let mut ci = Object::new();
    for name in ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"] {
        let value = variable(name).map_or(Value::Null, |held| Value::String(Text::from_os(&held)));
        ci.insert(name, value);
    }
    ci
}

/// # Errors
///
/// `declared_lanes` returns a fault where the inventory holds no `qualified` object or a lane's
/// declaration is no object.
pub fn declared_lanes(inventory: &Value, targeted: bool) -> Result<Vec<Text>, Fault> {
    let Value::Object(lanes) = member(inventory, "qualified")? else {
        return Err(Fault::new(
            "AttributeError",
            "the inventory's qualified lanes are no object",
        ));
    };
    for (name, declared) in lanes.iter() {
        if !matches!(declared, Value::Object(_)) {
            return Err(Fault::new(
                "TypeError",
                text!("the qualified lane ", name.repr(), " is no object"),
            ));
        }
    }
    let lanes = selector::qualified_lanes(inventory);
    Ok(if targeted { lanes.tests } else { lanes.fuzz })
}

/// `selection_args` returns the `--cfg` and `--module` words under which the selection judge
/// judges the lane of `job` and `module`: `qualified` with the job as module for a qualified test
/// lane, `loom` with `module`, and the job's own cfg for `workspace`, `miri`, `sweep`, `asan` and
/// `qemu`. It returns `None` for every other job, whose `report.json` comes from another judge.
///
/// # Errors
///
/// `selection_args` returns the fault of [`declared_lanes`].
pub fn selection_args(
    inventory: &Value,
    job: &Text,
    module: Option<&Text>,
) -> Result<Option<Vec<Text>>, Fault> {
    if declared_lanes(inventory, true)?.contains(job) {
        return Ok(Some(vec![
            Text::from("--cfg=qualified"),
            text!("--module=", job.clone()),
        ]));
    }
    let cfg = match job.to_str() {
        Some("workspace") => "ordinary",
        Some("loom") => {
            let module = module.map_or_else(|| Text::from("None"), Clone::clone);
            return Ok(Some(vec![
                Text::from("--cfg=loom"),
                text!("--module=", module),
            ]));
        }
        Some("miri") => "miri",
        Some("sweep") => "miri-sweep",
        Some("asan") => "asan",
        Some("qemu") => "qemu",
        _ => return Ok(None),
    };
    Ok(Some(vec![text!("--cfg=", cfg)]))
}

/// `other_commit` returns `None` when `record` is `revision` followed by one line feed, and
/// otherwise returns `Some` containing up to 80 bytes from the start of `record`,
/// ASCII-escaped and enclosed in double quotes.
pub(super) fn other_commit(record: &[u8], revision: &[u8]) -> Option<String> {
    if record.strip_suffix(b"\n") == Some(revision) {
        return None;
    }
    let head = &record[..record.len().min(80)];
    Some(format!("\"{}\"", head.escape_ascii()))
}

pub(super) fn recorded_commit(
    evidence: &Path,
    commit: &[u8],
) -> Result<Result<String, String>, Fault> {
    let Some(record) = recorded(evidence, COMMIT_RECORD)? else {
        return Ok(Err(format!(
            "its evidence holds no {COMMIT_RECORD}, which the lane writes ahead of its first build in a checkout at one commit"
        )));
    };
    Ok(match other_commit(&record, commit) {
        None => Ok(python::hexdigest(&record)),
        Some(stated) => Err(format!(
            "its {COMMIT_RECORD} holds {stated}, and the judged commit is {}",
            commit.escape_ascii()
        )),
    })
}

/// `Selected` holds the text the selector derives from a file's bytes or the error it returns
/// for those bytes.
type Selected = Result<Text, selector::Error>;

/// `Held` reads the files of one lane's evidence directory for one receipt. [`Held::bytes`]
/// records the SHA-256 of the bytes it returns, and [`Held::digest`] answers from that record.
/// Invariant: for a name the judgment reads through [`Held::bytes`], [`Held::text`] or
/// [`Held::selected`], the digest the receipt binds is the digest of the bytes that one read
/// returned. [`Held::bytes`] reads a name once, so a later read replaces no recorded digest.
/// For a name with no record, [`Held::digest`] reads the file to hash it alone.
/// [`Held::record`] parses the bytes whose digest [`Held::bytes`] records, so the receipt binds
/// each embedded record to the digest of the same bytes.
struct Held<'a> {
    evidence: &'a Path,
    /// `digests` maps each name read to the SHA-256 of its bytes or to null if the read found
    /// no entry.
    digests: Object,
}

impl<'a> Held<'a> {
    fn new(evidence: &'a Path) -> Self {
        Self {
            evidence,
            digests: Object::new(),
        }
    }

    /// `bytes` reads the evidence file `name` through [`bytes_of`] and records the digest of the
    /// bytes, or null for `None`.
    ///
    /// # Errors
    ///
    /// `bytes` returns a `Crash` fault for a name that holds a record, before it opens the
    /// file, and the fault of [`bytes_of`].
    fn bytes(&mut self, name: &str) -> Result<Option<Vec<u8>>, Fault> {
        self.bytes_within(name, READ_LIMIT)
    }

    fn bytes_within(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, Fault> {
        if self.digests.get(name).is_some() {
            let reason = text!("the receipt reads ", name, " for its content a second time");
            return Err(Fault::new("Crash", reason));
        }
        let bytes = bytes_of(self.evidence, name, limit)?;
        let digest = bytes.as_ref().map_or(Value::Null, |bytes| {
            Value::String(python::hexdigest(bytes).into())
        });
        self.digests.insert(name, digest);
        Ok(bytes)
    }

    /// `text` returns the evidence file `name` decoded as UTF-8, with `\r\n` and `\r` read as
    /// `\n` and Python's white space stripped from both ends, or `None` where no entry stands at
    /// the name.
    fn text(&mut self, name: &str) -> Result<Option<String>, Fault> {
        let Some(bytes) = self.bytes(name)? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes).map_err(|error| {
            Fault::new(
                "UnicodeDecodeError",
                text!(
                    named(self.evidence, name),
                    ": ",
                    error.utf8_error().to_string()
                ),
            )
        })?;
        Ok(Some(crate::text::strip_str(&newlines(text)).to_owned()))
    }

    /// `selected` applies the selector's rules to the bytes of the evidence file `name`. The
    /// selector decodes the buffer the read filled.
    fn selected(&mut self, name: &str) -> Result<Option<Selected>, Fault> {
        let path = named(self.evidence, name);
        let bytes = self.bytes(name)?;
        Ok(bytes.map(|bytes| selector::read_bytes(&path, bytes)))
    }

    /// `record` parses the bytes from [`Held::bytes`] with [`json_of`] and the `NUMBER_BYTES`
    /// limit. It returns null when `name` is absent or the parse refuses the bytes.
    ///
    /// # Errors
    ///
    /// `record` returns the faults of [`Held::bytes`], and the crash of [`json_of`] for a parse
    /// that found no room ([`Fault::found_no_room`]): such a read says nothing of the record,
    /// so it is no record the parse refuses.
    fn record(&mut self, name: &str) -> Result<Value, Fault> {
        let path = named(self.evidence, name);
        let Some(bytes) = self.bytes(name)? else {
            return Ok(Value::Null);
        };
        match json_of(&path, &bytes, NUMBER_BYTES, json::try_parse) {
            Ok(record) => Ok(record),
            Err(crash) if crash.found_no_room() => Err(crash.into()),
            Err(_) => Ok(Value::Null),
        }
    }

    /// `digest` returns the recorded digest of `name`, or `None` for a recorded absence. A name
    /// with no record is read through [`Held::bytes`] first, for its digest alone.
    fn digest(&mut self, name: &str) -> Result<Option<Value>, Fault> {
        if self.digests.get(name).is_none() {
            self.bytes(name)?;
        }
        let recorded = self.digests.get(name);
        Ok(recorded
            .filter(|digest| !matches!(digest, Value::Null))
            .cloned())
    }
}

struct FuzzLogs<'h, 'a> {
    held: &'h mut Held<'a>,
    keep: bool,
    frame: Option<Vec<u8>>,
}

impl Logs for FuzzLogs<'_, '_> {
    fn read(&mut self, name: &str, limit: u64) -> Result<Cow<'_, [u8]>, Fault> {
        let Some(bytes) = self.held.bytes_within(name, limit)? else {
            let gone = io::Error::from_raw_os_error(libc::ENOENT);
            return Err(Fault::system(&named(self.held.evidence, name), &gone));
        };
        if self.keep && name == "run.txt" {
            return Ok(Cow::Borrowed(self.frame.insert(bytes)));
        }
        Ok(Cow::Owned(bytes))
    }
}

/// `is_exit_code` holds for an optional `-` and one to nine ASCII digits.
fn is_exit_code(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    (1..=9).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// `integer` reads `text` as Python's `int` reads a string: an optional sign and decimal digits
/// of Unicode 13.0, with single underscores between digits and white space at both ends.
fn integer(text: &str) -> Result<Integer, Fault> {
    let read = |text: &str| python::int(&Value::String(Text::from(text)));
    read(text)
        .or_else(|reason| read(&python::ascii_digits(text)).map_err(|_| reason))
        .map_err(|reason| Fault::new("ValueError", reason))
}

/// `names_cancel` holds where `reason`, a report's reason that is true by Python's truth, holds
/// [`CANCELLED`]: as part of a text, as an item of a list or as a name of an object.
fn names_cancel(reason: &Value) -> Result<bool, Fault> {
    holds(reason, &Text::from(CANCELLED))
}

/// `test_completion` returns the completion of a lane whose run a selection judge or a checker
/// judges, with its detail. The first rule that holds decides: `Timeout` for an interrupted
/// `exit` or a report whose reason names a cancelled run, with the report's reason, the
/// `failure` or `the run exited <exit>`; `Skipped` where the lane left no report, no failure and
/// no `run.txt`, which `ran` states; `ToolFailure` with the `failure` where the report is absent
/// or credited; `ToolFailure` for an absent report; `ToolFailure` with the report's reason for a
/// report of code 2; and `Completed`.
fn test_completion(
    ran: bool,
    failure: Option<&Text>,
    report: Option<&Object>,
    exit: Option<&Integer>,
) -> Result<(Completion, Value), Fault> {
    let held = |name: &str| {
        report
            .and_then(|report| report.get(name))
            .filter(|value| python::truthy(value))
    };
    let reason = held("reason");
    let exit_value = exit.map_or(Value::Null, |code| Value::Integer(code.clone()));
    if interrupted(&exit_value) || reason.map(names_cancel).transpose()?.unwrap_or(false) {
        let detail = reason.cloned().or_else(|| {
            failure
                .filter(|failure| !failure.is_empty())
                .map(|failure| Value::String(failure.clone()))
        });
        let exited = || Value::String(text!("the run exited ", python::repr_3_9(&exit_value)));
        return Ok((Completion::Timeout, detail.unwrap_or_else(exited)));
    }
    let said = |words: &str| Value::String(Text::from(words));
    match (report, failure) {
        (None, None) if !ran => Ok((Completion::Skipped, said("the lane wrote no report.json"))),
        (_, Some(failure)) if report.is_none() || held("credited").is_some() => {
            Ok((Completion::ToolFailure, Value::String(failure.clone())))
        }
        (None, _) => Ok((Completion::ToolFailure, said("the run was not judged"))),
        (Some(report), _) => {
            let code = report.get("code").unwrap_or(&Value::Null);
            if python::equal(code, &Value::Integer(Integer::from(2u64))) {
                let reason = report.get("reason").cloned().unwrap_or(Value::Null);
                return Ok((Completion::ToolFailure, reason));
            }
            Ok((Completion::Completed, Value::Null))
        }
    }
}

/// `fuzz_rows` returns the `rows` of the fuzz lane `job` in the inventory's `qualified` lanes.
fn fuzz_rows<'a>(inventory: &'a Value, job: &Text) -> Result<&'a Value, Fault> {
    let declared = match member(inventory, "qualified")? {
        Value::Object(lanes) => lanes.get_text(job),
        _ => None,
    };
    member(
        declared.ok_or_else(|| Fault::new("KeyError", job.repr()))?,
        "rows",
    )
}

/// The selection judged again from a lane's raw files.
struct Judged {
    /// The judge's report, or `None` where no judgment ran.
    report: Option<Object>,
    /// The run's parsed summaries by target, or `None` where the judgment ended before the
    /// parse.
    summaries: Option<Object>,
    /// Each reason no judgment ran.
    unbound: Vec<Text>,
}

/// `judged_selection` runs the selection judge's `judged` word over `list.txt`, `ignored.txt`
/// and `run` under `cfg_args`, against the committed inventory, registry and catalog below `top`.
/// Each path and the exit code reach the judge inside its option's own word, so a path that
/// opens with `-` reads as a path. Where `held.selected` returns `Ok(None)` for `list.txt` or
/// `ignored.txt`, where `run` or `exit_text` is `None`, or where `exit_text`
/// is no exit code, no judgment runs and `unbound` names each such input; a judge that refuses
/// its arguments gives one `unbound` reason with its exit. Under `--cfg=ordinary`, `judged_selection`
/// reads each name of `selector::record_names` through `held.selected` and, where there is one, adds
/// `--outcomes=` with the evidence directory to the judge's words.
///
/// # Errors
///
/// `judged_selection` returns the faults of [`Held::selected`] and of [`written`], a parse of
/// the judge's document that finds no room among them.
fn judged_selection(
    top: &Path,
    cfg_args: &[Text],
    held: &mut Held<'_>,
    run: Option<&Selected>,
    exit_text: Option<&str>,
) -> Result<Judged, Fault> {
    let (list, ignored) = (held.selected("list.txt")?, held.selected("ignored.txt")?);
    let files = [
        ("--list=", "list.txt", list.as_ref()),
        ("--ignored=", "ignored.txt", ignored.as_ref()),
        ("--output=", "run.txt", run),
    ];
    let absent = files.iter().filter(|(_, _, text)| text.is_none());
    let mut unbound: Vec<Text> = absent
        .map(|(_, name, _)| *name)
        .chain(exit_text.is_none().then_some("exit.txt"))
        .map(|name| text!("the lane holds no ", name, " to judge its selection from"))
        .collect();
    if let Some(exit_text) = exit_text.filter(|exit_text| !is_exit_code(exit_text)) {
        let head: String = exit_text.chars().take(40).collect();
        unbound.push(text!(
            "exit.txt holds ",
            Text::from(head).repr(),
            ", which is no exit code"
        ));
    }
    let none = |unbound| Judged {
        report: None,
        summaries: None,
        unbound,
    };
    if !unbound.is_empty() {
        return Ok(none(unbound));
    }
    let ordinary = cfg_args.iter().any(|word| *word == "--cfg=ordinary");
    let names = match ordinary {
        true => selector::record_names(held.evidence),
        false => Ok(Vec::new()),
    };
    let recorded = !matches!(&names, Ok(names) if names.is_empty());
    let mut records = Vec::new();
    for name in names.unwrap_or_default() {
        if let Some(text) = held.selected(&name)? {
            records.push((held.evidence.join(&name), text));
        }
    }
    let mut words = Vec::new();
    for word in cfg_args {
        words.push(word.to_os().ok_or_else(|| {
            Fault::new(
                "ValueError",
                text!("the word ", word.repr(), " is no argument"),
            )
        })?);
    }
    let served: Vec<(PathBuf, &Selected)> = files
        .iter()
        .filter_map(|(_, name, text)| Some((named(held.evidence, name), (*text)?)))
        .collect();
    for ((option, _, _), (path, _)) in files.iter().zip(&served) {
        let mut word = OsString::from(option);
        word.push(path);
        words.push(word);
    }
    words.push(OsString::from(format!(
        "--exit={}",
        exit_text.unwrap_or("None")
    )));
    if recorded {
        let mut word = OsString::from("--outcomes=");
        word.push(held.evidence);
        words.push(word);
    }
    let served = served.iter().map(|(path, text)| (path, *text));
    let served: Vec<(&PathBuf, &Selected)> = served
        .chain(records.iter().map(|(path, text)| (path, text)))
        .collect();
    let inputs = |path: &Path| match served.iter().find(|(served, _)| *served == path) {
        Some((_, Ok(text))) => Ok(Cow::Borrowed(text)),
        Some((_, Err(error))) => Err(error.clone()),
        None => Err(selector::Error::Fault(text!(
            "the receipt holds no text of the input ",
            path
        ))),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = selector::judged_through(top, &words, &inputs, &mut out, &mut err);
    if exit != 0 {
        return Ok(none(vec![text!(
            "the selection judge refused its arguments ",
            listed(cfg_args),
            ": exit ",
            usize::from(exit)
        )]));
    }
    written(&out)
}

/// `written` reads the document the selection judge wrote: an object whose `report` is an
/// object, with the run's `summaries` where they are an object.
///
/// # Errors
///
/// `written` returns a `ValueError` fault for an output that is no such document, and the
/// crash `the selection judge wrote a document whose read found no room: <n> more bytes do not
/// fit in memory` for a parse that the allocator refuses a reservation: such a read says
/// nothing of the judgment, so it is no output of another form.
fn written(out: &[u8]) -> Result<Judged, Fault> {
    let unread = || Fault::new("ValueError", "the selection judge wrote no judged document");
    let document = str::from_utf8(out).map_err(|_| unread())?;
    let read = json::try_parse(document.trim_end_matches('\n')).map_err(|unfit| {
        let room = "the selection judge wrote a document whose read found no room: ";
        Fault::no_room("Crash", text!(room, unfit.to_string()))
    })?;
    let Ok(Value::Object(mut document)) = read else {
        return Err(unread());
    };
    let Some(Value::Object(report)) = document.remove("report") else {
        return Err(unread());
    };
    let summaries = match document.remove("summaries") {
        Some(Value::Object(summaries)) => Some(summaries),
        _ => None,
    };
    Ok(Judged {
        report: Some(report),
        summaries,
        unbound: Vec::new(),
    })
}

/// The names a run passed, each list under the target that reported it, in the order of the
/// run's targets. A receipt lists them under `executed` as one sorted list, which names no
/// target.
pub(super) type Passed = Vec<(Text, Vec<Text>)>;

/// The names a run passed, by target, and the names it failed.
type Names = (Passed, Vec<Text>);

/// `ran` returns the names a run passed, by target, and the names it failed, each in the order
/// of `summaries`, a document of the run's parsed summaries by target, and beside them each
/// target under which the run failed a name.
fn ran(summaries: &Object) -> Result<(Names, Vec<Text>), Fault> {
    let (mut passed, mut failed, mut failing) = (Vec::new(), Vec::new(), Vec::new());
    for (target, summary) in summaries.iter() {
        let (mut executed, held) = (Vec::new(), failed.len());
        for (names, kind) in [(&mut executed, "ok"), (&mut failed, "FAILED")] {
            let Value::Array(listed) = member(summary, kind)? else {
                return Err(Fault::new(
                    "TypeError",
                    format!("a summary's {kind} names are no list"),
                ));
            };
            for name in listed {
                let Value::String(name) = name else {
                    return Err(Fault::new(
                        "TypeError",
                        format!("a summary's {kind} names hold a value that is no text"),
                    ));
                };
                names.push(name.clone());
            }
        }
        passed.push((target.clone(), executed));
        if failed.len() > held {
            failing.push(target.clone());
        }
    }
    Ok(((passed, failed), failing))
}

/// `parsed_run` returns the names the text of `run` passed, by target, and the names it
/// failed. The inner
/// `Err` is the refusal's reason where `run` holds a refusal or `selector::parse_summaries`
/// refuses the text, and the outer `Err` is a `ValueError` fault where either holds a fault.
fn parsed_run(run: &Selected) -> Result<Result<Names, Text>, Fault> {
    let parsed = match run {
        Ok(text) => selector::parse_summaries(text),
        Err(error) => Err(error.clone()),
    };
    match parsed {
        Ok(summaries) => {
            let texts = |names: &[String]| -> Vec<Text> {
                names.iter().map(|name| Text::from(name.as_str())).collect()
            };
            let passed = summaries
                .iter()
                .map(|(target, summary)| (Text::from(target.as_str()), texts(summary.ok())));
            let failed = summaries
                .iter()
                .flat_map(|(_, summary)| texts(summary.failed_names()));
            Ok(Ok((passed.collect(), failed.collect())))
        }
        Err(selector::Error::Refused(refusal)) => Ok(Err(refusal.reason().clone())),
        Err(selector::Error::Fault(words)) => Err(Fault::new("ValueError", words)),
    }
}

/// `digests` returns the SHA-256 of each evidence file and committed file the receipt binds, by
/// name: each of [`INPUTS`] that stands in the evidence directory of `held`, from the record of
/// `held` for a name it has read; for the Miri lane and a fuzz lane each
/// further regular file of [`lane_evidence`]; and each of [`COMMITTED`] below the checkout, by
/// its path there.
fn digests(lane: &LaneRun<'_>, held: &mut Held<'_>, fuzz: bool) -> Result<Object, Fault> {
    let mut inputs = Object::new();
    for name in INPUTS {
        if let Some(digest) = held.digest(name)? {
            inputs.insert(name, digest);
        }
    }
    if *lane.job == "miri" || fuzz {
        for name in lane_evidence(lane.inventory, lane.job, &[])? {
            let Some(name) = name.to_str() else {
                continue;
            };
            let recorded = held.digests.get(name).is_some();
            if inputs.get(name).is_none()
                && (recorded || ownership::is_file(&named(held.evidence, name))?)
                && let Some(digest) = held.digest(name)?
            {
                inputs.insert(name, digest);
            }
        }
    }
    for (name, digest) in held.digests.iter() {
        if !matches!(digest, Value::Null) && inputs.get_text(name).is_none() {
            inputs.insert(name.clone(), digest.clone());
        }
    }
    for name in COMMITTED {
        let bytes = read_committed(&lane.top.join(name), READ_LIMIT)?;
        inputs.insert(name, Value::String(python::hexdigest(&bytes).into()));
    }
    Ok(inputs)
}

/// `build_receipt` derives the receipt of `lane` from its `evidence` directory.
///
/// The completion comes from `fuzz.json` and the raw logs for a fuzz lane, and from the saved
/// `report.json`, `failure.txt` and `exit.txt` for every other lane. A completed lane with
/// [`selection_args`] takes its selection verdict, its per-target counts and its execution count
/// from the selection judged again over the raw listings and run, and records beside them the
/// saved report's verdict and the [`VERDICT_FIELDS`] in which the saved report differs. Every
/// other lane takes them from the saved report. The execution count is a fuzz lane's `runs`
/// where that is a count, and otherwise the sum of each target's `executed` that is a positive
/// integer. A `run.txt` that the selector refuses gives no executed name, and turns a completed
/// lane into `tool failure`, or any lane into `timeout` where the refusal names a cancelled run.
/// A completed fuzz lane with [`selection_args`] has its `run.txt` read through [`Held`] for the
/// selection judgment, and its executed names stay empty.
///
/// # Errors
///
/// `build_receipt` returns a fault where `report.json` or a fuzz lane's `fuzz.json` stands and
/// cannot be read as JSON, where `report.json` holds no object, where an evidence file is a
/// symbolic link, exceeds [`READ_LIMIT`] or is no UTF-8 where its text is read, where the exit
/// code of a lane without [`selection_args`] is no integer, where the inventory lacks a member a
/// rule reads, where a committed file cannot be read, and, as a `ValueError` fault, where
/// `pins.txt` holds more than [`super::shared::PINS_LINES`] lines or more than
/// [`super::shared::PINS_BYTES`] bytes.
pub fn build_receipt(lane: &LaneRun<'_>, evidence: &Path) -> Result<Value, Fault> {
    derived(lane, evidence).map(|(receipt, ..)| receipt)
}

/// `derived` is [`build_receipt`] with, beside the receipt, the names that the lane's run
/// passed under the target that reported each: the names the receipt lists as one sorted list
/// under `executed`, from the same reading of the run. A lane whose receipt lists no executed
/// name gives none. Behind them stand the targets under which the run failed a name, by the
/// selection judge's summaries of that reading, which hold the names of each program's outcome
/// file where the evidence holds such files; a run whose judgment gave no summaries names
/// none.
///
/// # Errors
///
/// The faults of [`build_receipt`].
pub(super) fn derived(
    lane: &LaneRun<'_>,
    evidence: &Path,
) -> Result<(Value, Passed, Vec<Text>), Fault> {
    let (job, module) = (lane.job, lane.module);
    let fuzz = declared_lanes(lane.inventory, false)?.contains(job);
    let report_path = named(evidence, "report.json");
    // The saved report is read once, through the record of the evidence's reads: the receipt
    // takes the report's verdict and module from the bytes whose digest it binds.
    let mut held = Held::new(evidence);
    let report = match held.bytes("report.json")? {
        None => None,
        Some(bytes) => match json_of(&report_path, &bytes, NUMBER_BYTES, json::try_parse)? {
            Value::Object(report) => Some(report),
            Value::Null => None,
            _ => {
                return Err(Fault::new(
                    "Crash",
                    text!(report_path, " holds no JSON object"),
                ));
            }
        },
    };
    if matches!(job.to_str(), Some("workspace" | "loom" | "tlc"))
        && let Some(record) = held.bytes(COMMIT_RECORD)?
        && let Some(stated) = other_commit(&record, lane.revision.as_bytes())
    {
        let reason = text!(
            "the evidence's ",
            COMMIT_RECORD,
            " holds ",
            stated,
            ", and the receipt's revision is ",
            lane.revision.repr(),
            ": the lane ran on another commit than the receipt would name"
        );
        return Err(Fault::new("Refusal", reason));
    }
    let exit_text = held.text("exit.txt")?;
    let cfg_args = selection_args(lane.inventory, job, module)?;
    let exit_code = match &exit_text {
        Some(text) if cfg_args.is_none() || is_exit_code(text) => Some(integer(text)?),
        _ => None,
    };
    let failure = held.text("failure.txt")?.map(Text::from);
    let mut run = if fuzz {
        None
    } else {
        held.selected("run.txt")?
    };
    let (mut completion, mut detail) = if fuzz {
        let rows = fuzz_rows(lane.inventory, job)?;
        let mut logs = FuzzLogs {
            held: &mut held,
            keep: cfg_args.is_some(),
            frame: None,
        };
        let (failure, exit_code) = (failure.as_ref(), exit_code.as_ref());
        let (completion, detail) =
            fuzz_completion_through(evidence, &mut logs, failure, exit_code, rows)?;
        if completion == Completion::Completed {
            let path = named(evidence, "run.txt");
            run = logs.frame.map(|bytes| selector::read_bytes(path, bytes));
        }
        (completion, detail.map_or(Value::Null, Value::String))
    } else {
        test_completion(
            run.is_some(),
            failure.as_ref(),
            report.as_ref(),
            exit_code.as_ref(),
        )?
    };
    let judged = match &cfg_args {
        Some(cfg_args) if completion == Completion::Completed => Some(judged_selection(
            lane.top,
            cfg_args,
            &mut held,
            run.as_ref(),
            exit_text.as_deref(),
        )?),
        _ => None,
    };
    let empty = Object::new();
    let basis = match &judged {
        Some(judged) => judged.report.as_ref().unwrap_or(&empty),
        None => report.as_ref().unwrap_or(&empty),
    };
    let (mut passed, mut failed, mut failing) = (Passed::new(), Vec::new(), Vec::new());
    let mut executions = Integer::from(0u64);
    if fuzz {
        let path = named(evidence, "fuzz.json");
        if ownership::status(&path)?.is_some()
            && let Some(runs) = dict_of(&read_json(&path)?).get("runs")
            && count(runs).is_some()
            && let Value::Integer(runs) = runs
        {
            executions = runs.clone();
        }
    } else if let Some(run) = &run {
        let names = match judged.as_ref().and_then(|judged| judged.summaries.as_ref()) {
            Some(summaries) => {
                let (names, targets) = ran(summaries)?;
                failing = targets;
                Ok(names)
            }
            None => parsed_run(run)?,
        };
        match names {
            Ok(names) => (passed, failed) = names,
            Err(refusal) if refusal.starts_with(&Text::from(CANCELLED)) => {
                (completion, detail) = (Completion::Timeout, Value::String(refusal));
            }
            Err(refusal) if completion == Completion::Completed => {
                (completion, detail) = (Completion::ToolFailure, Value::String(refusal));
            }
            Err(_) => {}
        }
        let targets = dict_of(basis.get("targets").unwrap_or(&Value::Null));
        let counts: Vec<&Integer> = targets
            .iter()
            .filter_map(|(_, counts)| match counts {
                Value::Object(counts) => counts.get("executed"),
                _ => None,
            })
            .filter(|count| positive(count))
            .filter_map(|count| match count {
                Value::Integer(count) => Some(count),
                _ => None,
            })
            .collect();
        executions = Integer::sum(counts)
            .ok_or_else(|| Fault::new("MemoryError", "the sum of the targets' executions"))?;
    }
    let mut executed: Vec<Text> = passed.iter().flat_map(|(_, names)| names.clone()).collect();
    executed.sort();
    failed.sort();
    let pins = match held.text("pins.txt")? {
        Some(pins) => pin_lines(&pins, false, |bound| {
            let path = named(evidence, "pins.txt");
            Fault::new("ValueError", text!(path, ": it holds ", bound))
        })?
        .into_iter()
        .map(Value::String)
        .collect(),
        None => Vec::new(),
    };
    if *job == "loom" {
        held.digest("loom-env.txt")?;
    }
    let qualified = match job.to_str() {
        Some(job) if ENVELOPED.contains(&job) => Some(held.record("qualified.json")?),
        _ => None,
    };
    let guest = match job.to_str() {
        Some("qemu") => Some(held.record("guest.json")?),
        _ => None,
    };
    let inputs = digests(lane, &mut held, fuzz)?;
    let name = match (job.to_str(), module) {
        (Some("loom"), Some(module)) => text!("loom ", module),
        (Some("loom"), None) => Text::from("loom None"),
        _ => job.clone(),
    };
    let held = |members: &Object, name: &str| members.get(name).cloned().unwrap_or(Value::Null);
    let credited =
        |members: &Object| Value::Bool(members.get("credited").is_some_and(python::truthy));
    let mut selection = Object::new();
    selection.insert("credited", credited(basis));
    for field in ["reason", "cfg", "module"] {
        selection.insert(field, held(basis, field));
    }
    if let Some(judged) = &judged {
        let saved = report.as_ref().unwrap_or(&empty);
        let differs = judged.report.as_ref().map_or_else(Vec::new, |judged| {
            VERDICT_FIELDS
                .into_iter()
                .filter(|name| !same_json(&held(judged, name), &held(saved, name)))
                .map(|name| Value::String(name.into()))
                .collect()
        });
        let unbound = judged.unbound.iter().cloned().map(Value::String).collect();
        selection.insert("unbound", Value::Array(unbound));
        let mut verdict = Object::new();
        verdict.insert("credited", credited(saved));
        verdict.insert("reason", held(saved, "reason"));
        verdict.insert("differs", Value::Array(differs));
        selection.insert("report", Value::Object(verdict));
    }
    let texts = |names: Vec<Text>| Value::Array(names.into_iter().map(Value::String).collect());
    let mut receipt = Object::new();
    if let Some(qualified) = qualified {
        receipt.insert("qualified", qualified);
    }
    if let Some(guest) = guest {
        receipt.insert("guest", guest);
    }
    if *job == "miri" {
        let controls = member(member(lane.inventory, "miri")?, "controls")?;
        receipt.insert("controls", Value::Array(control_runs(evidence, controls)?));
    }
    receipt.insert("job", Value::String(job.clone()));
    receipt.insert("module", module.cloned().map_or(Value::Null, Value::String));
    receipt.insert("lane", Value::String(name.clone()));
    receipt.insert("revision", Value::String(lane.revision.clone()));
    receipt.insert("inputs", Value::Object(inputs));
    let mut tool = Object::new();
    let tool_name = if fuzz {
        "cargo fuzz"
    } else {
        tool_of(job.to_str().unwrap_or_default())
    };
    tool.insert("name", Value::String(tool_name.into()));
    tool.insert("provenance", Value::Array(pins));
    receipt.insert("tool", Value::Object(tool));
    let assumed = assumptions(job.to_str().unwrap_or_default());
    receipt.insert(
        "assumptions",
        Value::Array(
            assumed
                .iter()
                .map(|words| Value::String((*words).into()))
                .collect(),
        ),
    );
    let mut bounds = Object::new();
    bounds.insert(
        "targets",
        basis
            .get("targets")
            .cloned()
            .unwrap_or_else(|| Value::Object(Object::new())),
    );
    bounds.insert("exit", exit_code.map_or(Value::Null, Value::Integer));
    receipt.insert("bounds", Value::Object(bounds));
    receipt.insert("completion", Value::String(completion.word().into()));
    let violation = if completion == Completion::Violation {
        detail.clone()
    } else {
        Value::Null
    };
    receipt.insert("violation", violation);
    receipt.insert("detail", detail);
    receipt.insert("selection", Value::Object(selection));
    receipt.insert("executions", Value::Integer(executions));
    receipt.insert("executed", texts(executed));
    receipt.insert("failed", texts(failed));
    receipt.insert(
        "replay",
        Value::String(text!("bash scripts/rust-lane.sh ", name)),
    );
    receipt.insert("ci", Value::Object(lane.ci.clone()));
    Ok((Value::Object(receipt), passed, failing))
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
