//! [`lane_command`] serves `receipt` and `credit`: it writes or imports a lane's receipt, judges
//! the catalog's records of the lane against it, and reports the judgment. The workspace lane's
//! bounds come from `scripts/rust-lane.sh`, so the verifier applies the lane's own bounds.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::admit::{Checkout, INVENTORY, crashed, quint_blocks};
use super::checker::{Checker, CheckerJudges, checker_inputs, derive_checker_receipt};
use super::contract::{confined, git_ended};
use super::credit::{Lane, Refused, Workspace, blocked_lines, credit};
use super::evidence::read_committed;
use super::fault::Fault;
use super::lane_evidence::lane_evidence;
use super::receipt::{COMMITTED, LaneRun, Passed, ci_of, derived};
use super::records::{MALFORMED, absent, failing, keyed, records_of};
use super::report::{Output, Refusal, TOOL};
use super::saved::{open_evidence, receipt_report, save_receipt};
use super::shapes::{ID_CHARS, receipt_shape_gap};
use super::shared::{
    Crash, Link, READ_LIMIT, cut, dict_of, line_cut, open_nowait, read_json, same_json, spelled,
};
use super::starts::{REJUDGE, Starts};
use super::unheld::{
    LAB_CASES, LANE_SCRIPT, MOUNT_CASE, case_lines, listed_cases, passed_once, repeated,
};
use super::values::said;
use super::workspace::bound_bytes;
use crate::args::Values;
use crate::classes::compiled;
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Text, Value};
use crate::plants::files::strerror;
use crate::text::text;
use crate::{hit_gate, python};

/// An end line: the line the lane appends to a log of listed cases behind the last of the
/// commands the line speaks for, which stands there only where each of them returned 0.
struct End {
    /// How an end line opens, whatever it says of the commands.
    opening: &'static str,
    /// The line the lane writes.
    line: &'static str,
    /// Where the lane writes the line, in a gap of the log.
    written: &'static str,
}

/// A list of cases of the lane script with the evidence file that holds the output of the
/// cases' run, and the words by which a gap names the two.
struct Listed {
    /// The script's variable that lists the cases.
    list: &'static str,
    /// The evidence file that holds the output of the cases' run.
    log: &'static str,
    /// What a script with no declaration of the list lacks, in the gap of such a script.
    undeclared: &'static str,
    /// Where the lane runs the cases, in a gap of the log.
    place: &'static str,
    /// The end line of the log, where the lane writes one.
    end: Option<End>,
}

/// The cases that mount, which the lane runs outside the hold.
const MOUNTED: Listed = Listed {
    list: MOUNT_CASE,
    log: "unheld.txt",
    undeclared: "the case",
    place: "outside the hold",
    end: None,
};

/// The owner binary's lab cases, which the lane runs in its lab step. Behind the last of its lab
/// commands, the lane case's probe `lab-refused-empty`, the lane appends to the log that each of
/// them returned 0.
const LAB: Listed = Listed {
    list: LAB_CASES,
    log: "lab-test.txt",
    undeclared: "the cases",
    place: "in the lab step",
    end: Some(End {
        opening: "lab commands ended",
        line: "lab commands ended: every command returned 0",
        written: "behind the last of its lab commands",
    }),
};

const MALFORMED_LISTED: usize = 100;

/// The words, behind the log's name, by which [`listed_gap`] opens the gap of a log whose bytes
/// it cannot read: the evidence holds no bytes of a digest the receipt names for the log, or
/// the bound bytes are no UTF-8.
pub(super) const UNREAD_RUN: &str = " cannot be read for the run of ";

static CONTRACT_CASE: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?m)^CONTRACT_CASE=(\S+)$"));
static PEAK_MIB: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?m)^LIBRARY_PEAK_MIB=(\d+)\r?$"));
static TREE_MIB: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?m)^LIBRARY_TREE_PEAK_MIB=(\d+)\r?$"));
static PROCESSES: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?m)^UNIT_TEST_PROCESSES=\(([^()]*)\)$"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| compiled(r"'([^']+)'"));
static LISTED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^[ \t\n]*(?:'[^'\r]+'(?:[ \t\n]+'[^'\r]+')*[ \t\n]*)?$"));
const SETTINGS: [&str; 6] = [
    "CONTRACT_CASE",
    "LAB_CASES",
    "LIBRARY_PEAK_MIB",
    "LIBRARY_TREE_PEAK_MIB",
    "MOUNT_CASE",
    "UNIT_TEST_PROCESSES",
];

