//! [`credit`] judges the records the obligation catalog holds for one lane against the lane's
//! receipt and its evidence directory, and returns the records judged with every refusal in the
//! order of its rules. `credit` credits the lane when every rule passes: the receipt is of the
//! expected revision and lane, binds each committed and declared input by the digest of the
//! bytes that stand in the checkout and the evidence, completed with a credited selection, names
//! its tool provenance, counts executions, and holds an `ok` outcome for each test and control
//! of each record.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;

use super::admit::quint_withheld;
use super::checker::PROFILED;
use super::completion::Completion;
use super::controls::control_gaps;
use super::envelope::{
    ARCHIVE_ROWS, Executed, console_gaps, evidence_text, filled, get, iterated, namespace_ids,
    qualification_gaps, shown,
};
use super::evidence::{opened, read_or_none};
use super::fault::Fault;
use super::lane_end::end_gap;
use super::peak::{peak_gap, run_gap};
use super::receipt::recorded_commit;
use super::shared::{QUOTED, READ_LIMIT, cut, cut_note, line_cut, pin_lines};
use super::values::{items, key, member, members, said};
use super::workspace::{bound_bytes, contract_passed, raw_gaps};
use crate::json::{Integer, Object, Text, Value};
use crate::qualified_envelope::{Domain, archive_rows_gap};
use crate::text::text;
use crate::{python, tla_check};

/// The evidence a Quint receipt binds where it binds the shard record of a join.
const QUINT_JOIN: [&str; 3] = ["report.json", "pins.txt", "quint-shards.json"];

const UNBOUND_CONSOLE: &str = "run.txt is missing or differs from the digest the receipt binds";
const UNREAD_BOUNDS: &str = "the workspace lane is credited with no bounds of scripts/rust-lane.sh";
/// The words, ahead of the name, of the refusal of a required name for which a receipt's
/// `inputs` hold no digest.
pub(super) const UNBOUND_DIGEST: &str = "the receipt binds no digest for ";
/// The words, behind the contract case's name, of the refusal of a completed workspace
/// receipt that binds no `contract.txt` with a passing line of that case.
pub(super) const NO_CONTRACT_LINE: &str =
    " has no passing line in the contract.txt the receipt binds";

/// `CheckerAnswers` supplies a checker judge's answers to [`credit`]. Each method returns a
/// [`Fault`] where the judge refuses or a source it needs cannot be read, and `credit` returns
/// that fault.
pub trait CheckerAnswers {
    /// `declaration` returns the committed declaration of the checker `job`, and for Kani that
    /// declaration with its band families expanded into harnesses.
    fn declaration(&mut self, job: &str) -> Result<Value, Fault>;
    /// `profile_cases` returns the names of the cases that a run of `job` under the profile
    /// `module` judges, by the declaration `expected`.
    fn profile_cases(
        &mut self,
        job: &str,
        expected: &Value,
        module: &Text,
    ) -> Result<Vec<Value>, Fault>;
}

/// `CasesGap` returns why the bytes of one of the workspace lane's two outputs of listed cases
/// that the receipt's `inputs` bind in the evidence directory do not show the one passing run of
/// each case of the output's list and, for the lab step's output, the lane's end line behind those
/// runs, or `None` where they do.
pub type CasesGap<'a> = &'a dyn Fn(&Path, &Value) -> Result<Option<Text>, Fault>;

/// The workspace lane's bounds, as the lane script declares them.
#[derive(Clone, Copy)]
pub struct Workspace<'a> {
    /// The protocol contract case whose passing line `contract.txt` must hold.
    pub contract_case: &'a str,
    /// The patterns of the library's test processes, in the lane's order.
    pub processes: &'a [&'a OsStr],
    /// The most MiB a library test process may peak at.
    pub peak_mib: &'a Integer,
    /// `tree_mib` bounds a library test process's tree in MiB.
    pub tree_mib: Option<&'a Integer>,
    /// The gap of `unheld.txt`, the run of the cases that mount outside the hold.
    pub unheld_gap: CasesGap<'a>,
    /// The gap of `lab-test.txt`, the run of the owner binary's lab cases in the lab step with
    /// the line behind it by which the lane says that each of its lab commands returned 0.
    pub lab_gap: CasesGap<'a>,
}

