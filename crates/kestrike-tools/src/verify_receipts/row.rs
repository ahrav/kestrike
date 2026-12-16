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
//! head, the evidence and each scratch copy name one commit, and the checkout holds no tracked
//! change; the one write of a run is the receipt at the place `--receipt` names, and a run that
//! read its words and ends at exit 2 leaves no file there.
//!
//! An [`Arm`] is the interface a lane fills. A further lane is added as one arm in a file of
//! its own and one item of [`ARMS`], with no change of a standing arm.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::admit::{Checkout, crashed};
use super::command::{Judged, admission_refusals, judged};
use super::contract::git_read;
use super::credit::Refused;
use super::envelope::Executed;
use super::evidence::named;
use super::fault::Fault;
use super::pointer_ledgers::{Kind, entry, held};
use super::pointer_links::{Judge, REF_FORM, judge, record, text, texts};
use super::pointer_sides::{Tree, plain};
use super::report::{Output, TOOL};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, placed, refusal, written};
use super::row_workspace::Workspace;
use super::values::{members, said};
use crate::args::Values;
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

/// One run of the command, as an arm reads it: the checkout with its committed inputs, the
/// judge's words, the row's mutant and the judged commit in 40 lower-case hexadecimal digits.
pub(super) struct Run<'a> {
    pub top: &'a Path,
    pub environ: &'a Environ,
    pub checkout: &'a Checkout<'a>,
    pub judge: &'a Judge<'a>,
    pub mutant: Mutant<'a>,
    pub commit: &'a str,
}

/// A run's outcome and the detail line of its receipt.
pub(super) struct Verdict {
    pub outcome: Outcome,
    pub detail: String,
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
fn asked(values: &Values) -> Result<Judge<'_>, Fault> {
    let named = |name: &str| values.get(name).map(word).transpose();
    let tests = values.all("--test").iter().map(|test| word(test));
    Ok(Judge {
        ledger: named("--ledger")?.unwrap_or_default(),
        project: named("--project")?,
        row: named("--row")?.unwrap_or_default(),
        job: named("--job")?.unwrap_or_default(),
        record: named("--record")?,
        package: named("--package")?,
        target: named("--target")?,
        tests: tests.collect::<Result<_, _>>()?,
    })
}