fn assigned(script: &str, name: &str) -> usize {
    let assigns = |line: &str, at: usize| {
        let part = |c: char| c == '_' || c == '$' || c.is_ascii_alphanumeric();
        let behind = &line[at + name.len()..];
        let writes = |tail: &str| tail.starts_with('=') || tail.starts_with("+=");
        let listed = behind
            .strip_prefix("[@]")
            .or_else(|| behind.strip_prefix("[*]"));
        let element = match listed {
            Some(tail) => writes(tail),
            None => behind.starts_with('[') && (behind.contains("]=") || behind.contains("]+=")),
        };
        !line[..at].ends_with(part) && (element || writes(behind))
    };
    script
        .lines()
        .map(|line| line.trim_start_matches([' ', '\t']))
        .filter(|line| !line.starts_with('#'))
        .filter(|line| line.match_indices(name).any(|(at, _)| assigns(line, at)))
        .count()
}

/// The workspace lane's protocol contract case, its bound on a library test process's peak and
/// the patterns of those processes, as `scripts/rust-lane.sh` declares them.
struct Bounds {
    contract_case: String,
    peak_mib: Integer,
    tree_mib: Option<Integer>,
    processes: Vec<OsString>,
    script: String,
}

fn bounds(top: &Path) -> Result<Bounds, Fault> {
    let path = spelled(&top.join(LANE_SCRIPT));
    let read = read_committed(&path, READ_LIMIT).and_then(|bytes| {
        String::from_utf8(bytes).map_err(|error| {
            Fault::new("UnicodeDecodeError", text!(*path, ": ", error.to_string()))
        })
    })?;
    let script = read.as_str();
    let missing = |name: &str| {
        Fault::new(
            "AttributeError",
            format!("{LANE_SCRIPT} declares no {name}"),
        )
    };
    for name in SETTINGS {
        let lines = assigned(script, name);
        if lines > 1 {
            return Err(Fault::new(
                "AttributeError",
                format!("{LANE_SCRIPT} assigns {name} on {lines} lines"),
            ));
        }
    }
    let contract_case = CONTRACT_CASE
        .captures(script)
        .ok_or_else(|| missing("CONTRACT_CASE"))?[1]
        .to_owned();
    let peak = PEAK_MIB
        .captures(script)
        .ok_or_else(|| missing("LIBRARY_PEAK_MIB"))?;
    let peak_mib = python::decimal(&peak[1]).map_err(|reason| Fault::new("ValueError", reason))?;
    let tree_mib = TREE_MIB
        .captures(script)
        .map(|tree| python::decimal(&tree[1]))
        .transpose()
        .map_err(|reason| Fault::new("ValueError", reason))?;
    let listed = PROCESSES
        .captures(script)
        .ok_or_else(|| missing("UNIT_TEST_PROCESSES"))?;
    if !LISTED.is_match(&listed[1]) {
        return Err(Fault::new(
            "ValueError",
            format!(
                "{LANE_SCRIPT} lists UNIT_TEST_PROCESSES in another form than patterns in single \
                 quotes parted by spaces, tabs or line feeds"
            ),
        ));
    }
    let processes = QUOTED
        .captures_iter(&listed[1])
        .map(|found| OsString::from(&found[1]))
        .collect();
    Ok(Bounds {
        contract_case,
        peak_mib,
        tree_mib,
        processes,
        script: read,
    })
}

/// `listed_gap` returns `None` when `inputs` binds the log of `listed` in `evidence`, the
/// file's lines that match the selection judge's `STARTED` are, in any order, one
/// `test <case> ... ok` for each case of the list of `listed` in `script` and no other line, and,
/// where `listed` holds an end line, the one line of the file that opens as an end line does is
/// that line and the file's last, with one line feed behind it. A gap
/// identifies why the evidence fails to establish those passes where the lane runs the cases: a
/// script that declares no such list or lists a case twice, a log that the receipt does not bind
/// or that is no UTF-8, a case's line that is absent, that stands twice or that states another
/// outcome, a line of a case the declaration does not list, and, behind the cases' lines, an end
/// line that is absent, that stands twice, that says another thing of the commands or that
/// another line follows.
fn listed_gap(
    listed: &Listed,
    script: &str,
    evidence: &Path,
    inputs: &Value,
) -> Result<Option<Text>, Fault> {
    let (list, log, place) = (listed.list, listed.log, listed.place);
    let Some(cases) = listed_cases(script, list) else {
        return Ok(Some(text!(
            "scripts/rust-lane.sh names no ",
            list,
            ", ",
            listed.undeclared,
            " ",
            log,
            " holds the run of"
        )));
    };
    if let Some(case) = repeated(&cases) {
        return Ok(Some(text!(
            "scripts/rust-lane.sh lists ",
            case,
            " twice in ",
            list,
            ", the cases ",
            log,
            " holds the run of"
        )));
    }
    let named = cases.join(" and of ");
    let Some(data) = bound_bytes(evidence, inputs, log)? else {
        return Ok(Some(text!(
            log,
            UNREAD_RUN,
            named.as_str(),
            " ",
            place,
            ": the evidence holds no bytes of a digest the receipt names for it"
        )));
    };
    let text = match String::from_utf8(data) {
        Ok(text) => text,
        Err(error) => {
            let reason = decoded(error.as_bytes(), error.utf8_error());
            return Ok(Some(text!(
                log,
                UNREAD_RUN,
                named.as_str(),
                " ",
                place,
                ": ",
                reason
            )));
        }
    };
    let found: Vec<&str> = case_lines(&text).collect();
    if found.len() != cases.len() || !cases.iter().all(|case| passed_once(&text, case)) {
        let lines = found
            .into_iter()
            .map(|line| Value::String(Text::from(line)))
            .collect();
        return Ok(Some(text!(
            log,
            " holds the case lines ",
            python::repr_3_9(&Value::Array(lines)),
            ", not the one passing run of ",
            named.as_str(),
            " ",
            place
        )));
    }
    let Some(end) = &listed.end else {
        return Ok(None);
    };
    let ends: Vec<&str> = (text.split('\n'))
        .filter(|line| line.starts_with(end.opening))
        .collect();
    let last = text
        .strip_suffix('\n')
        .and_then(|held| held.rsplit('\n').next());
    if ends == [end.line] && last == Some(end.line) {
        return Ok(None);
    }
    let lines = ends
        .into_iter()
        .map(|line| Value::String(Text::from(line)))
        .collect();
    Ok(Some(text!(
        log,
        " holds the end lines ",
        python::repr_3_9(&Value::Array(lines)),
        ", not the one line ",
        python::repr_3_9(&Value::String(Text::from(end.line))),
        " as its last, which the lane writes ",
        end.written
    )))
}