#[derive(Clone, Copy)]
pub struct Lane<'a> {
    pub job: &'a Text,
    /// Loom lanes use the Loom module, checker lanes use the checker profile, and other lanes
    /// use `None`.
    pub module: Option<&'a Text>,
    pub revision: &'a Text,
    pub evidence: &'a Path,
    /// The top level of the checkout, which holds each name of `committed`.
    pub top: &'a Path,
    /// The committed files the judgment reads, by their names below `top`: the inventory, the
    /// registry and the catalog, and for a checker job each input of its declaration.
    pub committed: &'a [Text],
    /// The evidence files a completed receipt of the lane binds.
    pub evidence_files: &'a [Text],
    /// When a selection judge writes the lane's report, it evaluates the selection under `cfg`.
    pub cfg: Option<&'a str>,
    /// The inventory's qualified lanes that name a test target.
    pub qualified: &'a [Text],
    /// The inventory's qualified fuzz lanes.
    pub fuzz: &'a [Text],
    /// The bounds of the workspace lane, which `credit` reads for that job alone.
    pub workspace: Option<Workspace<'a>>,
}

/// One refusal of [`credit`]: its code, the record it names or null, and its reason, a text or
/// the value a receipt holds in the reason's place.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub code: &'static str,
    pub record: Value,
    pub reason: Value,
}

impl Refused {
    /// `row` is the refusal as the object a credit report lists: `code`, `record` and `reason`.
    pub fn row(&self) -> Value {
        let mut row = Object::new();
        row.insert("code", Value::String(Text::from(self.code)));
        row.insert("record", self.record.clone());
        row.insert("reason", self.reason.clone());
        Value::Object(row)
    }
}

/// `quoted` returns `value` where it is a text of at most [`QUOTED`] code points or its line by
/// [`crate::json::line`] holds at most that many. Otherwise it returns the first [`QUOTED`] code
/// points of the text or of the line, as a text that ends in [`cut_note`].
fn quoted(value: &Value) -> Value {
    let part = match value {
        Value::String(text) => cut(text, QUOTED),
        other => line_cut(other, QUOTED),
    };
    match part {
        Some((first, more)) => Value::String(text!(first, cut_note(more))),
        None => value.clone(),
    }
}

/// `reply_rows` returns one row for each distinct code of `refusals`, in the order of the
/// codes' first refusals. A row holds the `code` and, of the code's first refusal, the `record`
/// and the `reason`. `reply_rows` applies [`quoted`] to both, and `more` counts the later
/// refusals of the code.
pub(super) fn reply_rows(refusals: &[Refused]) -> Value {
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut firsts: Vec<(&Refused, usize)> = Vec::new();
    for refused in refusals {
        match places.get(refused.code) {
            Some(&place) => firsts[place].1 += 1,
            None => {
                places.insert(refused.code, firsts.len());
                firsts.push((refused, 0));
            }
        }
    }
    let row = |(first, more): (&Refused, usize)| {
        let mut row = Object::new();
        row.insert("code", Value::String(Text::from(first.code)));
        row.insert("record", quoted(&first.record));
        row.insert("reason", quoted(&first.reason));
        row.insert("more", Value::Integer(Integer::from(more)));
        Value::Object(row)
    };
    Value::Array(firsts.into_iter().map(row).collect())
}

#[derive(Default)]
struct Refusals(Vec<Refused>);

impl Refusals {
    fn refuse(&mut self, code: &'static str, reason: impl Into<Text>) {
        self.refuse_value(code, Value::String(reason.into()));
    }

    fn refuse_value(&mut self, code: &'static str, reason: Value) {
        self.0.push(Refused {
            code,
            record: Value::Null,
            reason,
        });
    }

    fn refuse_record(&mut self, code: &'static str, record: &Value, reason: Text) {
        self.0.push(Refused {
            code,
            record: record.clone(),
            reason: Value::String(reason),
        });
    }
}

fn is_text(value: &Value, text: &str) -> bool {
    matches!(value, Value::String(held) if *held == text)
}