/// `git` is the standard output of `git -C <top> <words>` in `environ` as text, less the white
/// space at its end, and a refusal that names the words where Git exits other than 0.
pub(super) fn git(top: &Path, environ: &Environ, words: &[&str]) -> Result<String, Fault> {
    let failed = || refusal(format!("git {} failed", words.join(" ")));
    let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
    let printed = git_read(top, environ, &words)?.ok_or_else(failed)?;
    let printed = String::from_utf8(printed).map_err(|_| failed())?;
    Ok(printed.trim_end().to_owned())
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
    let (judge, job) = (run.judge, run.judge.job);
    let exact = format!(
        "{} {}",
        judge.package.unwrap_or(""),
        judge.target.unwrap_or("")
    );
    let subject = judge.record.unwrap_or(&exact);
    let ended = |outcome, code: &str, reason: String| {
        let reason = reason.split(char::is_control).collect::<Vec<_>>().join(" ");
        let detail = format!("{subject}: {job} {code}: {reason}");
        Ok(Verdict { outcome, detail })
    };
    let names = |refused: &Refused| match (&refused.record, judge.record) {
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
        return ended(outcome, decides.code, said(&decides.reason).to_string());
    }
    if let Some(first) = lane.refusals.first() {
        let reason = said(&first.reason);
        let reason = format!(
            "{reason}; no refusal names the row's selection, and a run with a refusal credits none"
        );
        return ended(Outcome::Failure, first.code, reason);
    }
    let mut parts = vec![format!("{subject}: {job} credited at {}", run.commit)];
    let own =
        |held: &&Value| matches!(held, Value::Object(held) if text(held, "id") == judge.record);
    match (judge.record, lane.records.iter().find(own)) {
        (None, _) => {
            let executed = Executed::of(members(&lane.receipt)?)?;
            for test in &judge.tests {
                if executed.lacks(&Value::String(Text::from(*test)))? {
                    let reason = format!("{test} has no ok outcome");
                    return ended(Outcome::Mismatch, MISSING, reason);
                }
                parts.push(arm.entry(run.checkout, test)?);
            }
        }
        (Some(_), Some(Value::Object(held))) => {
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
        _ => {
            let reason = "the lane's run did not judge the record";
            return ended(Outcome::Failure, "unjudged", reason.to_owned());
        }
    }
    parts.extend(assumed.iter().map(|id| format!("assumes {id}")));
    let detail = parts.join("; ");
    Ok(Verdict {
        outcome: Outcome::Credited,
        detail,
    })
}

/// `closing` is the end of a run in a scratch copy behind the copy's removal: the run's own
/// where the removal passed, and a refusal where it failed.
pub(super) fn closing(
    ran: Result<Verdict, Fault>,
    closed: Result<(), Fault>,
) -> Result<Verdict, Fault> {
    match (ran, closed) {
        (ran, Ok(())) => ran,
        (Ok(_), Err(left)) => Err(left),
        (Err(fault), Err(left)) => Err(refusal(format!("{}; {}", fault.reason(), left.reason()))),
    }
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
        let saved = Some(saved.as_os_str());
        let lane = ("credit", &job, None, evidence, saved, true);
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

/// `ran` runs the steps of one row's judgment in this order: the command's words, the receipt's
/// place, the row of the named ledger, the one commit, the digests of the row's two files, the
/// catalog's admission, the live judgment, the mutant where `--mutant` asks for it, and the
/// receipt. The place comes first, so a run that ends at a later step leaves no file there.
/// Under `--mutant` a live mismatch is a tool failure, and a live tool failure or incomplete
/// run stands as it is.
///
/// # Errors
///
/// A request the command refuses: a receipt's place inside the tree, its Git directories or the
/// evidence; a ledger that is no verification ledger of the tree, an unknown row, a judge that
/// differs from the command's words, a row without a statement path below the top and a mutant
/// of such a path, an old, a new and an expected text, or one that assumes a record and is not
/// of strength `sampled`; a job no arm serves; a head that names no one commit; a catalog the
/// admission refuses or that lacks an assumed record; and the refusals of the arm's runs.
fn ran(top: &Path, values: &Values, environ: &Environ) -> Result<Output, Fault> {
    let (started, clock) = (stamp_now(), Instant::now());
    let asked = asked(values)?;
    let stored = environ::get(environ, "EVIDENCE").filter(|named| !named.is_empty());
    let stored = stored.map(PathBuf::from);
    let mut closed = vec![top.to_owned()];
    for directory in ["--absolute-git-dir", "--git-common-dir"] {
        closed.push(top.join(git(top, environ, &["rev-parse", directory])?));
    }
    closed.extend(stored.clone());
    let place = values.get("--receipt").filter(|path| !path.is_empty());
    let place = place
        .map(|path| placed(Path::new(path), &closed))
        .transpose()?;
    let tree = Tree::new(top, environ);
    let (ledger, id, job) = (asked.ledger, asked.row, asked.job);
    let Some((Kind::Verification, doc)) = held(&tree.side, ledger)? else {
        return Err(refusal(format!(
            "{ledger} is no verification ledger of the tree"
        )));
    };
    let row = entry(&doc, "rows", id);
    let row = row.ok_or_else(|| refusal(format!("{ledger} holds no row {id}")))?;
    if judge(row).as_ref() != Some(&asked) {
        return Err(refusal(format!(
            "the judge of the row {id} differs from the command's words"
        )));
    }
    let member = |holder: &str, name: &str| match row.get(holder) {
        Some(Value::Object(holder)) => text(holder, name),
        _ => None,
    };
    let path = |holder: &str| member(holder, "path").filter(|path| plain(path));
    let texts_of = ["old", "new", "expect"].map(|name| member("mutant", name));
    let whole = texts_of[2].is_some_and(|expect| !expect.is_empty())
        && texts_of[..2].iter().all(Option::is_some);
    let (Some(statement), Some(target), true) = (path("statement"), path("mutant"), whole) else {
        return Err(refusal(format!(
            "the row {id} holds no statement path below the top with a mutant of such a path, an old, a new and an expected text"
        )));
    };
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
    let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
    let arm = *arm.ok_or_else(|| refusal(format!("no arm of row serves the job {job}")))?;
    let commit = commit(top, environ)?;
    let mut inputs: Vec<(&str, String)> = Vec::new();
    for path in [statement, target] {
        let bytes = tree.side.file(path)?;
        let bytes = bytes.ok_or_else(|| refusal(format!("{path} is no file of the tree")))?;
        inputs.retain(|(held, _)| *held != path);
        inputs.push((path, hexdigest(&bytes)));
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
    let [old, new, expect] = texts_of.map(Option::unwrap_or_default);
    let mutant = Mutant {
        path: target,
        old,
        new,
        expect,
    };
    let run = Run {
        top,
        environ,
        checkout: &checkout,
        judge: &asked,
        mutant,
        commit: &commit,
    };
    let mode = match values.flag("--mutant") {
        true => "mutant",
        false => "live",
    };
    let mut judged = live(&run, arm, stored.as_deref(), &assumed)?;
    if mode == "mutant" {
        judged = match judged.outcome {
            Outcome::Credited => arm.mutant(&run)?,
            Outcome::Mismatch => Verdict {
                outcome: Outcome::Failure,
                ..judged
            },
            _ => judged,
        };
    }
    let Verdict { outcome, detail } = judged;
    let place = place.filter(|_| outcome != Outcome::Failure);
    if let Some(place) = &place {
        let seconds = (clock.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
        let texts = [id, mode, &detail, &commit, &started];
        written(place, texts, &asked.words(), &inputs, outcome, seconds)?;
    }
    let string = |text: &str| Value::String(Text::from(text));
    let mut doc = Object::new();
    doc.insert("command", string("row"));
    doc.insert(
        "code",
        Value::Integer(Integer::from(u64::from(outcome.exit()))),
    );
    doc.insert("credited", Value::Bool(outcome == Outcome::Credited));
    for (name, text) in [
        ("row", id),
        ("mode", mode),
        ("outcome", outcome.word()),
        ("detail", &detail),
    ] {
        doc.insert(name, string(text));
    }
    let receipt = place.map(|place| Value::String(Text::from_os(place.as_os_str())));
    doc.insert("receipt", receipt.unwrap_or(Value::Null));
    let stderr = match outcome {
        Outcome::Credited => String::new(),
        _ => format!("{TOOL}: {}: {detail}\n", outcome.word()),
    };
    Ok(Output {
        code: outcome.exit(),
        stdout: json::line_sorted(&Value::Object(doc)) + "\n",
        stderr,
    })
}

/// `row_command` judges the row `values` name and returns its report: one JSON object on
/// standard output with the exit code, the row, the mode, the outcome, the detail line and the
/// receipt's place, and for every outcome but credited the outcome and the detail on standard
/// error. Exit 0 is credited, 1 a mismatch, 3 an incomplete run and 2 a tool failure. A request
/// the command refuses and a fault of the judgment end as a crash document, exit 2, with no
/// receipt.
pub(super) fn row_command(top: &Path, values: &Values, environ: &Environ) -> Output {
    ran(top, values, environ).unwrap_or_else(|fault| crashed("row", &fault, String::new()))
}