fn decoded(bytes: &[u8], error: std::str::Utf8Error) -> String {
    let at = error.valid_up_to();
    let byte = bytes.get(at).copied().unwrap_or_default();
    let start = matches!(byte, 0x80..=0xbf | 0xc0 | 0xc1 | 0xf5..=0xff);
    match error.error_len() {
        None if bytes.len() - at > 1 => format!(
            "'utf-8' codec can't decode bytes in position {at}-{}: unexpected end of data",
            bytes.len() - 1
        ),
        None => format!(
            "'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: unexpected end of data"
        ),
        Some(_) if start => format!(
            "'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: invalid start byte"
        ),
        Some(_) => format!(
            "'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: invalid continuation byte"
        ),
    }
}

fn refusal(refused: hit_gate::Refusal) -> Fault {
    Fault::new("Refusal", refused.sentence().clone())
}

fn unbound(reason: impl Into<Text>) -> Refused {
    Refused {
        code: "unbound-input",
        record: Value::Null,
        reason: Value::String(reason.into()),
    }
}

fn lane_cfg(job: &str, qualified: &[Text]) -> Option<&'static str> {
    match job {
        _ if qualified.iter().any(|lane| *lane == job) => Some("qualified"),
        "workspace" => Some("ordinary"),
        "loom" => Some("loom"),
        "miri" => Some("miri"),
        "sweep" => Some("miri-sweep"),
        "asan" => Some("asan"),
        "qemu" => Some("qemu"),
        _ => None,
    }
}

fn without_ci(receipt: &Value) -> Value {
    match receipt {
        Value::Object(members) => {
            let mut kept = Object::new();
            for (name, value) in members.iter().filter(|(name, _)| *name != "ci") {
                kept.insert(name.clone(), value.clone());
            }
            Value::Object(kept)
        }
        other => other.clone(),
    }
}

fn with_ci(derived: &Value, imported: &Value) -> Value {
    let mut joined = Object::new();
    if let Value::Object(members) = derived {
        for (name, value) in members.iter() {
            joined.insert(name.clone(), value.clone());
        }
    }
    let ci = match imported {
        Value::Object(members) => members.get("ci").map(dict_of),
        _ => None,
    };
    joined.insert(
        "ci",
        Value::Object(ci.map_or_else(Object::new, Cow::into_owned)),
    );
    Value::Object(joined)
}

fn git_revision(top: &Path, environ: &Environ) -> Result<Text, Fault> {
    let environ = confined(top, environ)?;
    let run = git_ended(top, &environ, &["rev-parse", "HEAD"].map(OsStr::new))?;
    if !run.status.success() {
        let code = python::returncode(run.status);
        return Err(Fault::new(
            "Crash",
            format!(
                "git rev-parse failed: Command '['git', '-C', {}, 'rev-parse', 'HEAD']' returned non-zero exit status {code}.",
                python::repr_3_9(&Value::String(Text::from_os(top.as_os_str())))
            ),
        ));
    }
    Ok(Text::from(String::from_utf8_lossy(&run.stdout).trim()))
}