/// `credited_modules` returns the modules whose records a receipt of `job` for `module`
/// credits. A Loom receipt credits its own module. A run of a GenMC, Kani or TLC profile judges
/// every case [`CheckerAnswers::profile_cases`] names, so its receipt credits each declared profile
/// whose cases that run judges: a `scheduled` receipt credits the `pr` records as well. A
/// module that the declaration's `profiles` omit credits itself alone, except a TLC profile the
/// runner defines, which credits the declared profiles whose cases its run judges.
///
/// # Errors
///
/// `credited_modules` returns the faults of `answers`, a fault for a declaration that is no
/// object or whose `profiles` is absent or no object, and a `TypeError` fault for a profile's
/// cases that Python cannot iterate and for a case that is an array or an object.
pub fn credited_modules(
    job: &str,
    module: &Text,
    answers: &mut dyn CheckerAnswers,
) -> Result<Vec<Text>, Fault> {
    if !PROFILED.contains(&job) {
        return Ok(vec![module.clone()]);
    }
    let expected = answers.declaration(job)?;
    let profiles = members(member(&expected, "profiles")?)?;
    let runner = job == "tlc" && tla_check::PROFILES.iter().any(|(name, _)| *module == *name);
    if profiles.get_text(module).is_none() && !runner {
        return Ok(vec![module.clone()]);
    }
    let judged = answers.profile_cases(job, &expected, module)?;
    let mut credited = Vec::new();
    for (name, cases) in profiles.iter() {
        let mut within = true;
        for case in iterated(cases)?.iter() {
            let case = key(case)?;
            within &= judged.iter().any(|judged| python::same(judged, case));
        }
        if within {
            credited.push(name.clone());
        }
    }
    Ok(credited)
}

fn sorted(members: &Object) -> Vec<&(Text, Value)> {
    let mut members: Vec<&(Text, Value)> = members.iter().collect();
    members.sort_by(|(left, _), (right, _)| left.cmp(right));
    members
}

/// `blocked_lines` returns one line for each case that `withheld`, the object of
/// [`super::admit::quint_blocks`], holds, in the order of the records' ids and then of the
/// cases' names:
/// `- <record>: <case> withheld at <gate>; no credit`.
///
/// # Errors
///
/// `blocked_lines` returns an `AttributeError` fault for a record whose cases are no object.
pub fn blocked_lines(withheld: &Object) -> Result<Vec<Text>, Fault> {
    let mut lines = Vec::new();
    for (record, cases) in sorted(withheld) {
        for (case, gate) in sorted(members(cases)?) {
            lines.push(text!(
                "- ",
                record,
                ": ",
                case,
                " withheld at ",
                said(gate),
                "; no credit"
            ));
        }
    }
    Ok(lines)
}

/// `bound` returns `Some(bytes)` when `read_or_none` reads a regular file at `name` below
/// `holder` within [`READ_LIMIT`] and the SHA-256 hex digest of the bytes is the text `digest`.
/// Otherwise, `bound` returns `None`, including when a component of `name` is a symbolic link.
///
/// # Errors
///
/// `bound` returns the fault of `read_or_none` for a read buffer that finds no room.
fn bound(holder: &Path, name: &OsStr, digest: &Value) -> Result<Option<Vec<u8>>, Fault> {
    let read = read_or_none(holder, name, READ_LIMIT)?;
    Ok(read.filter(|bytes| is_text(digest, &python::hexdigest(bytes))))
}

/// `Read` is the outcome of [`input_refusals`] for an evidence file that a later rule judges.
enum Read {
    /// `Unnamed` represents a missing digest entry for the file's name in `inputs`.
    Unnamed,
    /// [`input_refusals`] refused the file as changed or missing.
    Refused,
    /// `Bound` retains the bytes [`bound`] verified against the digest.
    Bound(Vec<u8>),
}

/// `Judged` retains read outcomes for `pins.txt` and, when `console` is true, `run.txt` in the
/// lane's evidence directory.
struct Judged {
    pins: Read,
    console: Read,
    rows: Read,
}

