//! [`row_command`] serves `row`, the tree's one row judge: it gives the verdict of a lane's own
//! judge on one row of a verification ledger as an exit and a receipt, live and with the row's
//! one-line mutant. It takes the ledger and the project file as arguments, parses no log and
//! writes no status.
//!
//! A run reads the row from the named ledger and holds the row's `judge` to the command's own
//! words. It reads one lane run's evidence, from the directory `EVIDENCE` names or from a run of
//! the lane's own recipe in a clean scratch copy of `HEAD`, through the read-only path of
//! `credit` with the receipt the lane's receipt step saved there, and decides from `credit`'s
//! refusals alone. With `--mutant` it then hands the row's mutant to the lane's arm.
//!
//! Invariants: exit 0 rests on a run that judged the selection with no refusal standing; the
//! head, the evidence and each scratch copy name one commit, the checkout holds no tracked
//! change, and the ledger, the project file and the row's two files are read as that commit
//! holds them; the one write of a run is the receipt at the place `--receipt` names, and a run
//! that read its words and ends at exit 2 leaves no file there.
//!
//! An [`Arm`] is the interface a lane fills. A further lane is added as one arm in a file of
//! its own and one item of [`ARMS`], with no change of a standing arm.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::admit::{Checkout, crashed};
use super::command::{Judged, admission_refusals, judged};
use super::credit::Refused;
use super::envelope::Executed;
use super::evidence::named;
use super::fault::Fault;
use super::pointer_ledgers::{Kind, beside, entry, held};
use super::pointer_links::{JUDGE_FORM, Judge, REF_FORM, Selection, judge, record, text, texts};
use super::pointer_sides::{Side, Tree, plain};
use super::report::{Output, TOOL};
use super::row_copy::{Scratch, closing, git, mutated};
use super::row_receipt::{Outcome, Receipt, keyed, placed, refusal, written};
use super::row_workspace::Workspace;
use super::values::{members, said};
use crate::args::Values;
use crate::chaos_contract::{under, yaml_list};
use crate::chaos_judges::core::receipt::stamp_now;
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Text, Value};
use crate::python::hexdigest;

/// The refusals of `credit` that a row's judgment passes over: the lane's refused selection, a
/// failed raw run and zero executions.
const PASSED_OVER: [&str; 3] = ["selection-refused", "raw-failed", "zero-executions"];
/// The refusal of a test or a control with no `ok` outcome.
const MISSING: &str = "missing-result";
/// The refusals of a run that stopped ahead of a verdict.
const STOPPED: [&str; 2] = ["timeout", "exhausted"];

/// The one-line change of a row: `old` stands once in the file at `path`, `new` takes its place
/// in a scratch copy, and `expect` is the text the row's own check prints when the change
/// breaks it.
pub(super) struct Mutant<'a> {
    pub path: &'a str,
    pub old: &'a str,
    pub new: &'a str,
    pub expect: &'a str,
}

impl Mutant<'_> {
    /// `applied` is `text`, the mutant's target, with the mutant's line changed.
    ///
    /// # Errors
    ///
    /// The old text does not stand exactly once in `text`, or the change leaves `text` as it
    /// is.
    pub(super) fn applied(&self, text: &str) -> Result<String, Fault> {
        let path = self.path;
        match mutated(text, self.old, self.new) {
            Ok(changed) if changed != text => Ok(changed),
            Ok(_) => Err(refusal(format!("the mutant changes nothing of {path}"))),
            Err(count) => Err(refusal(format!(
                "the mutant's old text stands {count} times in {path}, not once"
            ))),
        }
    }
}

/// One run of the command, as an arm reads it: the checkout with its committed inputs, the
/// judged commit in 40 lower-case hexadecimal digits with the side that reads its files, the
/// judge's words and the row's mutant.
pub(super) struct Run<'a> {
    pub top: &'a Path,
    pub environ: &'a Environ,
    pub checkout: &'a Checkout<'a>,
    pub commit: &'a str,
    pub side: Side<'a>,
    pub judge: &'a Judge<'a>,
    pub mutant: Mutant<'a>,
}