/// `imported` reads the receipt at `path` once, through [`unlinked`], parses the bytes as UTF-8
/// JSON, and returns the parsed receipt with the SHA-256 of those bytes.
///
/// # Errors
///
/// `imported` returns the refusals of [`unlinked`], a symbolic link's among them, and the crash
/// `unreadable <path>: <reason>` where UTF-8 decoding or JSON parsing fails, and where the
/// parser's allocator refuses a reservation, with the reason
/// `<count> more bytes do not fit in memory`, as a crash of [`Crash::no_room`].
fn imported(path: &OsStr) -> Result<(Value, String), Fault> {
    let sentence = |reason: String| unreadable(path, &reason);
    let bytes = unlinked(path)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| Fault::from(Crash::new(sentence(decoded(&bytes, error)))))?;
    let parsed = json::try_parse(text)
        .map_err(|unfit| Fault::from(Crash::no_room(sentence(unfit.to_string()))))?;
    let parsed = parsed.map_err(|error| Crash::new(sentence(error.to_string())))?;
    Ok((parsed, python::hexdigest(&bytes)))
}

/// The sentence of a receipt at `path` that is not read, for `reason`.
fn unreadable(path: &OsStr, reason: &str) -> Text {
    text!("unreadable ", Text::from_os(path), ": ", reason)
}

/// What [`imported`] reads, as its refusals name it.
const IMPORTED: &str = "the imported receipt";

/// `unlinked` is the bytes of the file at `path`, read by [`hit_gate::read_open`] from the one
/// open that takes no symbolic link at the path's last component: no look at the entry stands ahead
/// of that open, behind which a link could be put there. A link at a directory above it is followed.
///
/// # Errors
///
/// The crash `unreadable <path>: <reason>` for a path whose entry cannot be looked up, as where none
/// stands there; the refusal of a symbolic link, of a file that cannot be opened, and each of
/// [`hit_gate::read_open`].
fn unlinked(path: &OsStr) -> Result<Vec<u8>, Fault> {
    let shown = Text::from_os(path).repr();
    let refused = |why: Text| Fault::new("Refusal", text!(IMPORTED, " ", shown, why));
    let opened = open_nowait(Path::new(path), Link::Refused);
    let file = opened.map_err(|failed| match std::fs::symlink_metadata(path) {
        Err(error) => {
            let reason = super::shared::system(&error, Some(&shown));
            Fault::from(Crash::new(unreadable(path, &reason)))
        }
        Ok(found) if found.is_symlink() => refused(" is a symbolic link".into()),
        Ok(_) => refused(text!(" is unreadable: ", strerror(&failed))),
    })?;
    let (path, form, what) = (Path::new(path), hit_gate::Form::Text, Text::from(IMPORTED));
    hit_gate::read_open(file, path, form, &what, None).map_err(refusal)
}

type Asked = (String, Text, Option<Text>, PathBuf, Option<OsString>, bool);

fn request(values: &Values) -> Option<Asked> {
    Some((
        values.get("command")?.to_str()?.to_owned(),
        Text::from_os(values.get("--job")?),
        values.get("--module").map(Text::from_os),
        PathBuf::from(values.get("--evidence")?),
        values
            .get("--receipt")
            .filter(|receipt| !receipt.is_empty())
            .map(OsStr::to_owned),
        values.flag("--read-only"),
    ))
}

fn relative(top: &Path, path: &Path) -> Text {
    Text::from_os(path.strip_prefix(top).unwrap_or(path).as_os_str())
}

pub(super) struct Judged {
    pub records: Vec<Value>,
    pub refusals: Vec<Refused>,
    pub receipt: Value,
    /// The SHA-256 of the receipt file that the judgment imported, of the bytes it parsed,
    /// whatever the judgment then held against that receipt, and `None` where it was given no
    /// receipt to import.
    pub imported_sha256: Option<String>,
    /// The names the lane's run passed, each list under the target that reported it, as the
    /// receipt derived from the evidence beside an imported one reads them. The receipt
    /// itself lists the names under no target. Empty where the judgment derived no such
    /// receipt: with no receipt path, for a checker's lane and for the barrier scan.
    pub passed: Passed,
    /// The targets under which the lane's run failed a name, by the same reading.
    pub failed: Vec<Text>,
    /// The evidence directory that the judgment read.
    pub evidence: PathBuf,
}