/// `input_refusals` refuses, as `unbound-input`, each name of `required` that `inputs` lacks,
/// then each name of `inputs` that is no input of the lane or whose file differs from its
/// digest. A name is no input of the lane where it is absolute, holds a `..` component, or
/// holds a `/` and is neither a committed name nor a required one. A committed name and a name
/// with a `/` stand below the lane's `top`, and every other name in its evidence directory. A
/// name with a symbolic link at one of its components is refused as a file that differs.
///
/// # Errors
///
/// `input_refusals` returns the fault of [`bound`]: a file whose read buffer finds no room is
/// refused under no code.
fn input_refusals(
    lane: &Lane<'_>,
    inputs: &Object,
    required: &[&Text],
    console: bool,
    refusals: &mut Refusals,
) -> Result<Judged, Fault> {
    let mut judged = Judged {
        pins: Read::Unnamed,
        console: Read::Unnamed,
        rows: Read::Unnamed,
    };
    for name in required {
        if inputs.get_text(name).is_none() {
            refusals.refuse("unbound-input", text!(UNBOUND_DIGEST, name));
        }
    }
    for (name, digest) in inputs.iter() {
        let bytes = name.as_bytes();
        let nested = bytes.contains(&b'/');
        let committed = lane.committed.contains(name);
        if bytes.starts_with(b"/")
            || bytes.split(|byte| *byte == b'/').any(|part| part == b"..")
            || (nested && !committed && !required.contains(&name))
        {
            refusals.refuse(
                "unbound-input",
                text!(
                    "the receipt binds ",
                    name.repr(),
                    ", no committed or declared input of the lane"
                ),
            );
            continue;
        }
        let holder = if nested || committed {
            lane.top
        } else {
            lane.evidence
        };
        let read = match name.to_os() {
            Some(name) => bound(holder, &name, digest)?,
            None => None,
        };
        if read.is_none() {
            refusals.refuse(
                "unbound-input",
                text!(name, " changed since the receipt or is missing"),
            );
        }
        let kept = match name.to_str() {
            Some("pins.txt") => &mut judged.pins,
            Some("run.txt") if console => &mut judged.console,
            Some(ARCHIVE_ROWS) => &mut judged.rows,
            _ => continue,
        };
        if !committed {
            *kept = read.map_or(Read::Refused, Read::Bound);
        }
    }
    Ok(judged)
}

const COMPLETIONS: [Completion; 8] = [
    Completion::Completed,
    Completion::Violation,
    Completion::Timeout,
    Completion::Exhausted,
    Completion::Unsupported,
    Completion::Skipped,
    Completion::ToolFailure,
    Completion::Drift,
];

fn completion_of(recorded: &Value) -> Option<Completion> {
    COMPLETIONS
        .into_iter()
        .find(|completion| is_text(recorded, completion.word()))
}

/// `incomplete_code` maps the completion of a receipt that ended short of a judgment to its
/// refusal code: the completion's word with a hyphen for its space, and `tool-failure` for a
/// value that is no completion.
fn incomplete_code(completion: Option<Completion>) -> &'static str {
    match completion {
        Some(Completion::Timeout) => "timeout",
        Some(Completion::Exhausted) => "exhausted",
        Some(Completion::Unsupported) => "unsupported",
        Some(Completion::Skipped) => "skipped",
        Some(Completion::Drift) => "correspondence-drift",
        _ => "tool-failure",
    }
}