/// A run's outcome and the detail line of its receipt.
pub(super) struct Verdict {
    pub outcome: Outcome,
    pub detail: String,
}

impl Verdict {
    /// `ended` is the verdict of a run that did not credit the selection of `judge`, with the
    /// detail `<record>: <job> <code>: <reason>`, a selection of exact tests named by its
    /// package and target.
    pub(super) fn ended(judge: &Judge<'_>, outcome: Outcome, code: &str, reason: &str) -> Self {
        let detail = format!("{}: {} {code}: {reason}", judge.subject(), judge.job);
        Self { outcome, detail }
    }
}

/// What a lane fills to have its rows judged. The judgment of a selection from a lane run's
/// evidence is [`verdict`]'s for every arm, from `credit`'s refusals alone, and the pointer
/// rule holds the lane's comparison.
pub(super) trait Arm {
    /// The jobs the arm serves.
    fn jobs(&self) -> &'static [&'static str];

    /// `entry` is the entry of the test or case `name` of a credited selection in the detail
    /// line.
    fn entry(&self, checkout: &Checkout<'_>, name: &str) -> Result<String, Fault>;

    /// `recipe` runs the lane's own recipe and its receipt step in the worktree of `copy`, into
    /// the new evidence directory `evidence`. It returns a verdict where the run stopped ahead
    /// of its evidence, and `None` for a run whose evidence the command judges.
    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<Verdict>, Fault>;

    /// `planned` refuses, ahead of the live judgment, a mutant run the arm cannot start on the
    /// run's selection.
    fn planned(&self, run: &Run<'_>) -> Result<(), Fault>;

    /// `mutant` judges the row's mutant behind a credited live judgment: a mismatch where the
    /// row's own check rejects it with the row's expected text, credited where it survives.
    fn mutant(&self, run: &Run<'_>) -> Result<Verdict, Fault>;
}

/// The arms, one a lane.
const ARMS: [&dyn Arm; 1] = [&Workspace];

/// `word` reads the value of one of the command's options as text.
fn word(value: &OsStr) -> Result<&str, Fault> {
    let read = value.to_str();
    read.ok_or_else(|| refusal("an option of row names a value that is no UTF-8"))
}

/// `asked` is the judge the command's own words name.
///
/// # Errors
///
/// The words lack a ledger, a row or a job, give one of the judge's single words twice, or
/// name no one selection: a record, or a package and a target.
fn asked(values: &Values) -> Result<Judge<'_>, Fault> {
    let once = |name: &str| match values.all(name) {
        [] => Ok(None),
        [value] => word(value).map(Some),
        _ => Err(refusal(format!("row takes {name} once"))),
    };
    let needed = |name: &str| {
        let value = once(name)?.filter(|value| !value.is_empty());
        value.ok_or_else(|| refusal(format!("row takes {name} with a value")))
    };
    let tests = values.all("--test").iter().map(|test| word(test));
    let tests: Vec<&str> = tests.collect::<Result<_, _>>()?;
    let selection = match (once("--record")?, once("--package")?, once("--target")?) {
        (Some(record), None, None) if tests.is_empty() => Selection::Record(record),
        (None, Some(package), Some(target)) => Selection::Exact {
            package,
            target,
            tests,
        },
        _ => {
            let form = "row takes one selection: --record, or --package and --target with --test";
            return Err(refusal(form));
        }
    };
    Ok(Judge {
        ledger: needed("--ledger")?,
        project: once("--project")?,
        row: needed("--row")?,
        job: needed("--job")?,
        selection,
    })
}

/// `commit` is the commit `HEAD` names, in 40 lower-case hexadecimal digits.
///
/// # Errors
///
/// `HEAD` names no such commit, or the checkout holds a tracked change, so that its files are
/// not the commit's.
fn commit(top: &Path, environ: &Environ) -> Result<String, Fault> {
    let head = git(top, environ, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let status = ["--no-optional-locks", "status", "--porcelain"];
    let status = git(
        top,
        environ,
        &[&status[..], &["--untracked-files=no"]].concat(),
    )?;
    match status.lines().next() {
        _ if !(head.len() == 40 && crate::git::is_object_id(&head)) => Err(refusal(format!(
            "HEAD names no commit in 40 lower-case hexadecimal digits: {head}"
        ))),
        Some(change) => Err(refusal(format!(
            "the checkout holds a tracked change, so its files are not the commit's: {change}"
        ))),
        None => Ok(head),
    }
}

/// `verdict` decides a row's outcome from what `credit` returned for the lane run. Of the
/// refusals, in their order, the passed-over ones and the ones under another record than the
/// row's are stepped past, and the first other one decides: a mismatch where it names the
/// row's record for a test or a control with no `ok` outcome, an incomplete run for a timeout
/// or an exhausted search, and a tool failure otherwise. With none that decides, a run with a
/// refusal of any kind is a tool failure, as is a record the run did not judge; an exact test
/// with no `ok` outcome in the lane's receipt is a mismatch. What is left is credited, its
/// detail the selection's entries behind `credited at <revision>` and ahead of each record
/// of `assumed`.
fn verdict(
    run: &Run<'_>,
    arm: &dyn Arm,
    lane: &Judged,
    assumed: &[&str],
) -> Result<Verdict, Fault> {
    let judge = run.judge;
    let ended =
        |outcome, code: &str, reason: &str| Ok(Verdict::ended(judge, outcome, code, reason));
    let names = |refused: &Refused| match (&refused.record, judge.record()) {
        (Value::String(named), Some(own)) => *named == own,
        _ => false,
    };
    let stands = |refused: &&Refused| {
        !PASSED_OVER.contains(&refused.code) && (refused.record == Value::Null || names(refused))
    };
    if let Some(decides) = lane.refusals.iter().find(stands) {
        let outcome = match decides.code {
            MISSING if names(decides) => Outcome::Mismatch,
            code if STOPPED.contains(&code) => Outcome::Incomplete,
            _ => Outcome::Failure,
        };
        return ended(outcome, decides.code, &said(&decides.reason).to_string());
    }
    if let Some(first) = lane.refusals.first() {
        let reason = said(&first.reason);
        let reason = format!(
            "{reason}; no refusal names the row's selection, and a run with a refusal credits none"
        );
        return ended(Outcome::Failure, first.code, &reason);
    }
    let (subject, job, commit) = (judge.subject(), judge.job, run.commit);
    let mut parts = vec![format!("{subject}: {job} credited at {commit}")];
    match &judge.selection {
        Selection::Exact { tests, .. } => {
            let executed = Executed::of(members(&lane.receipt)?)?;
            for test in tests {
                if executed.lacks(&Value::String(Text::from(*test)))? {
                    let reason = format!("{test} has no ok outcome");
                    return ended(Outcome::Mismatch, MISSING, &reason);
                }
                parts.push(arm.entry(run.checkout, test)?);
            }
        }
        Selection::Record(own) => {
            let own = |held: &&Value| matches!(held, Value::Object(held) if text(held, "id") == Some(*own));
            let Some(Value::Object(held)) = lane.records.iter().find(own) else {
                let reason = "the lane's run did not judge the record";
                return ended(Outcome::Failure, "unjudged", reason);
            };
            for test in texts(held.get("tests")).unwrap_or_default() {
                parts.push(arm.entry(run.checkout, test)?);
            }
            let controls = match held.get("controls") {
                Some(Value::Array(controls)) => controls.as_slice(),
                _ => &[],
            };
            let mut seen = Vec::new();
            for control in controls {
                let Value::Object(control) = control else {
                    continue;
                };
                if let Some(test) = text(control, "test").filter(|test| !seen.contains(test)) {
                    seen.push(test);
                    parts.push(format!("control {}", arm.entry(run.checkout, test)?));
                }
            }
        }
    }
    parts.extend(assumed.iter().map(|id| format!("assumes {id}")));
    let detail = parts.join("; ");
    Ok(Verdict {
        outcome: Outcome::Credited,
        detail,
    })
}

/// `live` judges the row on one lane run, through the read-only path of `credit` with the
/// receipt the lane's receipt step saved in the run's evidence: the stored run whose evidence
/// `stored` names, or a run of the lane's own recipe in a clean scratch copy of the judged
/// commit, which is removed behind the judgment.
fn live(
    run: &Run<'_>,
    arm: &dyn Arm,
    stored: Option<&Path>,
    assumed: &[&str],
) -> Result<Verdict, Fault> {
    let judged_from = |evidence: &Path| {
        let (job, revision) = (Text::from(run.judge.job), Text::from(run.commit));
        let saved = named(evidence, "receipt.json");
        let (saved, read_only) = (Some(saved.as_os_str()), true);
        let lane = ("credit", &job, None, evidence, saved, read_only);
        let lane = judged(run.checkout, lane, Vec::new(), &revision, run.environ)?;
        verdict(run, arm, &lane, assumed)
    };
    if let Some(evidence) = stored {
        return judged_from(evidence);
    }
    let copy = Scratch::new(run.top, run.environ, run.commit)?;
    let evidence = copy.beside("evidence");
    let ran = match arm.recipe(run, &copy, &evidence) {
        Ok(None) => judged_from(&evidence),
        Ok(Some(stopped)) => Ok(stopped),
        Err(fault) => Err(fault),
    };
    closing(ran, copy.close())
}

/// `frozen` refuses a mutant target that no item of `frozen_paths` of the run's project file
/// covers: the file the judge names, or the `project.yaml` beside the ledger, as the judged
/// commit holds it. An item that names the one file covers it.
fn frozen(run: &Run<'_>) -> Result<(), Fault> {
    let beside = beside(run.judge.ledger, "project.yaml");
    let project = run.judge.project.unwrap_or(&beside);
    let source = run.side.file(project)?;
    let unfiled = || {
        refusal(format!(
            "the project file {project} is no file of the judged commit"
        ))
    };
    let source = String::from_utf8_lossy(&source.ok_or_else(unfiled)?).into_owned();
    let items = yaml_list(&Text::from(source), "frozen_paths", None);
    let target = run.mutant.path;
    if under(&Text::from(target), &items) {
        return Ok(());
    }
    Err(refusal(format!(
        "no item of frozen_paths of the project file {project} covers the mutant's target {target}"
    )))
}

/// `stated` reads from `doc`, a verification ledger, the row that `asked` names: its
/// statement's path, its mutant and the records it assumes.
///
/// # Errors
///
/// The ledger holds no such row; the row's judge is none of [`JUDGE_FORM`] or differs from
/// `asked`; the row lacks a statement path below the top or a mutant of such a path, an old,
/// a new and an expected text that holds a character; or it assumes a record and is not of
/// strength `sampled`.
fn stated<'a>(
    doc: &'a Value,
    asked: &Judge<'_>,
) -> Result<(&'a str, Mutant<'a>, Vec<&'a str>), Fault> {
    let (ledger, id) = (asked.ledger, asked.row);
    let row = entry(doc, "rows", id);
    let row = row.ok_or_else(|| refusal(format!("{ledger} holds no row {id}")))?;
    let differs = match judge(row) {
        Some(own) if own == *asked => None,
        Some(_) => Some("differs from the command's words".to_owned()),
        None => Some(format!("is not {JUDGE_FORM}")),
    };
    if let Some(differs) = differs {
        return Err(refusal(format!("the judge of the row {id} {differs}")));
    }
    let member = |holder: &str, name: &str| match row.get(holder) {
        Some(Value::Object(holder)) => text(holder, name),
        _ => None,
    };
    let path = |holder: &str| member(holder, "path").filter(|path| plain(path));
    let texts_of = ["old", "new", "expect"].map(|name| member("mutant", name));
    let (Some(statement), Some(path), [Some(old), Some(new), Some(expect)]) =
        (path("statement"), path("mutant"), texts_of)
    else {
        return Err(refusal(format!(
            "the row {id} holds no statement path below the top with a mutant of such a path, an old, a new and an expected text"
        )));
    };
    if expect.is_empty() {
        return Err(refusal(format!(
            "the row {id} holds a mutant with no expected text, so no line of its own check rejects it"
        )));
    }
    let assumptions = texts(row.get("assumptions")).unwrap_or_default();
    let assumed = assumptions
        .iter()
        .filter_map(|named| named.strip_prefix(REF_FORM));
    let assumed: Vec<&str> = assumed.collect();
    if !assumed.is_empty() && text(row, "strength") != Some("sampled") {
        return Err(refusal(format!(
            "the row {id} assumes a record, which a row of strength sampled alone may"
        )));
    }
    let mutant = Mutant {
        path,
        old,
        new,
        expect,
    };
    Ok((statement, mutant, assumed))
}

/// `report` is the run's report: one JSON object on standard output with the exit code, the
/// row, the mode, whether the lane run was a stored one or the command's own from a clean
/// tree, the outcome, the detail line and the receipt's place, and for every outcome but
/// credited the outcome and the detail on standard error.
fn report([id, mode, evidence]: [&str; 3], verdict: &Verdict, place: Option<&Path>) -> Output {
    let Verdict { outcome, detail } = verdict;
    let string = |text: &str| Value::String(Text::from(text));
    let mut doc = Object::new();
    doc.insert("command", string("row"));
    let code = u64::from(outcome.exit());
    doc.insert("code", Value::Integer(Integer::from(code)));
    for (name, text) in [
        ("row", id),
        ("mode", mode),
        ("evidence", evidence),
        ("outcome", outcome.word()),
        ("detail", detail),
    ] {
        doc.insert(name, string(text));
    }
    let receipt = place.map(|place| Value::String(Text::from_os(place.as_os_str())));
    doc.insert("receipt", receipt.unwrap_or(Value::Null));
    let stderr = match outcome {
        Outcome::Credited => String::new(),
        _ => format!("{TOOL}: {}: {detail}\n", outcome.word()),
    };
    Output {
        code: outcome.exit(),
        stdout: json::line_sorted(&Value::Object(doc)) + "\n",
        stderr,
    }
}

/// `ran` runs the steps of one row's judgment in this order: the command's words, the receipt's
/// place, the one commit, the row of the named ledger, the digests of the row's two files, the
/// catalog's admission, under `--mutant` what refuses a mutant run ahead of any run, the live
/// judgment, the mutant, and the receipt. The place comes first, so a run that ends at a later
/// step leaves no file there. Under `--mutant` a live mismatch is a tool failure, and a live
/// tool failure or incomplete run stands as it is. The detail is one line: each control
/// character of it reads as a space.
///
/// # Errors
///
/// A request the command refuses: words that name no judge; a receipt's place inside the tree,
/// its Git directories or the evidence; a head that names no one commit; a ledger that is no
/// verification ledger of the commit and the refusals of [`stated`]; a job no arm serves; a
/// file of the row that the commit lacks; a catalog the admission refuses or that lacks an
/// assumed record; under `--mutant` a target no frozen path covers, an old text that does not
/// stand once, and a selection the arm cannot rerun; a verdict whose detail holds an absolute
/// path; and the refusals of the arm's runs.
fn ran(top: &Path, values: &Values, environ: &Environ) -> Result<Output, Fault> {
    let (started, clock) = (stamp_now(), Instant::now());
    let asked = asked(values)?;
    let (ledger, id, job) = (asked.ledger, asked.row, asked.job);
    let stored = environ::get(environ, "EVIDENCE").filter(|named| !named.is_empty());
    let stored = stored.map(PathBuf::from);
    let mut closed = vec![top.to_owned()];
    for directory in ["--absolute-git-dir", "--git-common-dir"] {
        closed.push(top.join(git(top, environ, &["rev-parse", directory])?));
    }
    closed.extend(stored.clone());
    let place = match values.get("--receipt") {
        Some(path) if path.is_empty() => return Err(refusal("--receipt names no file")),
        path => path
            .map(|path| placed(Path::new(path), &closed))
            .transpose()?,
    };
    let commit = commit(top, environ)?;
    let side = Tree::new(top, environ).at(&commit);
    let Some((Kind::Verification, doc)) = held(&side, ledger)? else {
        return Err(refusal(format!(
            "{ledger} is no verification ledger of the judged commit"
        )));
    };
    let (statement, mutant, assumed) = stated(&doc, &asked)?;
    let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
    let arm = *arm.ok_or_else(|| refusal(format!("no arm of row serves the job {job}")))?;
    let (mut inputs, mut target) = (Vec::new(), Vec::new());
    for path in [statement, mutant.path] {
        let unfiled = || refusal(format!("{path} is no regular file of the judged commit"));
        target = side.file(path)?.ok_or_else(unfiled)?;
        inputs.push((path, hexdigest(&target)));
    }
    let checkout = Checkout::read(top)?;
    if let Some(refused) = admission_refusals(&checkout)?.first() {
        let (code, reason) = (refused.code, said(&refused.reason));
        return Err(refusal(format!(
            "the admission refuses the catalog: {code}: {reason}"
        )));
    }
    for assumed in &assumed {
        if record(&checkout.catalog, assumed)?.is_none() {
            return Err(refusal(format!(
                "the row {id} assumes the record {assumed}, which the catalog lacks"
            )));
        }
    }
    let run = Run {
        top,
        environ,
        checkout: &checkout,
        commit: &commit,
        side,
        judge: &asked,
        mutant,
    };
    let mutated = values.flag("--mutant");
    if mutated {
        frozen(&run)?;
        run.mutant.applied(&String::from_utf8_lossy(&target))?;
        arm.planned(&run)?;
    }
    let mut judged = live(&run, arm, stored.as_deref(), &assumed)?;
    if mutated {
        judged = match judged.outcome {
            Outcome::Credited => arm.mutant(&run)?,
            Outcome::Mismatch => Verdict {
                outcome: Outcome::Failure,
                ..judged
            },
            _ => judged,
        };
    }
    let detail = judged.detail.split(char::is_control);
    let detail = detail.collect::<Vec<_>>().join(" ");
    let (outcome, mode) = (judged.outcome, if mutated { "mutant" } else { "live" });
    let place = place.filter(|_| outcome != Outcome::Failure);
    if outcome != Outcome::Failure {
        keyed(id, &detail)?;
    }
    if let Some(place) = &place {
        let receipt = Receipt {
            row: id,
            mode,
            command: &asked.words(),
            inputs: &inputs,
            outcome,
            detail: &detail,
            started: &started,
            seconds: (clock.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            commit: &commit,
        };
        written(place, &receipt)?;
    }
    let evidence = match stored {
        Some(_) => "stored",
        None => "clean-tree",
    };
    let verdict = Verdict { outcome, detail };
    Ok(report([id, mode, evidence], &verdict, place.as_deref()))
}

/// `row_command` judges the row `values` name and returns its [`report`]. Exit 0 is credited,
/// 1 a mismatch, 3 an incomplete run and 2 a tool failure. A request the command refuses and a
/// fault of the judgment end as a crash document, exit 2, with no receipt.
pub(super) fn row_command(top: &Path, values: &Values, environ: &Environ) -> Output {
    ran(top, values, environ).unwrap_or_else(|fault| crashed("row", &fault, String::new()))
}