/// `judged` derives or imports the lane's receipt and credits the lane's records from it, in
/// this order:
///
/// 1. It opens the evidence directory, for writing unless the lane is read-only.
/// 2. It reads the inventory and takes the lane's evidence files from it.
/// 3. With a receipt path it imports that receipt and adds one refusal for each way the receipt
///    differs from the one derived from the evidence; with none it derives the receipt and saves
///    it. The command `receipt` returns here with the receipt alone.
/// 4. It returns the refusals of `admission` where that holds any, and the barrier scan's
///    refusals for the job `barriers`.
/// 5. Otherwise it credits the records through [`credited`] over the receipt. Where the credit of
///    an imported receipt that differs from the derived one faults with a class other than
///    `Refusal`, it credits the derived receipt in its place. A fault of
///    [`Fault::found_no_room`] is no such fault: it says nothing of the imported receipt, so
///    `judged` returns it and credits nothing in its place.
pub(super) fn judged(
    checkout: &Checkout<'_>,
    lane: (&str, &Text, Option<&Text>, &Path, Option<&OsStr>, bool),
    admission: Vec<Refused>,
    revision: &Text,
    environ: &Environ,
) -> Result<Judged, Fault> {
    let (command, job, module, evidence, receipt_path, read_only) = lane;
    let top = checkout.top;
    let starts = Starts::own(top);
    let word = job.to_str().unwrap_or_default();
    let ci = ci_of(|name| environ::get(environ, name).cloned());
    let run = LaneRun {
        top,
        inventory: &checkout.inventory,
        job,
        module,
        revision,
        ci: &ci,
    };
    open_evidence(evidence, !read_only)?;
    let callers = |names: &[Text]| super::barrier::callers_gaps(&starts, evidence, names);
    let raw = read_json(&spelled(&top.join(INVENTORY)))?;
    let lane_files = lane_evidence(&raw, job, &[])?;
    let checker = Checker::of(word);
    let mut imported_refusals = Vec::new();
    let mut scanned = Vec::new();
    let mut fallback = None;
    let mut passed = Passed::new();
    let mut failed = Vec::new();
    let mut imported_sha256 = None;
    let receipt = match receipt_path {
        Some(path) => {
            let (mut receipt, digest) = imported(path)?;
            imported_sha256 = Some(digest);
            if let Some(gap) = receipt_shape_gap(&receipt) {
                imported_refusals.push(unbound(text!(
                    "the imported receipt has no receipt's shape: ",
                    gap
                )));
                receipt = Value::Object(Object::new());
            }
            if word == "barriers" {
                let (_, found) = super::barrier::barrier_judgment(
                    top,
                    evidence,
                    revision,
                    Some(&receipt),
                    &callers,
                )?;
                scanned = found;
            } else if checker.is_some() || !lane_files.is_empty() {
                let derived = match checker {
                    Some(checker) => {
                        let revision = revision.to_os();
                        let profile = module.and_then(Text::to_os);
                        let derived = derive_checker_receipt(
                            &starts,
                            REJUDGE,
                            checker,
                            profile.as_deref(),
                            evidence,
                            revision.as_deref(),
                            None,
                        )?;
                        if !derived.reported() {
                            imported_refusals.push(unbound(
                                "report.json differs from the report derived from the evidence",
                            ));
                        }
                        derived.into_receipt()
                    }
                    None => {
                        let (receipt, by_target, failing) = derived(&run, evidence)?;
                        (passed, failed) = (by_target, failing);
                        receipt
                    }
                };
                if !same_json(&without_ci(&receipt), &without_ci(&derived)) {
                    imported_refusals.push(unbound(
                        "the imported receipt differs from the receipt derived from the evidence",
                    ));
                }
                let shaped: Vec<Value> = match (&receipt, &derived) {
                    (Value::Object(held), Value::Object(made)) => held
                        .iter()
                        .filter(|(name, value)| {
                            made.get_text(name).is_some_and(|other| {
                                *value != Value::Null
                                    && *other != Value::Null
                                    && python::type_name(value) != python::type_name(other)
                            })
                        })
                        .map(|(name, _)| Value::String(name.clone()))
                        .collect(),
                    _ => Vec::new(),
                };
                if !shaped.is_empty() {
                    let names = python::repr_3_9(&Value::Array(shaped));
                    imported_refusals.push(unbound(text!(
                        "the imported receipt's ",
                        names,
                        " have another shape than the derived receipt's"
                    )));
                    receipt = with_ci(&derived, &receipt);
                }
                if !imported_refusals.is_empty() {
                    fallback = Some(with_ci(&derived, &receipt));
                }
            }
            receipt
        }
        None => {
            let (receipt, found) = save_receipt(&run, evidence, &callers)?;
            scanned = found;
            receipt
        }
    };
    if command == "receipt" {
        return Ok(Judged {
            records: Vec::new(),
            refusals: Vec::new(),
            receipt,
            imported_sha256,
            passed,
            failed,
            evidence: evidence.to_owned(),
        });
    }
    let (records, refusals) = if !admission.is_empty() || word == "barriers" {
        (
            Vec::new(),
            if admission.is_empty() {
                scanned
            } else {
                admission
            },
        )
    } else {
        let first = credited(checkout, &run, &starts, evidence, &raw, &receipt);
        match (first, fallback) {
            (Ok(judged), _) => judged,
            (Err(fault), Some(derived)) if receipt_path.is_some() && lane_fault(&fault) => {
                credited(checkout, &run, &starts, evidence, &raw, &derived)?
            }
            (Err(fault), _) => return Err(fault),
        }
    };
    let mut all = imported_refusals;
    all.extend(refusals);
    Ok(Judged {
        records,
        refusals: all,
        receipt,
        imported_sha256,
        passed,
        failed,
        evidence: evidence.to_owned(),
    })
}