/// `selection_refusals` records every refusal from the first matching rule, for a receipt that
/// completed or met a violation. For a completed lane with a selection cfg, the first rule
/// matches only when [`raw_gaps`] returns at least one gap. The second gives
/// `selection-refused` for a lane outside `fuzz` whose `selection.credited` is Python-falsy,
/// with the selection's own reason when Python-truthy. The third gives `unbound-lane` for a
/// completed lane whose selection was judged under another cfg than `lane.cfg`. The
/// fourth gives `unbound-lane` for a completed qualified lane whose selection names another
/// module than the lane.
///
/// # Errors
///
/// `selection_refusals` returns the fault of [`raw_gaps`], a `KeyError` fault for a receipt
/// with no `selection` where a rule reads it, and an `AttributeError` fault for a non-object
/// `selection`.
fn selection_refusals(
    lane: &Lane<'_>,
    receipt: &Value,
    completed: bool,
    refusals: &mut Refusals,
) -> Result<(), Fault> {
    let cfg = lane.cfg;
    if completed && cfg.is_some() {
        let gaps = raw_gaps(receipt)?;
        if !gaps.is_empty() {
            for (code, reason) in gaps {
                refusals.refuse_value(code, reason);
            }
            return Ok(());
        }
    }
    let selection = || members(member(receipt, "selection")?);
    if !lane.fuzz.contains(lane.job) {
        let credited = match members(receipt)?.get("selection") {
            Some(selection) => filled(members(selection)?, "credited"),
            None => false,
        };
        if !credited {
            let reason = selection()?
                .get("reason")
                .filter(|reason| python::truthy(reason))
                .cloned()
                .unwrap_or_else(|| Value::String("the selection report is not credited".into()));
            refusals.refuse_value("selection-refused", reason);
            return Ok(());
        }
    }
    if !completed {
        return Ok(());
    }
    if let Some(cfg) = cfg {
        let judged = get(selection()?, "cfg");
        if !is_text(judged, cfg) {
            refusals.refuse(
                "unbound-lane",
                text!(
                    "the selection was judged under cfg ",
                    shown(judged),
                    ", expected ",
                    Text::from(cfg).repr()
                ),
            );
            return Ok(());
        }
    }
    if lane.qualified.contains(lane.job) {
        let judged = get(selection()?, "module");
        if !matches!(judged, Value::String(judged) if judged == lane.job) {
            refusals.refuse(
                "unbound-lane",
                text!(
                    "the selection was judged for lane ",
                    shown(judged),
                    ", expected ",
                    shown(&Value::String(lane.job.clone()))
                ),
            );
        }
    }
    Ok(())
}

/// `provenance_gap` uses the same `pins.txt` bytes that [`input_refusals`] verified.
fn provenance_gap(receipt: &Object, evidence: &Path, pins: Read) -> Result<Option<Text>, Fault> {
    let tool = match receipt.get("tool") {
        Some(tool) if python::truthy(tool) => Some(members(tool)?),
        _ => None,
    };
    let provenance = tool
        .and_then(|tool| tool.get("provenance"))
        .filter(|provenance| python::truthy(provenance));
    let Some(provenance) = provenance else {
        return Ok(Some(Text::from(
            "the receipt names no tool provenance; the lane wrote no pins",
        )));
    };
    let pins = match pins {
        Read::Bound(bytes) => evidence_text(evidence, "pins.txt", bytes)?,
        Read::Refused => return Ok(None),
        Read::Unnamed => {
            let stands = opened(evidence, "pins.txt")?.is_some();
            let unbound = || Text::from("the receipt binds no digest of the lane's pins.txt");
            return Ok(stands.then(unbound));
        }
    };
    let lines = match pin_lines(&pins, true, |bound| {
        text!("the lane's pins.txt holds ", bound)
    }) {
        Ok(lines) => lines.into_iter().map(Value::String).collect(),
        Err(gap) => return Ok(Some(gap)),
    };
    let differs = !python::equal(provenance, &Value::Array(lines));
    Ok(differs
        .then(|| Text::from("the receipt's tool provenance differs from the lane's pins.txt")))
}

/// `record_refusals` records, under the record's id, `missing-result` for each test of
/// `record` that `executed` lacks. For a receipt that met a violation, each control whose
/// declared `violation` differs from the receipt's gives `wrong-violation`, and so does a
/// record with tests or with zero controls. For any other receipt, each control whose `test`
/// `executed` lacks gives `missing-result`.
///
/// # Errors
///
/// `record_refusals` returns a fault for a record that lacks `id`, `tests` or `controls`, a
/// control that lacks the member its rule reads, and a test that is an array or an object.
fn record_refusals(
    record: &Value,
    receipt: &Object,
    executed: &Executed,
    violation: bool,
    refusals: &mut Refusals,
) -> Result<(), Fault> {
    let id = member(record, "id")?;
    let tests = member(record, "tests")?;
    for test in iterated(tests)?.iter() {
        if executed.lacks(test)? {
            refusals.refuse_record(
                "missing-result",
                id,
                text!(said(test), " has no ok outcome"),
            );
        }
    }
    let controls = member(record, "controls")?;
    let met = shown(get(receipt, "violation"));
    for control in items(controls, "the record's controls")? {
        if violation {
            let declared = member(control, "violation")?;
            if !python::equal(get(receipt, "violation"), declared) {
                let reason = text!("receipt violation ", met, ", record ", shown(declared));
                refusals.refuse_record("wrong-violation", id, reason);
            }
        } else {
            let test = member(control, "test")?;
            if executed.lacks(test)? {
                let reason = text!("control ", said(test), " has no ok outcome");
                refusals.refuse_record("missing-result", id, reason);
            }
        }
    }
    if violation && (python::truthy(tests) || !python::truthy(controls)) {
        let reason = text!("a positive obligation met the violation ", met);
        refusals.refuse_record("wrong-violation", id, reason);
    }
    Ok(())
}