/// `lane_fault` holds for the faults under which a judgment of an imported receipt falls back
/// to the derived receipt; the caller propagates a `Refusal` and a fault of
/// [`Fault::found_no_room`] unchanged.
fn lane_fault(fault: &Fault) -> bool {
    fault.class() != "Refusal" && !fault.found_no_room()
}

/// `credited` names the lane's committed inputs, its evidence files, its selection cfg and the
/// workspace lane's bounds, and returns the records and refusals of [`credit`] over `receipt`.
fn credited(
    checkout: &Checkout<'_>,
    run: &LaneRun<'_>,
    starts: &Starts,
    evidence: &Path,
    raw: &Value,
    receipt: &Value,
) -> Result<(Vec<Value>, Vec<Refused>), Fault> {
    let top = checkout.top;
    let word = run.job.to_str().unwrap_or_default();
    let mut judges = CheckerJudges::new(starts, REJUDGE);
    let mut committed: Vec<Text> = COMMITTED.iter().map(|name| Text::from(*name)).collect();
    if let Some(checker) = Checker::of(word) {
        committed.extend(
            checker_inputs(starts, REJUDGE, checker, evidence)?
                .iter()
                .map(|path| relative(top, path)),
        );
    }
    let mut profile_files = Vec::new();
    if word == "kani"
        && let Some(module) = run.module
    {
        let declared = super::credit::CheckerAnswers::declaration(&mut judges, "kani")?;
        let profiles = super::values::members(super::values::member(&declared, "profiles")?)?;
        if profiles.get_text(module).is_some() {
            profile_files = judges.evidence_files(module)?.iter().map(said).collect();
        }
    }
    let evidence_files = lane_evidence(raw, run.job, &profile_files)?;
    let bounds = (word == "workspace").then(|| bounds(top)).transpose()?;
    let (processes, unheld, lab): (Vec<&OsStr>, _, _);
    let workspace = match &bounds {
        Some(bounds) => {
            processes = bounds.processes.iter().map(OsString::as_os_str).collect();
            unheld = |evidence: &Path, inputs: &Value| {
                listed_gap(&MOUNTED, &bounds.script, evidence, inputs)
            };
            lab = |evidence: &Path, inputs: &Value| {
                listed_gap(&LAB, &bounds.script, evidence, inputs)
            };
            Some(Workspace {
                contract_case: &bounds.contract_case,
                processes: &processes,
                peak_mib: &bounds.peak_mib,
                tree_mib: bounds.tree_mib.as_ref(),
                unheld_gap: &unheld,
                lab_gap: &lab,
            })
        }
        None => None,
    };
    let lane = Lane {
        job: run.job,
        module: run.module,
        revision: run.revision,
        evidence,
        top,
        committed: &committed,
        evidence_files: &evidence_files,
        cfg: lane_cfg(word, &checkout.qualified),
        qualified: &checkout.qualified,
        fuzz: &checkout.fuzz,
        workspace,
    };
    let (records, refusals) = credit(
        &checkout.catalog,
        receipt,
        &lane,
        &checkout.inventory,
        &mut judges,
    )?;
    Ok((records.into_iter().cloned().collect(), refusals))
}

fn emitted(command: &str, refusals: &[Refused], extra: Object) -> Output {
    let code = u8::from(!refusals.is_empty());
    let mut stderr = String::new();
    for refused in refusals {
        stderr.push_str(&format!(
            "{TOOL}: {}: {}\n",
            refused.code,
            said(&refused.reason)
        ));
    }
    let mut doc = Object::new();
    doc.insert("command", Value::String(command.into()));
    doc.insert("code", Value::Integer(Integer::from(u64::from(code))));
    doc.insert("credited", Value::Bool(code == 0));
    doc.insert(
        "refusals",
        Value::Array(refusals.iter().map(Refused::row).collect()),
    );
    for (key, value) in extra.into_members() {
        doc.insert(key, value);
    }
    Output {
        code,
        stdout: json::line_sorted(&Value::Object(doc)) + "\n",
        stderr,
    }
}

fn summarized(environ: &Environ, lines: &[Text]) -> Result<(), Fault> {
    let Some(path) = environ::get(environ, "GITHUB_STEP_SUMMARY").filter(|path| !path.is_empty())
    else {
        return Ok(());
    };
    let path = Path::new(path);
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .map_err(|error| Fault::system(path, &error))?;
    for line in lines {
        let line = line
            .to_str()
            .ok_or_else(|| Fault::new("UnicodeEncodeError", "a summary line holds a surrogate"))?;
        writeln!(file, "{line}").map_err(|error| Fault::system(path, &error))?;
    }
    Ok(())
}

fn lane_refusal(refusal: Refusal) -> Refused {
    Refused {
        code: refusal.code,
        record: refusal.record,
        reason: Value::String(refusal.reason),
    }
}

/// `admission_refusals` is the refusals of the admission of `checkout`, whose census stages
/// its files under `root`: the process's temporary directory for a lane's command, and the
/// directory that the command `row` checked for its run.
pub(super) fn admission_refusals(
    checkout: &Checkout<'_>,
    root: &Path,
) -> Result<Vec<Refused>, Fault> {
    let (refusals, _) = checkout.admission(root)?;
    Ok(refusals.into_iter().map(lane_refusal).collect())
}

fn listed_refusal(reason: Text, named: &Value) -> Refused {
    let part = match named {
        Value::String(id) => cut(id, ID_CHARS),
        other => line_cut(other, ID_CHARS),
    };
    let Some((shown, more)) = part else {
        return Refused {
            code: MALFORMED,
            record: named.clone(),
            reason: Value::String(reason),
        };
    };
    let reason = text!(
        reason,
        "; the record is named by the first ",
        ID_CHARS,
        " characters of its id, which holds ",
        more,
        " more"
    );
    Refused {
        code: MALFORMED,
        record: Value::String(shown),
        reason: Value::String(reason),
    }
}

/// `malformed_records` lists at most [`MALFORMED_LISTED`] individual shape failures. A catalog
/// object without a `records` member gets one refusal under a null record.
///
/// # Errors
///
/// `malformed_records` returns the fault of [`records_of`].
fn malformed_records(catalog: &Value, fuzz: &[Text]) -> Result<Vec<Refused>, Fault> {
    if let Some(refusal) = absent(catalog)? {
        return Ok(vec![lane_refusal(refusal)]);
    }
    let records = records_of(catalog)?.iter().enumerate();
    let listed = records
        .filter_map(|(index, record)| failing(index, record, fuzz))
        .map(|(problem, named)| (Text::from(problem), named));
    let keyed = keyed(catalog, fuzz).map(|refusal| (refusal.reason, Cow::Owned(refusal.record)));
    let mut failing = keyed.chain(listed);
    let mut refusals: Vec<Refused> = failing
        .by_ref()
        .take(MALFORMED_LISTED)
        .map(|(reason, named)| listed_refusal(reason, &named))
        .collect();
    let more = failing.count();
    if more > 0 {
        let reason = text!(
            MALFORMED_LISTED,
            " malformed records are listed; the catalog's shape rule fails ",
            more,
            " more"
        );
        refusals.push(Refused {
            code: MALFORMED,
            record: Value::Null,
            reason: Value::String(reason),
        });
    }
    Ok(refusals)
}