/// `lane_records` returns the records of `catalog` whose `job` is the lane's and whose id is
/// none of `withheld`. When `modules` is `Some`, a record also needs a `module` in `modules`
/// if `lane.module` is `Some`, or a null or absent `module` if it is `None`.
///
/// # Errors
///
/// `lane_records` returns a fault for a catalog with no `records` or records that are no list
/// of objects, or a matching-job record with a missing `id` or an array or object `id`. For an
/// unblocked matching-job record, `modules: Some` also makes an array or object `module` a
/// fault.
fn lane_records<'a>(
    catalog: &'a Value,
    lane: &Lane<'_>,
    withheld: &HashSet<Text>,
    modules: Option<&[Text]>,
) -> Result<Vec<&'a Value>, Fault> {
    let mut records = Vec::new();
    for record in items(member(catalog, "records")?, "the catalog's records")? {
        if !matches!(member(record, "job")?, Value::String(job) if job == lane.job) {
            continue;
        }
        if matches!(key(member(record, "id")?)?, Value::String(id) if withheld.contains(id)) {
            continue;
        }
        let credited = match modules {
            None => true,
            Some(modules) => match (key(get(members(record)?, "module"))?, lane.module) {
                (Value::String(module), Some(_)) => modules.contains(module),
                (Value::Null, None) => true,
                _ => false,
            },
        };
        if credited {
            records.push(record);
        }
    }
    Ok(records)
}

/// `bound_inputs` returns the receipt's `inputs` object, or an empty object for `inputs` that
/// is absent or Python-falsy.
///
/// # Errors
///
/// `bound_inputs` returns an `AttributeError` fault for a Python-truthy array or text and a
/// `TypeError` fault for a nonzero number or `true`.
fn bound_inputs(receipt: &Object) -> Result<Value, Fault> {
    match receipt.get("inputs") {
        Some(inputs @ Value::Object(_)) => Ok(inputs.clone()),
        Some(inputs) if python::truthy(inputs) => {
            let kind = python::type_name(inputs);
            Err(match inputs {
                Value::Array(_) | Value::String(_) => Fault::new(
                    "AttributeError",
                    format!("'{kind}' object has no attribute 'items'"),
                ),
                _ => Fault::new(
                    "TypeError",
                    format!("argument of type '{kind}' is not iterable"),
                ),
            })
        }
        _ => Ok(Value::Object(Object::new())),
    }
}