/// `lane_command` runs the `receipt` or `credit` command `values` selects. `credit --read-only`
/// requires `--receipt` and returns the credit report before the `credit.json` write.
pub(super) fn lane_command(top: &Path, values: &Values, environ: &Environ) -> Output {
    let Some((command, job, module, evidence, receipt, read_only)) = request(values) else {
        return Output::diagnostic(2, String::new());
    };
    let ran = (|| -> Result<Result<Output, String>, Fault> {
        let checkout = Checkout::read(top)?;
        let admission = if command == "receipt" {
            Vec::new()
        } else {
            admission_refusals(&checkout, &std::env::temp_dir())?
        };
        let revision = match values
            .get("--revision")
            .filter(|revision| !revision.is_empty())
        {
            Some(revision) => Text::from_os(revision),
            None => git_revision(top, environ)?,
        };
        if read_only && !(command == "credit" && receipt.is_some()) {
            return Ok(Err(
                "--read-only judges an imported receipt: it needs credit --receipt".into(),
            ));
        }
        let lane = (
            command.as_str(),
            &job,
            module.as_ref(),
            evidence.as_path(),
            receipt.as_deref(),
            read_only,
        );
        let judged = judged(&checkout, lane, admission, &revision, environ)?;
        if command == "receipt" {
            return Ok(Ok(emitted(
                "receipt",
                &[],
                receipt_report(&evidence, &judged.receipt)?,
            )));
        }
        let held = match &judged.receipt {
            Value::Object(held) => Some(held),
            _ => None,
        };
        let get = |name: &str| {
            held.and_then(|held| held.get(name))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mut extra = Object::new();
        extra.insert("job", Value::String(job.clone()));
        extra.insert("module", module.clone().map_or(Value::Null, Value::String));
        let ids = judged
            .records
            .iter()
            .map(|record| super::values::member(record, "id").cloned())
            .collect::<Result<_, _>>()?;
        extra.insert("obligations", Value::Array(ids));
        extra.insert("executions", get("executions"));
        extra.insert("completion", get("completion"));
        let blocked = (job == "quint")
            .then(|| quint_blocks(top, &checkout.catalog, &checkout.fuzz))
            .transpose()?;
        if let Some(blocked) = &blocked {
            extra.insert("blocked", Value::Object(blocked.clone()));
        }
        let unprotected = super::envelope::unprotected(&judged.receipt);
        if let Some(sentence) = unprotected {
            extra.insert("unprotected", Value::String(sentence.into()));
        }
        if read_only {
            return Ok(Ok(emitted("credit", &judged.refusals, extra)));
        }
        let mut written = extra.clone();
        written.insert(
            "refusals",
            Value::Array(judged.refusals.iter().map(Refused::row).collect()),
        );
        let text = json::indented_by_nonfinite(&Value::Object(written), 2) + "\n";
        hit_gate::write_receipt(&super::evidence::named(&evidence, "credit.json"), &text)
            .map_err(refusal)?;
        let lane = match &module {
            Some(module) if !module.is_empty() => text!(job, " ", *module),
            _ => job.clone(),
        };
        let verdict = if judged.refusals.is_empty() {
            text!("credited ", judged.records.len())
        } else {
            let codes: std::collections::BTreeSet<&str> =
                judged.refusals.iter().map(|refused| refused.code).collect();
            let codes: Vec<&str> = codes.into_iter().collect();
            text!(
                "refused ",
                codes.join(" "),
                "; ",
                judged.records.len(),
                " judged"
            )
        };
        let mut lines = vec![text!("- obligations for ", lane, ": ", verdict)];
        if let Some(sentence) = unprotected {
            lines.push(text!("- ", lane, ": ", sentence));
        }
        if let Some(blocked) = &blocked {
            lines.extend(blocked_lines(blocked)?);
        }
        summarized(environ, &lines)?;
        Ok(Ok(emitted("credit", &judged.refusals, extra)))
    })();
    match ran {
        Ok(Ok(output)) => output,
        Ok(Err(usage)) => super::arguments::refused(usage),
        Err(fault) => crashed(&command, &fault, String::new()),
    }
}

/// `Rejudges` answers the aggregate's second judgment of a lane from this checkout: the
/// catalog's malformed records by [`malformed_records`] over the catalog that credit reads, a
/// checker lane's receipt by its judge's `derive`, and the lane's credit by [`credit`] with an
/// empty `LaneRun::ci` object. The first call of `malformed_records` or `credit` reads the
/// checkout's committed inputs, and later calls of either method reuse the cached result. A
/// checkout whose committed inputs cannot be read answers the malformed records and every
/// credit with that fault.
pub(super) struct Rejudges<'a> {
    top: &'a Path,
    checkout: OnceCell<Result<Checkout<'a>, Fault>>,
    starts: Starts,
}

impl<'a> Rejudges<'a> {
    pub(super) fn new(top: &'a Path) -> Self {
        Self {
            top,
            checkout: OnceCell::new(),
            starts: Starts::own(top),
        }
    }

    fn checkout(&self) -> Result<&Checkout<'a>, Fault> {
        let read = self.checkout.get_or_init(|| Checkout::read(self.top));
        read.as_ref().map_err(Clone::clone)
    }
}

impl super::rejudge::LaneJudges for Rejudges<'_> {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        let checkout = self.checkout()?;
        malformed_records(&checkout.catalog, &checkout.fuzz)
    }

    fn derive(
        &self,
        checker: &Checker,
        module: Option<&Text>,
        evidence: &Path,
        revision: &Text,
        run: &super::checker::Run,
    ) -> Result<(Value, bool), Crash> {
        let profile = module.and_then(Text::to_os);
        let revision = revision.to_os();
        let derived = derive_checker_receipt(
            &self.starts,
            REJUDGE,
            checker,
            profile.as_deref(),
            evidence,
            revision.as_deref(),
            Some(run),
        )?;
        let reported = derived.reported();
        Ok((derived.into_receipt(), reported))
    }

    fn credit(
        &self,
        receipt: &Value,
        job: &Text,
        module: Option<&Text>,
        revision: &Text,
        evidence: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        let checkout = self.checkout()?;
        let ci = Object::new();
        let run = LaneRun {
            top: checkout.top,
            inventory: &checkout.inventory,
            job,
            module,
            revision,
            ci: &ci,
        };
        let raw = read_json(&spelled(&checkout.top.join(INVENTORY)))?;
        let (_, refusals) = credited(checkout, &run, &self.starts, evidence, &raw, receipt)?;
        Ok(refusals)
    }
}

/// The judges `child` builds read the checkout at their first judgment, so that read runs under
/// the address-space bound [`serve_child`](super::children::serve_child) sets.
pub fn child(top: &Path, args: &[OsString], out: &mut dyn std::io::Write) -> u8 {
    let judges = Rejudges::new(top);
    super::children::serve_child(top, args, &Starts::own(top), &judges, out)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "commit_tests.rs"]
mod commit_tests;