/// `credit` returns the `catalog` records it uses to judge the lane's receipt and the refusals
/// of the rules below, in their order. A keyed lane, Loom or a profiled checker, takes a module
/// filter: the records whose module [`credited_modules`] names when `lane.module` is `Some`,
/// and the records with a null or absent module when it is `None`. A Quint lane excludes
/// records whose ids [`quint_withheld`] names.
///
/// 1. `uncovered-lane`, under the lane's name, for a lane outside the enveloped domains with
///    zero records.
/// 2. `unbound-revision` for a revision mismatch; `unbound-lane` for a mismatched job or, for a
///    keyed lane, module.
/// 3. `unbound-input` by `input_refusals`, over the lane's committed names and, for a completed
///    receipt, its evidence files. A Quint receipt that binds `quint-shards.json` binds
///    [`QUINT_JOIN`] in their place.
/// 4. For a receipt that neither completed nor met a violation, its completion's code with the
///    receipt's `detail`; else the refusals of `selection_refusals`. If those rules add no
///    refusal to a completed receipt, `tool-failure` for the gap of [`end_gap`]. A completed
///    Loom receipt triggers a `tool-failure` refusal if it binds a nonempty `loom-env.txt`.
/// 5. `raw-failed` for a Python-truthy `failed`, `missing-provenance` by `provenance_gap`, and
///    `zero-executions` for a Python-falsy `executions`.
/// 6. For a completed workspace receipt, `missing-result` for a contract case with no passing
///    line and for the gap of [`peak_gap`].
/// 7. For the guest lane, `unqualified` for each gap of [`console_gaps`]; for an enveloped
///    domain, the refusals of [`qualification_gaps`]; for the Miri lane, `missing-result` for
///    each gap of [`control_gaps`] against the inventory's `miri.controls`.
/// 8. For a completed workspace receipt, `missing-result` for the gap of
///    `lane.workspace.unheld_gap` and then for the gap of `lane.workspace.lab_gap`.
/// 9. The refusals of `record_refusals` for each record.
///
/// `credit` refuses an input as changed if `read_or_none` cannot read its file within
/// [`READ_LIMIT`]; a read buffer that finds no room is that reader's fault and refuses no
/// input.
///
/// The caller keeps every other writer out of the trees of `lane.evidence` and `lane.top` during
/// the call. `credit` reads each bound input, and [`qualification_gaps`] the install record, by
/// a walk that holds each directory of the name open, and a directory that a writer renames
/// during the read keeps resolving its entries at its new place.
///
/// # Errors
///
/// `credit` returns the faults of `answers` and of each rule it calls, and a fault for a
/// `receipt` that is no object or holds a member of a kind its rule cannot read.
pub fn credit<'a>(
    catalog: &'a Value,
    receipt: &Value,
    lane: &Lane<'_>,
    inventory: &Value,
    answers: &mut dyn CheckerAnswers,
) -> Result<(Vec<&'a Value>, Vec<Refused>), Fault> {
    let held = members(receipt)?;
    let job = lane.job.to_str().unwrap_or_default();
    let mut refusals = Refusals::default();
    let keyed = job == "loom" || PROFILED.contains(&job);
    let modules = match lane.module {
        Some(module) if keyed => credited_modules(job, module, answers)?,
        _ => Vec::new(),
    };
    let withheld = if job == "quint" {
        quint_withheld(lane.top, catalog)?
    } else {
        HashSet::new()
    };
    let records = lane_records(catalog, lane, &withheld, keyed.then_some(&modules))?;
    let enveloped = Domain::from_name(job);
    if records.is_empty() && enveloped.is_none() {
        let name = match lane.module {
            Some(module) if !module.is_empty() => text!(lane.job, " ", module),
            _ => lane.job.clone(),
        };
        let reason = text!("no record names the lane ", name, "; nothing to credit");
        refusals.refuse_record("uncovered-lane", &Value::String(name), reason);
    }
    let revision = get(held, "revision");
    if !matches!(revision, Value::String(revision) if revision == lane.revision) {
        let reason = text!(
            "receipt revision ",
            shown(revision),
            ", expected ",
            lane.revision
        );
        refusals.refuse("unbound-revision", reason);
    }
    let module = lane.module.cloned().map_or(Value::Null, Value::String);
    let (named_job, named_module) = (get(held, "job"), get(held, "module"));
    if !matches!(named_job, Value::String(named) if named == lane.job)
        || (keyed && !python::equal(named_module, &module))
    {
        let reason = text!(
            "receipt lane ",
            shown(named_job),
            " module ",
            shown(named_module),
            ", expected ",
            shown(&Value::String(lane.job.clone())),
            " module ",
            shown(&module)
        );
        refusals.refuse("unbound-lane", reason);
    }
    let recorded = get(held, "completion");
    let completion = completion_of(recorded);
    let completed = completion == Some(Completion::Completed);
    let violation = completion == Some(Completion::Violation);
    let inputs = bound_inputs(held)?;
    let bound = members(&inputs)?;
    let join: Vec<Text> = QUINT_JOIN.into_iter().map(Text::from).collect();
    let joined = job == "quint" && bound.get(QUINT_JOIN[2]).is_some();
    let files = match joined {
        true => join.as_slice(),
        false => lane.evidence_files,
    };
    let files = if completed { files } else { &[] };
    let required: Vec<&Text> = lane.committed.iter().chain(files).collect();
    let judged = input_refusals(lane, bound, &required, job == "qemu", &mut refusals)?;
    if completed || violation {
        if job != "quint"
            && let Err(why) = recorded_commit(lane.evidence, lane.revision.as_bytes())?
        {
            let reason = text!("the lane run is held to no commit it ran on: ", why);
            refusals.refuse("unbound-revision", reason);
        }
        let ahead = refusals.0.len();
        selection_refusals(lane, receipt, completed, &mut refusals)?;
        if completed
            && refusals.0.len() == ahead
            && let Some(reason) = end_gap(job, joined, lane.evidence)?
        {
            refusals.refuse("tool-failure", reason);
        }
        if completed
            && job == "loom"
            && bound_bytes(lane.evidence, &inputs, "loom-env.txt")?
                .is_some_and(|kept| !kept.is_empty())
        {
            let reason = "loom-env.txt holds a LOOM_ variable that the lane's environment kept";
            refusals.refuse("tool-failure", reason);
        }
    } else {
        let detail = held.get("detail").filter(|detail| python::truthy(detail));
        let reason = detail
            .cloned()
            .unwrap_or_else(|| Value::String(text!("completion ", shown(recorded))));
        refusals.refuse_value(incomplete_code(completion), reason);
    }
    if filled(held, "failed") {
        let reason = text!("FAILED outcomes ", said(get(held, "failed")));
        refusals.refuse("raw-failed", reason);
    }
    if let Some(reason) = provenance_gap(held, lane.evidence, judged.pins)? {
        refusals.refuse("missing-provenance", reason);
    }
    if !filled(held, "executions") {
        refusals.refuse("zero-executions", "the receipt counts no executions");
    }
    let executed = Executed::of(held)?;
    let workspace = match lane.workspace {
        _ if job != "workspace" => None,
        Some(bounds) => completed.then_some(bounds),
        None => return Err(Fault::new("AttributeError", UNREAD_BOUNDS)),
    };
    if let Some(Workspace { contract_case, .. }) = workspace
        && !contract_passed(lane.evidence, &inputs, contract_case)?
    {
        let reason = text!(
            "the protocol contract case ",
            contract_case,
            NO_CONTRACT_LINE
        );
        refusals.refuse("missing-result", reason);
    }
    if let Some(bounds) = workspace {
        let (peak_mib, tree_mib) = (bounds.peak_mib, bounds.tree_mib);
        let gap = match peak_gap(lane.evidence, &inputs, bounds.processes, peak_mib, tree_mib)? {
            None => run_gap(lane.evidence, &inputs, bounds.processes)?,
            gap => gap,
        };
        if let Some(reason) = gap {
            refusals.refuse("missing-result", reason);
        }
    }
    if job == "qemu" {
        let ids = namespace_ids(inventory)?;
        let gaps = match judged.console {
            Read::Unnamed => console_gaps(receipt, "", &ids)?,
            Read::Refused => vec![Text::from(UNBOUND_CONSOLE)],
            Read::Bound(bytes) => {
                let console = evidence_text(lane.evidence, "run.txt", bytes)?;
                console_gaps(receipt, &console, &ids)?
            }
        };
        for reason in gaps {
            refusals.refuse("unqualified", text!("guest console: ", reason));
        }
    }
    if let Some(domain) = enveloped {
        if let Read::Bound(rows) = &judged.rows
            && let Some(gap) = archive_rows_gap(rows)
        {
            refusals.refuse("unqualified", gap.sentence(&Text::from(ARCHIVE_ROWS)));
        }
        for (code, reason) in qualification_gaps(domain, receipt, inventory, lane.top)? {
            refusals.refuse(code, reason);
        }
    }
    if job == "miri" {
        let controls = member(member(inventory, "miri")?, "controls")?;
        for reason in control_gaps(receipt, controls)? {
            refusals.refuse("missing-result", reason);
        }
    }
    if let Some(bounds) = workspace {
        for gap in [bounds.unheld_gap, bounds.lab_gap] {
            if let Some(reason) = gap(lane.evidence, &inputs)? {
                refusals.refuse("missing-result", reason);
            }
        }
    }
    for record in &records {
        record_refusals(record, held, &executed, violation, &mut refusals)?;
    }
    Ok((records, refusals.0))
}
