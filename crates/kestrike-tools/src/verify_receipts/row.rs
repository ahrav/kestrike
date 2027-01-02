//! [`row_command`] serves `row`, the tree's one row judge: it gives the verdict of a lane's own
//! judge on one row of a verification ledger as an exit and a receipt, live and with the row's
//! one-line mutant. It takes the ledger and the project file as arguments, parses no log and
//! writes no status.
//!
//! A run reads the row from the named ledger and holds the row's `judge` to the command's own
//! words. It reads one lane run's evidence, from the directory `EVIDENCE` names or from a run of
//! the lane's own recipe in a clean scratch copy of `HEAD`, through the read-only path of
//! `credit` with the receipt the lane's receipt step saved there and the module the judge
//! names, and decides a record from
//! `credit`'s refusals alone. A selection of exact tests it decides itself, behind those
//! refusals: each test has an `ok` outcome in the lane's receipt and under the judge's own
//! target, which the lane's arm reads of the judged commit, by the names that the receipt's
//! derivation reads from the run under each target.
//! With `--mutant` it then hands the row's mutant to the lane's arm.
//!
//! Invariants: exit 0 rests on a run that judged the selection with no refusal standing; the
//! head, the evidence and each scratch copy name one commit, the checkout holds no tracked
//! change and, among the sources, the integration tests, the manifest and the build script of a
//! package, no entry that Git does not track, and the ledger, the project file and the row's two files are read as that commit
//! holds them; each declared input that the run reads by its path in the checkout, the
//! command's six and each file the lane's arm names beside them by [`Arm::declared`], is a
//! regular file of that commit, and so are the manifest at its top, the census's
//! declaration and each file of a checker job's declaration that the admission reads there, whatever lane
//! the row is of; the one write of a run is the receipt at the place `--receipt`
//! names, and a run
//! that took one such place and ends at exit 2 leaves no file there, nor does a run that a
//! signal ends as incomplete where its closing comparison of the checkout did not pass. A place that the run
//! refuses is left as it stood. Words that the tool's argument reader refuses stand ahead of
//! the run, and the words that [`asked`] refuses, by their form, by the job's fit to a module
//! and by a value that names an absolute path, stand ahead of the command's reading of the
//! place: no place is known then and no file is touched, so a receipt of an earlier run
//! stays. A refusal behind that reading finds the place cleared,
//! also where the words alone decide it: words other than the row's own judge, a job no arm
//! serves, exact tests for an arm that judges records alone, and a ledger or a project file
//! whose path the tree's reader refuses. A receipt's `key` is equal across two runs of one build of the verifier that each
//! wrote a receipt of one row at one commit in one mode with one outcome and one detail.
//!
//! An [`Arm`] is the interface a lane fills. A further lane is added as one arm in a file of
//! its own and one item of [`ARMS`], with no change of a standing arm.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Instant;
use std::{fs, io};

use super::admit::{CATALOG, Checkout, INVENTORY, WORKFLOW, crashed};
use super::command::{Judged, admission_refusals, judged};
use super::contract::{git_ended, untraced};
use super::credit::Refused;
use super::envelope::Executed;
use super::evidence::named;
use super::fault::Fault;
use super::pointer_frozen::frozen_paths;
use super::pointer_ledgers::{Kind, beside, entry, held};
use super::pointer_links::{
    JUDGE_FORM, Judge, Selection, VALUED, assumed, judge, record, rooted, sampled, text, texts,
    valued,
};
use super::pointer_sides::{Side, Stands, Tree, plain};
use super::receipt::{COMMIT_RECORD, recorded_commit};
use super::report::{Output, TOOL};
use super::row_copy::{Scratch, git, git_path, mutated, temporary, tethered};
use super::row_long_run::LONG_RUN_LANE;
use super::row_loom::Loom;
use super::row_quint::Quint;
use super::row_receipt::{Outcome, Receipt, absolute, keyed, placed, refusal, written};
use super::row_search_nightly::SEARCH_NIGHTLY_LANE;
use super::row_tlc::Tlc;
use super::row_workspace::{Workspace, first_ended};
use super::saved::open_evidence;
use super::starts::STARTUP_FILES;
use super::unheld::LANE_SCRIPT;
use super::values::{members, said};
use crate::args::Values;
use crate::chaos_judges::core::receipt::stamp_now;
use crate::environ::{self, Environ};
use crate::git::REPOSITORY_VARIABLES;
use crate::json::{self, Integer, Object, Text, Value};
use crate::process::{self, INTERRUPT};
use crate::python::hexdigest;
use crate::selector::REGISTRY;
use crate::text::{is_line_break, text};

#[cfg(test)]
#[path = "row_tests.rs"]
mod tests;

/// The refusals of `credit` that a row's judgment passes over: the lane's refused selection, a
/// failed raw run and zero executions.
const PASSED_OVER: [&str; 3] = ["selection-refused", "raw-failed", "zero-executions"];
/// The refusal of a test or a control with no `ok` outcome.
const MISSING: &str = "missing-result";
/// The refusals of a run that stopped ahead of a verdict.
const STOPPED: [&str; 2] = ["timeout", "exhausted"];
/// The lock file from which the Cargo of a scratch copy resolves its build.
pub(super) const LOCK: &str = "Cargo.lock";
/// The manifest at a tree's top. In a copy of a commit with none there, Cargo describes a
/// workspace of a directory above the copy.
const MANIFEST: &str = "Cargo.toml";
/// The census's declaration, which the admission's census reads by its path in the checkout.
const CENSUS: &str = "verification/atomics/census.json";
/// The directory of the packages whose sources the admission reads by their paths in the
/// checkout, and the four names in a package's directory that this command looks at: its
/// sources, its integration tests, its manifest and its build script. What Cargo finds
/// under `examples` and `benches` is outside them.
/// `commit_changes` of the lane script holds the same four.
const PACKAGES: &str = "crates";
const INPUTS: [&str; 4] = ["src", "tests", "Cargo.toml", "build.rs"];
/// The opening of each variable by which a caller has Git write a trace: `GIT_TRACE`, the
/// variables of its kinds (`GIT_TRACE_SETUP`, `GIT_TRACE_PACKET`, `GIT_TRACE_PERFORMANCE`
/// and the others) and those of the second trace library (`GIT_TRACE2`, `GIT_TRACE2_EVENT`,
/// `GIT_TRACE2_PERF`).
const TRACE: &[u8] = b"GIT_TRACE";
/// The section of the declared test inventory that lists each package's test targets by the
/// names under which a lane of Cargo's test targets reports them.
const ORDINARY: &str = "ordinary";
/// [`STATED`] names the members of `held` in [`formed`], in the same order.
const STATED: [&str; 5] = [
    "statement.path",
    "mutant.path",
    "mutant.old",
    "mutant.new",
    "mutant.expect",
];
const STATED_FORM: &str = "a row holds statement.path and mutant.path, each a path below the top with no white space in it, and the texts mutant.old, mutant.new and mutant.expect";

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
/// judge's words, the row's mutant, and the name under which a lane's run reports the target
/// of a selection of exact tests, as the arm's plan reads it of the judged commit: `None`
/// ahead of the plan and for a record.
pub(super) struct Run<'a> {
    pub top: &'a Path,
    pub environ: &'a Environ,
    pub checkout: &'a Checkout<'a>,
    pub commit: &'a str,
    pub side: Side<'a>,
    pub judge: &'a Judge<'a>,
    pub mutant: Mutant<'a>,
    pub reported: Option<String>,
}

/// A run's outcome, the detail line of its receipt, and what the run says beside that line:
/// of an incomplete outcome or of a tool failure its reason, and of a mutant's rejection the
/// line of the failed test that holds the row's expected text. `said` stands in the report
/// and on standard error and in no key.
pub(super) struct Verdict {
    pub outcome: Outcome,
    pub detail: String,
    pub said: String,
}

impl Verdict {
    /// `ended` is the verdict of a run that did not credit the selection of `judge`, with the
    /// detail `<record>: <job> <code>: <reason>`, a selection of exact tests named by its
    /// package and target. The detail of an incomplete outcome and of a tool failure ends at
    /// the code, and the reason,
    /// which a lane or a child words by its own run, is what the run says beside it: the
    /// receipts of two incomplete runs of one row that each wrote one, in one mode and with
    /// one code, then hold equal keys, and no path or host of a run stands in one or in the
    /// detail of a report. A run whose receipt is withheld has no key.
    pub(super) fn ended(judge: &Judge<'_>, outcome: Outcome, code: &str, reason: &str) -> Self {
        let named = format!("{}: {} {code}", judge.subject(), judge.job);
        let (detail, said) = match outcome {
            Outcome::Incomplete | Outcome::Failure => (named, reason.to_owned()),
            _ => (format!("{named}: {reason}"), String::new()),
        };
        Self {
            outcome,
            detail,
            said,
        }
    }
}

/// What a lane fills to have its rows judged. The judgment of a selection from a lane run's
/// evidence is [`verdict`]'s for every arm, from `credit`'s refusals and, for exact tests, the
/// names the run passed under the judge's own target, and the pointer
/// rule holds the lane's comparison. No method of an arm gives a verdict on a lane run: an arm
/// says which files of the judged commit its lane's judge reads beside the command's own,
/// which stored run it cannot bind to the judged commit and how its own run stopped, and
/// its own verdict is the mutant's.
/// [`Arm::passed_over`] names the refusals that the lane's own stop causes.
pub(super) trait Arm {
    /// The jobs the arm serves.
    fn jobs(&self) -> &'static [&'static str];

    /// Whether the arm judges a selection of exact tests; an arm that does not judges records
    /// alone.
    fn exact(&self) -> bool {
        false
    }

    /// `declared` names the files of the judged commit that the arm's checker job reads by
    /// their paths in the checkout, beside the command's six declared inputs, the manifest at
    /// the commit's top and the census's declaration. The command
    /// holds each to the judged commit as it holds those, ahead of the checkout's read and
    /// of the admission: a file that the commit lacks, or holds as a link, judges no row. The
    /// default names none: it stands for a lane whose judge reads no such file.
    fn declared(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// `bound` holds the stored lane run at `evidence` to `commit`, the judged commit, through
    /// [`ran_on`]. An arm whose lane states its revision in another file of the evidence
    /// overrides it. The default `bound` returns the digest of the bytes [`ran_on`] compared
    /// with `commit`.
    ///
    /// # Errors
    ///
    /// The default `bound` propagates errors from [`ran_on`].
    fn bound(&self, commit: &str, evidence: &Path) -> Result<Option<String>, Fault> {
        ran_on(commit, evidence).map(Some)
    }

    /// Returns `true` when `receipt` shows the lane's own stop as the cause of `refused`: the
    /// lane ended its run ahead of what the refusal misses. [`verdict`] treats that refusal
    /// like [`PASSED_OVER`], and gives it as the reason of a tool failure only where the arm
    /// names every refusal of the run; the run remains uncredited.
    fn passed_over(&self, _refused: &Refused, _receipt: &Value) -> bool {
        false
    }

    /// Implementations can override `unstored` to reject a row before [`live`] creates the
    /// scratch copy for [`Arm::recipe`].
    fn unstored(&self) -> Result<(), Fault> {
        Ok(())
    }

    /// `search` supplies the search description for `Credited` and `Mismatch` details, read
    /// from the lane run's `evidence` and `receipt`. `Ok(None)` preserves the verdict and its
    /// detail. If `search` returns a `Fault`, the caller propagates it.
    fn search(
        &self,
        _evidence: &Path,
        _receipt: &Value,
        _clean_tree: bool,
    ) -> Result<Option<String>, Fault> {
        Ok(None)
    }

    fn closing(&self, _run: &Run<'_>) -> Result<(), Fault> {
        Ok(())
    }

    /// `entry` is the entry of the test or case `name` of a credited selection in the detail
    /// line.
    fn entry(&self, checkout: &Checkout<'_>, name: &str) -> Result<String, Fault>;

    /// `recipe` runs the lane's own recipe and its receipt step in the worktree of `copy`, into
    /// the new evidence directory `evidence`. It returns how the run was interrupted ahead of
    /// its evidence, and `None` for a run whose evidence the command judges.
    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault>;

    /// `planned` reads the judged commit, ahead of the lane's run, for what the run rests on.
    /// For a selection of exact tests it returns the name under which a lane's run reports
    /// the outcomes of the judge's target, and `None` for a record. Under `mutant` it also
    /// refuses a mutant run the arm cannot start on the run's selection. An arm may read the
    /// judged commit in a scratch copy of its own; the inner `Err` says how a signal
    /// interrupted that reading.
    fn planned(&self, run: &Run<'_>, mutant: bool)
    -> Result<Result<Option<String>, String>, Fault>;

    /// `mutant` judges the row's mutant behind a credited live judgment: a mismatch where the
    /// row's own check rejects it with the row's expected text, credited where it survives.
    /// The inner `Err` says how a signal interrupted the arm ahead of the mutant's line: the
    /// mutant was not applied, so the run is incomplete and writes no receipt of a mutant.
    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault>;
}

/// The arms, one a lane.
const ARMS: [&dyn Arm; 6] = [
    &Workspace,
    &LONG_RUN_LANE,
    &SEARCH_NIGHTLY_LANE,
    &Quint,
    &Loom,
    &Tlc,
];

/// `ran_on` holds a stored lane run to `commit`, the judged commit: the [`COMMIT_RECORD`] of
/// `evidence` is that commit's id and one line feed. The lane writes the record ahead of its
/// first build, so the receipt that binds it names the commit the lane's tests ran on.
///
/// # Errors
///
/// The record is absent, or its bytes differ from the commit's id and one line feed.
pub(super) fn ran_on(commit: &str, evidence: &Path) -> Result<String, Fault> {
    recorded_commit(evidence, commit.as_bytes())?.map_err(unbound)
}

fn unbound(why: String) -> Fault {
    refusal(format!(
        "the stored lane run is held to no commit that its tests ran on: {why}"
    ))
}

/// `binds` returns a `Fault` if `receipt.inputs[COMMIT_RECORD]` is missing or differs from
/// `record`.
fn binds(receipt: &Value, record: &str) -> Result<(), Fault> {
    let inputs = match receipt {
        Value::Object(receipt) => receipt.get("inputs"),
        _ => None,
    };
    let bound = match inputs {
        Some(Value::Object(inputs)) => text(inputs, COMMIT_RECORD),
        _ => None,
    };
    match bound {
        Some(bound) if bound == record => Ok(()),
        Some(_) => Err(unbound(format!(
            "the lane's receipt binds another digest of {COMMIT_RECORD} than the record that row read gives"
        ))),
        None => Err(unbound(format!(
            "the lane's receipt binds no digest of {COMMIT_RECORD}, which the evidence held where row read it"
        ))),
    }
}

/// `word` reads the value of one of the command's options as text.
fn word(value: &OsStr) -> Result<&str, Fault> {
    let read = value.to_str();
    read.ok_or_else(|| refusal("an option of row names a value that is no UTF-8"))
}

/// `one_line` is `text` with a space in the place of each control character.
fn one_line(text: &str) -> String {
    text.split(char::is_control).collect::<Vec<_>>().join(" ")
}

/// `asked` is the judge the command's own words name.
///
/// # Errors
///
/// The words lack a ledger, a row or a job, give one of the judge's single words twice, the
/// module among them, name no one selection, name a module that misfits the job, by
/// [`Judge::unfit`], are none of [`JUDGE_FORM`], or hold a value that names an absolute path,
/// by the one reading of a judge's value ([`rooted`]), which no key holds.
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
    let asked = Judge {
        ledger: needed("--ledger")?,
        project: once("--project")?,
        row: needed("--row")?,
        job: needed("--job")?,
        module: once("--module")?,
        selection,
    };
    if let Some(unfit) = asked.unfit("the command's words name") {
        return Err(refusal(format!("row takes --module by the job: {unfit}")));
    }
    if !asked.whole() {
        return Err(refusal(format!("the command's words are not {JUDGE_FORM}")));
    }
    match asked.words().into_iter().find(|word| rooted(word)) {
        Some(word) => Err(refusal(format!(
            "the command's words hold an absolute path, {word}, which no receipt's key holds"
        ))),
        None => Ok(asked),
    }
}

/// `commit` is the commit `HEAD` names, in 40 lower-case hexadecimal digits.
///
/// # Errors
///
/// `HEAD` names no such commit, or the checkout holds a tracked change, so that its files are
/// not the commit's. Git's status is asked with no file-system monitor and in the checkout's
/// own work tree, whatever the configuration names as one, and an entry that the
/// index marks as other than a plain tracked file (assumed unchanged, skipped, unmerged) is
/// refused, since Git's status shows no change of such a file. Behind Git's answers each
/// entry of the commit is held to the checkout's file by its bytes, its kind and its execute
/// bit, through the pointer rule's comparison ([`Side::departs`]), which reads no index and
/// applies no filter: a change that a clean filter, a mode setting or the index's record of a
/// file's times hides from the status is refused, and a file the commit does not name is
/// passed over. An entry of the commit that the comparison does not read, a submodule's
/// among them, is refused as one the command has not compared, by its name and the reason.
fn commit(top: &Path, environ: &Environ) -> Result<String, Fault> {
    let head = git(top, environ, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let status = [
        "--work-tree=.",
        "-c",
        "core.fsmonitor=false",
        "--no-optional-locks",
    ];
    let status = git(
        top,
        environ,
        &[
            &status[..],
            &["status", "--porcelain", "--untracked-files=no"],
        ]
        .concat(),
    )?;
    let marks = git(top, environ, &["--work-tree=.", "ls-files", "-v"])?;
    let marked = marks.lines().find(|entry| !entry.starts_with("H "));
    match (status.lines().next(), marked) {
        _ if !(head.len() == 40 && crate::git::is_object_id(&head)) => Err(refusal(format!(
            "HEAD names no commit in 40 lower-case hexadecimal digits: {head}"
        ))),
        (Some(change), _) => Err(refusal(format!(
            "the checkout holds a tracked change, so its files are not the commit's: {change}"
        ))),
        (None, Some(entry)) => Err(refusal(format!(
            "the index marks an entry as other than a plain tracked file, so a change of it does not show: {entry}"
        ))),
        (None, None) => {
            let departs = Tree::new(top, environ).at(&head).departs(Stands::Stored)?;
            match departs {
                Some((file, Some(unread))) => Err(refusal(format!(
                    "the commit lists {file}, which {unread}: the command has not compared the entry with the checkout, so the checkout's files are not known to be the commit's"
                ))),
                Some((file, None)) => Err(refusal(format!(
                    "the checkout holds {file} otherwise than the commit lists it, by its bytes, its kind or its execute bit, where Git's status shows no change: its files are not the commit's"
                ))),
                None => Ok(head),
            }
        }
    }
}

/// `unnamed` refuses a checkout that holds, among the [`INPUTS`] of a package, an entry that
/// Git does not track. A lane that ran in the checkout built its tests from them. The
/// admission runs on the checkout too: its census and the catalog's reading
/// of a control's text open the sources of the packages under [`PACKAGES`] by their paths
/// there: a source that the census names, each `*.rs` file that the census lists under a
/// package's `src`, and the roots `lib.rs` and `main.rs` of that directory with the
/// modules and the sibling files that they declare and include. [`commit`] holds each entry
/// of the judged commit to the checkout's file and passes over a file that the commit does
/// not name, so such a file among those inputs is one that a verdict rests on and no
/// commit holds.
///
/// Git is asked once for the entries it does not track under [`PACKAGES`], with no rule of
/// an ignore file applied, since a reader opens a file whatever Git ignores, with no
/// file-system monitor and no cache of that listing to vouch for a directory, and with names
/// told apart by the case of their letters whatever the repository's setting folds: under a
/// folding setting Git lists no file whose name differs from a tracked one's by case alone,
/// which the system holds as a second file and a reader opens by its own name. A listing
/// that ends well and warns of a directory it could not open is no whole one, and its
/// silence shows no file: a directory that its owner may search and not read hides its
/// entries from Git, and a reader that is given a file's name there still opens the file. So
/// the listing's child writes no trace of Git to its error stream, and a listing with a line
/// there is refused by that line. The first
/// listed entry is refused that stands at or under one of the [`INPUTS`] of a package's
/// directory, at the package's own name or at the name of [`PACKAGES`]: Git
/// lists a link, and a directory that holds a repository of its own, as one entry, so an
/// entry at one of those names can stand for every input below it. The listing is read
/// against the index, which [`commit`] has held to the judged commit. Behind a listing that
/// names no such entry, [`kinds`] refuses the entries there that Git's listing leaves open.
///
/// An entry elsewhere refuses nothing: a file beside a package's [`INPUTS`], a build's
/// output among them, is none that the listed readers open. What still passes is a file
/// outside those names that the judged commit's own text leads a build or a reader to, among
/// them a target that a manifest places elsewhere, a file that a build script reads, a file
/// that a tracked source includes, a source that the census names by a path outside a
/// package's `src`, a module that a tracked source places elsewhere by a `path` attribute,
/// and a model under `quint/` that the listing of the Quint runner's cases reads for the
/// admission, where the judged commit lacks it and the checkout holds a copy that Git does
/// not track. A file that enters and leaves between two calls is not seen either.
///
/// # Errors
///
/// Git cannot list the entries, or lists them with a warning on its error stream, or the
/// checkout holds such an entry, which the refusal names as Git prints it; and the refusals
/// of [`kinds`].
fn unnamed(top: &Path, environ: &Environ) -> Result<(), Fault> {
    let listing = [
        "-c",
        "core.quotePath=true",
        "--work-tree=.",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "core.ignoreCase=false",
        "--no-optional-locks",
        "ls-files",
        "--others",
        "--",
        PACKAGES,
    ];
    // The listing's error stream is read as Git's warning of a directory it could not open,
    // so its child holds no variable of Git's tracing, and the shared start sets the targets
    // of the second tracing off, which a target of the configuration does not override.
    let mut silent = environ.clone();
    silent.retain(|(name, _)| !name.as_bytes().starts_with(TRACE));
    let words: Vec<&OsStr> = listing.iter().map(OsStr::new).collect();
    let done = git_ended(top, &silent, &words)?;
    let unlisted = |why: &str| {
        refusal(format!(
            "git lists no whole set of the entries it does not track under {PACKAGES}: {why}"
        ))
    };
    if !done.status.success() || !done.stderr.is_empty() {
        let warned = String::from_utf8_lossy(&done.stderr);
        let warned = warned.lines().next().unwrap_or("git ls-files failed");
        return Err(unlisted(warned));
    }
    let listed = String::from_utf8(done.stdout);
    let listed = listed.map_err(|_| unlisted("it prints a name that is no text"))?;
    // Git prints a name that holds a byte outside printable ASCII inside quotes, with each
    // such byte escaped. No escape holds a `/`, so the parts of a quoted name are the name's.
    let read = |entry: &&str| {
        let quoted = entry
            .strip_prefix('"')
            .and_then(|name| name.strip_suffix('"'));
        let mut parts = quoted.unwrap_or(entry).trim_end_matches('/').split('/');
        let (packages, package, input) = (parts.next(), parts.next(), parts.next());
        packages == Some(PACKAGES)
            && (package.is_none() || input.is_none_or(|own| INPUTS.contains(&own)))
    };
    match listed.lines().find(read) {
        None => kinds(top),
        Some(entry) => Err(refusal(format!(
            "the checkout holds {entry}, which Git does not track, at a path of the inputs of a package under {PACKAGES}: a lane that builds and the admission can read it there, and the judged commit does not hold it; commit it or take it out of the checkout"
        ))),
    }
}

/// `kinds` refuses a checkout that holds, at or under one of the [`INPUTS`] of a package's
/// directory, an entry of which the listing of [`unnamed`] says nothing. There are three: one
/// that is neither a regular file, a directory nor a link, as a FIFO, a socket or a device is;
/// one named `.git`; and a link to a directory, tracked or not, since Git lists nothing below the
/// link's path. Such a link is refused at a package's name and at the name of [`PACKAGES`] as
/// well. A reader that is given such an entry's name, or a path below it,
/// opens it. The walk reads each entry's kind from the directory that holds it and opens
/// directories alone, so it waits on no FIFO. It passes through no link, and reads the
/// [`INPUTS`] of the directories directly under [`PACKAGES`], as the listing does. Of several
/// such entries the refusal names the least by its path.
///
/// # Errors
///
/// The checkout holds such an entry, which the refusal names by its path below the top; or
/// a directory among the inputs cannot be listed.
fn kinds(top: &Path) -> Result<(), Fault> {
    const NO_FILE: [&str; 2] = [
        "neither a regular file, a directory nor a link",
        "Git lists no such entry, tracked or not, and a reader that is given its name opens it",
    ];
    const LINKED: [&str; 2] = [
        "a link to a directory",
        "Git lists nothing below this link's path, where a reader opens what stands behind it",
    ];
    const NAMED_GIT: [&str; 2] = [
        "named .git",
        "Git lists no entry of that name, and a reader that is given its path opens it",
    ];
    let listed = |path: &Path| {
        let entries =
            fs::read_dir(path).and_then(|entries| entries.collect::<io::Result<Vec<_>>>());
        entries.map_err(|error| Fault::system(path, &error))
    };
    let kind = |entry: &fs::DirEntry| {
        let kind = entry.file_type();
        kind.map_err(|error| Fault::system(&entry.path(), &error))
    };
    let packages = top.join(PACKAGES);
    let mut pending = Vec::new();
    let found = fs::symlink_metadata(&packages).map(|found| found.file_type());
    if let Ok(found) = found
        && found.is_symlink()
    {
        pending.push((packages, found));
    } else if found.is_ok_and(|found| found.is_dir()) {
        for package in listed(&packages)? {
            let found = kind(&package)?;
            if found.is_symlink() {
                pending.push((package.path(), found));
            } else if found.is_dir() {
                let inputs = INPUTS.map(|input| package.path().join(input));
                pending.extend(inputs.into_iter().filter_map(|input| {
                    let found = fs::symlink_metadata(&input).ok()?;
                    Some((input, found.file_type()))
                }));
            }
        }
    }
    let mut other = Vec::new();
    while let Some((path, found)) = pending.pop() {
        if path.ends_with(".git") {
            other.push((path, NAMED_GIT));
        } else if found.is_dir() {
            for entry in listed(&path)? {
                pending.push((entry.path(), kind(&entry)?));
            }
        } else if found.is_symlink() {
            if fs::metadata(&path).is_ok_and(|led| led.is_dir()) {
                other.push((path, LINKED));
            }
        } else if !found.is_file() {
            other.push((path, NO_FILE));
        }
    }
    match other.into_iter().min() {
        None => Ok(()),
        Some((entry, [what, why])) => {
            let entry = entry.strip_prefix(top).unwrap_or(&entry).display();
            Err(refusal(format!(
                "the checkout holds {entry}, which is {what}, at a path of the inputs of a package under {PACKAGES}: {why}; take it out of the checkout"
            )))
        }
    }
}

/// `unmoved` holds the checkout at a run's end to `judged`, the commit of its start, through
/// [`commit`]: `HEAD` names that commit and the checkout holds no tracked change, so a verdict
/// names the commit the checkout stood at behind the run as ahead of it. A lane's own run
/// takes hours, in which a checkout can move.
fn unmoved(top: &Path, environ: &Environ, judged: &str) -> Result<(), Fault> {
    match commit(top, environ)? {
        now if now == judged => Ok(()),
        now => Err(refusal(format!(
            "HEAD names another commit than at the run's start: {now}, not {judged}"
        ))),
    }
}

/// `reported` holds `own`, the name under which a lane's run reports the outcomes of the
/// judge's `target` of `package`, as the arm's plan reads it of the judged commit, to the
/// declared inventory, which lists each package's test targets by the names of their test
/// executables.
///
/// # Errors
///
/// The inventory lists no target of that name for the package, or lists one for another
/// package as well. A run names a target by
/// its executable alone, so the outcomes of two targets of one name are not told apart.
pub(super) fn reported(
    inventory: &Value,
    package: &str,
    target: &str,
    own: &str,
) -> Result<(), Fault> {
    let unmapped = |why: String| {
        refusal(format!(
            "the lane's run names no one target for the judge's {package} {target}: {why}"
        ))
    };
    let packages = match inventory {
        Value::Object(inventory) => inventory.get(ORDINARY),
        _ => None,
    };
    let lists = |listed: &Value| match listed {
        Value::Object(listed) => {
            texts(listed.get("targets")).is_some_and(|names| names.contains(&own))
        }
        _ => false,
    };
    let holders: Vec<&Text> = match packages {
        Some(Value::Object(packages)) => {
            let holders = packages.iter().filter(|(_, listed)| lists(listed));
            holders.map(|(name, _)| name).collect()
        }
        _ => Vec::new(),
    };
    match holders[..] {
        [holder] if *holder == package => Ok(()),
        [] | [_] => Err(unmapped(format!(
            "{INVENTORY} lists no target {own} for the package {package}"
        ))),
        _ => Err(unmapped(format!(
            "{INVENTORY} lists a target {own} for {} packages",
            holders.len()
        ))),
    }
}

/// `verdict` decides a row's outcome from what `credit` returned for the lane run. Of the
/// refusals, in their order, the passed-over ones and the ones under another record than the
/// row's are stepped past, and the first other one decides: a mismatch where it names the
/// row's record for a test or a control with no `ok` outcome, an incomplete run for a timeout
/// or an exhausted search, and a tool failure otherwise. An exact test with no `ok` outcome in
/// the lane's receipt, or with none under the judge's own target, by the name the run holds
/// as [`Run::reported`] and the
/// names the run passed under each target, is the selection's own refusal, a mismatch, as a
/// record's test is under its record: a name that passed in another target of the lane's run
/// credits no row that names this one. A record's test is judged by its name, as `credit`
/// judges it: the inventory binds a record's tests to their targets. With none of these, a
/// run with a refusal of any kind is a tool failure. It gives the run's first refusal that
/// [`Arm::passed_over`] does not name, and the first of all where the arm names each, so a
/// refusal that the lane's own stop caused is not given as what stopped the lane. A record
/// the run did not judge is a tool failure as well. What is left is credited, its detail the
/// selection's entries
/// behind `credited at <revision>` and ahead of each record of `assumed`. Where the run is
/// `mutated`, one under `--mutant`, what is a mismatch otherwise is a tool failure: the
/// mutant is applied behind a credited judgment alone, so the run gives no verdict on it.
pub(super) fn verdict(
    run: &Run<'_>,
    arm: &dyn Arm,
    lane: &Judged,
    assumed: &[&str],
    mutated: bool,
) -> Result<Verdict, Fault> {
    let judge = run.judge;
    let unmet = match mutated {
        true => Outcome::Failure,
        false => Outcome::Mismatch,
    };
    let ended =
        |outcome, code: &str, reason: &str| Ok(Verdict::ended(judge, outcome, code, reason));
    let names = |refused: &Refused| match (&refused.record, judge.record()) {
        (Value::String(named), Some(own)) => *named == own,
        _ => false,
    };
    let stands = |refused: &&Refused| {
        let passed = PASSED_OVER.contains(&refused.code) || arm.passed_over(refused, &lane.receipt);
        !passed && (refused.record == Value::Null || names(refused))
    };
    if let Some(decides) = lane.refusals.iter().find(stands) {
        let outcome = match decides.code {
            MISSING if names(decides) => unmet,
            code if STOPPED.contains(&code) => Outcome::Incomplete,
            _ => Outcome::Failure,
        };
        return ended(outcome, decides.code, &said(&decides.reason).to_string());
    }
    let (subject, job, commit) = (judge.subject(), judge.job, run.commit);
    let mut parts = vec![format!("{subject}: {job} credited at {commit}")];
    if let Selection::Exact { tests, .. } = &judge.selection {
        let executed = Executed::of(members(&lane.receipt)?)?;
        let own = run.reported.as_deref().unwrap_or_default();
        let passed = lane.passed.iter().find(|(name, _)| *name == own);
        let passed = passed.map_or(&[][..], |(_, names)| names.as_slice());
        for test in tests {
            let name = Text::from(*test);
            let within = passed.contains(&name);
            if executed.lacks(&Value::String(name))? || !within {
                let place = match within {
                    true => String::new(),
                    false => format!(" under the target {own} of the lane's run"),
                };
                let reason = format!("{test} has no ok outcome{place}");
                return ended(unmet, MISSING, &reason);
            }
            parts.push(arm.entry(run.checkout, test)?);
        }
    }
    let own = |refused: &&Refused| !arm.passed_over(refused, &lane.receipt);
    if let Some(first) = lane.refusals.iter().find(own).or(lane.refusals.first()) {
        let reason = said(&first.reason);
        let reason = format!(
            "{reason}; no refusal names the row's selection, and a run with a refusal credits none"
        );
        return ended(Outcome::Failure, first.code, &reason);
    }
    if let Selection::Record(own) = judge.selection {
        let own =
            |held: &&Value| matches!(held, Value::Object(held) if text(held, "id") == Some(own));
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
    parts.extend(assumed.iter().map(|id| format!("assumes {id}")));
    let detail = parts.join("; ");
    Ok(Verdict {
        outcome: Outcome::Credited,
        detail,
        said: String::new(),
    })
}

fn searched(
    mut judged: Verdict,
    assumed: &[&str],
    search: impl FnOnce() -> Result<Option<String>, Fault>,
) -> Result<Verdict, Fault> {
    let credited = judged.outcome == Outcome::Credited;
    if !(credited || judged.outcome == Outcome::Mismatch) {
        return Ok(judged);
    }
    let Some(search) = search()? else {
        return Ok(judged);
    };
    let assumes: String = assumed.iter().map(|id| format!("; assumes {id}")).collect();
    let head = judged.detail.strip_suffix(&assumes).filter(|_| credited);
    judged.detail = match head {
        Some(head) => format!("{head}; {search}{assumes}"),
        None => format!("{}; {search}", judged.detail),
    };
    Ok(judged)
}

pub(super) fn weighed(
    run: &Run<'_>,
    arm: &dyn Arm,
    lane: &Judged,
    assumed: &[&str],
    mutated: bool,
    search: impl FnOnce() -> Result<Option<String>, Fault>,
) -> Result<Verdict, Fault> {
    let live = searched(verdict(run, arm, lane, assumed, false)?, assumed, search)?;
    match (mutated, live.outcome) {
        (true, Outcome::Mismatch) => verdict(run, arm, lane, assumed, true),
        _ => Ok(live),
    }
}

/// `live` judges the row on one lane run, through the read-only path of `credit` with the
/// receipt the lane's receipt step saved in the run's evidence: the stored run whose evidence
/// `stored` names, where the arm binds it to a commit by [`Arm::bound`], or a run of the lane's
/// own recipe in a clean scratch copy of the judged
/// commit, which is removed behind the judgment. It hands `credit` the judge's module, so
/// that `credit` holds the run's receipt to the module the row names. A recipe that a signal
/// interrupted is an
/// incomplete run. `mutated` says that the run is one under `--mutant`, as [`verdict`] reads
/// it.
///
/// Beside the verdict stands the SHA-256 of the lane's saved receipt, of the bytes that this
/// judgment read, a stored run's and a clean-tree run's alike: the copy's evidence goes with
/// the copy. It is `None` for a recipe that a signal interrupted, whose evidence is not judged.
fn live(
    run: &Run<'_>,
    arm: &dyn Arm,
    stored: Option<&Path>,
    assumed: &[&str],
    mutated: bool,
) -> Result<(Verdict, Option<String>), Fault> {
    let judged_from = |evidence: &Path, record: Option<String>, clean_tree: bool| {
        let (job, revision) = (Text::from(run.judge.job), Text::from(run.commit));
        let module = run.judge.module.map(Text::from);
        let saved = named(evidence, "receipt.json");
        let (saved, read_only) = (Some(saved.as_os_str()), true);
        let lane = ("credit", &job, module.as_ref(), evidence, saved, read_only);
        let lane = judged(run.checkout, lane, Vec::new(), &revision, run.environ)?;
        let judged = weighed(run, arm, &lane, assumed, mutated, || {
            arm.search(evidence, &lane.receipt, clean_tree)
        })?;
        if let Some(record) = record.filter(|_| judged.outcome != Outcome::Failure) {
            binds(&lane.receipt, &record)?;
        }
        Ok((judged, lane.imported_sha256))
    };
    if let Some(evidence) = stored {
        open_evidence(evidence, false)?;
        let record = arm.bound(run.commit, evidence)?;
        return judged_from(evidence, record, false);
    }
    arm.unstored()?;
    Scratch::within(run.top, run.environ, run.commit, |copy| {
        let evidence = copy.beside("evidence");
        match arm.recipe(run, copy, &evidence)? {
            None => {
                let judged = judged_from(&evidence, None, true);
                let failed = match &judged {
                    Ok((judged, _)) => judged.outcome == Outcome::Failure,
                    Err(_) => true,
                };
                let report = fs::symlink_metadata(named(&evidence, "report.json"));
                let unreported = report.is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
                if !(failed && unreported) {
                    return judged;
                }
                let tree = copy.tree();
                let ended = first_ended(tree.parent().unwrap_or(&tree));
                match judged {
                    Ok((mut judged, imported_sha256)) => {
                        judged.said = format!("{}; {ended}", judged.said);
                        Ok((judged, imported_sha256))
                    }
                    Err(fault) => Err(Fault::new(
                        fault.class(),
                        text!(fault.reason(), "; ", ended),
                    )),
                }
            }
            Some(reason) => {
                let stopped = Outcome::Incomplete;
                let stopped = Verdict::ended(run.judge, stopped, "interrupted", &reason);
                Ok((stopped, None))
            }
        }
    })
}

/// `frozen` reads the run's project file as the judged commit holds it, the file the judge
/// names or the `project.yaml` beside the ledger, through the pointer rule's reader of the
/// list, and returns its path with whether an item of its `frozen_paths` covers the mutant's
/// target as the pointer rule's comparison covers a file: an item that names the one file
/// covers it, and an item of a directory, written with its `/`, covers each file under the
/// directory and no file of the directory's own name. So the command changes a file only
/// where the admission holds that file under a standing credit.
///
/// # Errors
///
/// The commit holds no such file, or the file gives no list that the pointer rule reads.
fn frozen(judge: &Judge<'_>, side: &Side<'_>, target: &str) -> Result<(String, bool), Fault> {
    let beside = beside(judge.ledger, "project.yaml");
    let project = judge.project.unwrap_or(&beside);
    let source = side.file(project)?;
    let unfiled = || {
        refusal(format!(
            "the project file {project} is no file of the judged commit"
        ))
    };
    let source = source.ok_or_else(unfiled)?;
    let unlisted = |reason: String| {
        refusal(format!(
            "the project file {project} gives no frozen_paths: {reason}"
        ))
    };
    let text = std::str::from_utf8(&source);
    let text = text.map_err(|error| unlisted(format!("it is no UTF-8: {error}")))?;
    let items = frozen_paths(text).map_err(unlisted)?;
    let covers = |item: &String| {
        let rest = target.strip_prefix(item.as_str());
        rest.is_some_and(|rest| item.ends_with('/') || rest.is_empty() || rest.starts_with('/'))
    };
    Ok((project.to_owned(), items.iter().any(covers)))
}

/// `unexpected` says why `expect`, the expected text of a row's mutant, is none by which the
/// command takes a rejection, in the words that follow "a mutant", and `None` for a text it
/// takes: one that holds a character other than white space, no control character, neither
/// of the two line separators, at which the reader of a quoted output and the arm's own
/// parting of a stream end a line, no white space at its ends and no replacement
/// character, so that a line of a test's output holds it as the report publishes that line,
/// and no absolute path, by the reading of a receipt's key ([`absolute`]): a rejection's
/// detail holds the text as words of its own behind the failed test's id, so a word of it
/// that opens with `/` is one no key holds, though the test's line may hold it inside a
/// relative path.
/// [`stated`] refuses a row by it, and the pointer rule of the admission holds a row's
/// `mutant.expect` to it, so that no row is admitted on which the command ends at exit 2 for
/// its expected text at every commit.
pub(super) fn unexpected(expect: &str) -> Option<&'static str> {
    let parts = |c: char| c.is_control() || is_line_break(u32::from(c));
    if expect.trim().is_empty() {
        Some("with no expected text, so no line of its own check rejects it")
    } else if expect.contains(parts) {
        Some(
            "whose expected text holds a control character or a line separator, which no line of a report holds",
        )
    } else if expect != expect.trim() {
        Some(
            "whose expected text, its mutant.expect, opens or ends with white space, which a report's line does not keep at its ends",
        )
    } else if expect.contains(char::REPLACEMENT_CHARACTER) {
        Some(
            "whose expected text, its mutant.expect, holds the replacement character, which the reading of a line that is no UTF-8 writes into it",
        )
    } else if absolute(expect) {
        Some(
            "whose expected text, its mutant.expect, holds an absolute path, which no receipt's key holds",
        )
    } else {
        None
    }
}

/// `formed` returns the statement's path and the mutant of `row`.
pub(super) fn formed(row: &Object) -> Result<(&str, Mutant<'_>), String> {
    let member = |holder: &str, name: &str| match row.get(holder) {
        Some(Value::Object(holder)) => text(holder, name),
        _ => None,
    };
    let path = |holder: &str| member(holder, "path").filter(|path| plain(path));
    let held = [
        path("statement"),
        path("mutant"),
        member("mutant", "old"),
        member("mutant", "new"),
        member("mutant", "expect"),
    ];
    let [
        Some(statement),
        Some(path),
        Some(old),
        Some(new),
        Some(expect),
    ] = held
    else {
        let lacked = STATED.iter().zip(&held).filter(|(_, held)| held.is_none());
        let lacked: Vec<&str> = lacked.map(|(name, _)| *name).collect();
        return Err(format!("lacks {}: {STATED_FORM}", lacked.join(", ")));
    };
    if let Some(why) = unexpected(expect) {
        return Err(format!("holds a mutant {why}"));
    }
    let lines = [(old, STATED[2]), (new, STATED[3])];
    if let Some((_, member)) = lines.iter().find(|(text, _)| text.contains('\n')) {
        return Err(format!(
            "holds a mutant whose {member} holds a line feed: a mutant is one line"
        ));
    }
    if old.is_empty() {
        return Err(
            "holds a mutant whose mutant.old is empty, which stands once in no file".to_owned(),
        );
    }
    if old == new {
        return Err(
            "holds a mutant whose mutant.new is its mutant.old, so it changes nothing".to_owned(),
        );
    }
    let mutant = Mutant {
        path,
        old,
        new,
        expect,
    };
    Ok((statement, mutant))
}

/// `stated` reads from `doc`, a verification ledger, the row that `asked` names: its
/// statement's path, its mutant and the records it assumes.
///
/// # Errors
///
/// The ledger holds no such row; the row's judge is none of [`JUDGE_FORM`] or differs from
/// `asked`; the row lacks a statement path below the top or a mutant of such a path, an old,
/// a new and an expected text that [`unexpected`] takes; the mutant's old or new text holds a
/// line feed, where a mutant is one line; its assumptions are no list of texts; it assumes a
/// record by an id that is none of the form of [`valued`], which a detail would hold as other
/// than one entry or as an absolute path; or it assumes
/// a record and is not of strength `sampled`.
fn stated<'a>(
    doc: &'a Value,
    asked: &Judge<'_>,
) -> Result<(&'a str, Mutant<'a>, Vec<&'a str>), Fault> {
    let (ledger, id) = (asked.ledger, asked.row);
    let row = entry(doc, "rows", id);
    let row = row.ok_or_else(|| refusal(format!("{ledger} holds no row {id}")))?;
    let differs = match judge(row) {
        Some(own) if own == *asked => None,
        Some(own) => Some(format!(
            "is `{}`, not the command's words",
            own.words().join(" ")
        )),
        None => Some(format!("is not {JUDGE_FORM}")),
    };
    if let Some(differs) = differs {
        return Err(refusal(format!("the judge of the row {id} {differs}")));
    }
    let (statement, mutant) = formed(row).map_err(|why| refusal(format!("the row {id} {why}")))?;
    let assumed = assumed(row).ok_or_else(|| {
        refusal(format!(
            "the assumptions of the row {id} are no list of texts"
        ))
    })?;
    if let Some(named) = assumed.iter().find(|named| !valued(named)) {
        return Err(refusal(format!(
            "the row {id} assumes a record whose id is no {VALUED}, which a detail holds as one entry: {named:?}"
        )));
    }
    if !assumed.is_empty() && !sampled(row) {
        return Err(refusal(format!(
            "the row {id} assumes a record, which a row of strength sampled alone may"
        )));
    }
    Ok((statement, mutant, assumed))
}

/// `report` is the run's report: one JSON object on standard output with the exit code, the
/// row `id`, the `mode`, as `evidence` whether the lane run was a stored one or the command's
/// own from a clean tree, or that the run judged `none`, the outcome, the detail line, the
/// receipt's place and, as `said`,
/// what an incomplete run, a tool failure or a mutant's rejection says beside its detail, and for every
/// outcome but credited the outcome, the detail and that text on standard error.
fn report(id: &str, mode: &str, evidence: &str, verdict: &Verdict, place: Option<&Path>) -> Output {
    let Verdict {
        outcome,
        detail,
        said,
    } = verdict;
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
    let beside = (!said.is_empty()).then(|| string(said));
    doc.insert("said", beside.unwrap_or(Value::Null));
    let stderr = match outcome {
        Outcome::Credited => String::new(),
        _ if said.is_empty() => format!("{TOOL}: {}: {detail}\n", outcome.word()),
        _ => format!("{TOOL}: {}: {detail}: {said}\n", outcome.word()),
    };
    Output {
        code: outcome.exit(),
        stdout: json::line_sorted(&Value::Object(doc)) + "\n",
        stderr,
    }
}

/// `ran` runs the steps of one row's judgment in this order: Git's trace variables, the command's
/// words, the receipt's place, the one commit, the row of the named ledger, the digests of the row's two files, the
/// files that the judged commit holds as regular files and the entries among a package's
/// inputs that Git does not track, the
/// run's one temporary directory, by [`temporary`], the project file, under `--mutant` the
/// mutant's request, the stored evidence's directory, the files of the checker jobs'
/// declarations that the admission reads, the catalog's admission, the judge's record, the arm's plan, which reads the target of exact
/// tests of the judged commit and under `--mutant` refuses a mutant run ahead of
/// any run, the live judgment, the mutant, and the receipt. The place is taken behind the
/// command's words: words that [`asked`] refuses reach no place, so no file is touched and a
/// receipt of an earlier run stays where it stood, as for the words that the tool's argument
/// reader refuses. A run that takes the place and ends at a later step leaves no file
/// there; a place that [`placed`] refuses is left as it stood. The tool's argument reader
/// stands ahead of this function: words that it refuses, an option of another command, an
/// unknown option, an ambiguous prefix and an option with no operand among them, reach no step
/// here, so no place is
/// known and no file is touched, and a receipt of an earlier run stays where it stood. Every
/// run installs the signal handlers behind its reading of the receipt's place and of its
/// words and ahead of its read of the commit that `HEAD` names: so ahead of the opening comparison,
/// of the admission's census, of each scratch copy and of the closing comparison. Ahead of
/// the handlers a signal ends the command as it ends any process. A signal that the command
/// records and that ends none of its children leaves the run to its end, where it ends as
/// incomplete; one that also ends a Git child of an opening read, or that reaches the
/// census, whose own guard stops its child, ends the run by that step's failure, at exit 2
/// with no receipt. Under `--mutant` a live
/// mismatch is a tool failure, and a live tool failure or incomplete run stands as it is; the
/// credited live verdict's detail is held to [`keyed`] ahead of the mutant's run, whose own
/// detail takes its place. A
/// signal recorded by the end of a judgment that credited or rejected ends the run as
/// incomplete, ahead of the mutant's copy and ahead of the verdict. A closing comparison of
/// the checkout that fails with a signal recorded ends the run as incomplete as well, with
/// the comparison's failure beside the signal and with no receipt: a signal that reaches the
/// command can end a Git child of the comparison, and no comparison then holds the checkout
/// to the commit that a receipt would name. A mutant run writes its
/// receipt only behind the arm's run of the mutant's line, so none stands for a line that was
/// never applied: an arm that a signal interrupts ahead of that line, in its reading of a
/// record's targets, says so, and the run ends as incomplete with no receipt.
/// Git reads the judged commit with replace refs off, so the commit's id binds the
/// bytes judged, and with no work tree or index named in the environment, so the checkout it
/// reads is the one judged. The lane, the reading of a package's targets and a rerun start
/// with each target of Git's second tracing that the caller leaves unset or empty set off,
/// by [`untraced`], so a Git process that inherits them from one of the three writes no
/// trace to a target of a Git configuration; a tool that the admission or the read-only
/// path of `credit` starts, a lane's judge and the listing of a runner's cases among them,
/// starts in this process's environment with those targets set off as well, without the
/// variables that name a repository and without the names of a shell's start-up files, by
/// [`Starts::run`](super::starts::Starts::run). The detail is one line.
///
/// # Errors
///
/// A request the command refuses: a trace variable of Git's that names a file, ahead of every
/// other step, and the refusals of [`asked`], ahead of the receipt's place, so that a file at
/// that place stays as it stood; a receipt named twice or at no
/// path, at a place inside the tree, its Git directories or the evidence, or in or below a
/// directory that another user owns or can write; an `EVIDENCE`
/// that is set and empty, that names no directory, or whose directory holds no
/// `receipt.json`; a head that names no one commit; a ledger that is no
/// verification ledger of the commit and the refusals of [`stated`]; a job no arm serves, or
/// exact tests for an arm that judges records alone; a file of the row, a project file, one
/// of the five declared inputs (the inventory, the registry, the catalog, the hosted workflow
/// and the lane's script), the lock file, the root manifest, the census's declaration or a
/// file that the arm declares beside them, as the
/// Quint lane's declaration of pins and blocked cases, that
/// the commit lacks as a regular file; a file that the admission reads by its path in the
/// checkout for a checker job that a record of the catalog names or that the workflow
/// credits by profiles, by [`Checkout::checker_files`], that the commit lacks as a regular
/// file, for a row of every lane; an entry among the inputs of a package that Git does
/// not track, by [`unnamed`], ahead of the admission and again at the run's end; a link of the
/// judged commit whose target leads or can lead outside that commit, by [`tethered`] for a run
/// on a stored lane run and at the copy's making for every other; a temporary directory that the
/// command's environment and its process name differently, that stands inside
/// the tree, one of its Git directories or the stored evidence, or whose name another user
/// can replace, by [`temporary`],
/// ahead of the admission, whose census writes there; a catalog the admission refuses or that lacks an assumed record; a
/// judge that selects a record that the catalog lacks or holds under another job than the
/// judge's, for every arm and ahead of the live judgment; exact
/// tests of a target that the judged commit does not hold, by the arm's plan, or that the
/// lane's run reports under no one name, by [`reported`]; under
/// `--mutant` a target no frozen path covers, an old text that does not stand once, and a
/// selection the arm cannot rerun; a verdict whose detail holds an absolute path; a checkout
/// whose head moved or that gained a tracked change during the run, or whose closing
/// comparison fails otherwise, with no signal recorded; and the
/// refusals of the arm's runs.
fn ran(top: &Path, values: &Values, environ: &Environ) -> Result<Output, Fault> {
    let (started, clock) = (stamp_now(), Instant::now());
    // A trace variable of Git's whose value is an absolute path has each Git child append its
    // trace to that file, or write files into that directory: a file the command did not ask
    // for, ahead of and behind its reading of the receipt's place. Git's manual names the
    // variables, each of which opens with `GIT_TRACE`; a value that sends the trace to
    // standard error or to a descriptor names no file and stays the caller's.
    let traced = |(name, value): &&(OsString, OsString)| {
        name.as_bytes().starts_with(TRACE) && value.as_bytes().starts_with(b"/")
    };
    if let Some((name, _)) = environ.iter().find(traced) {
        return Err(refusal(format!(
            "{} names a file: each Git call of the command would write its trace there, a file the command does not write; unset it, or send the trace to standard error",
            name.to_string_lossy()
        )));
    }
    let mut environ = environ.clone();
    environ::set(&mut environ, "GIT_NO_REPLACE_OBJECTS", "1".into());
    // A target of Git's second tracing that a Git configuration names, the caller's own, the
    // system's or one below the caller's directory of configuration files, has each Git
    // process that reads it append its trace to that file, as a trace variable does. The
    // lane, the reading of a package's targets and a rerun, whose reproducer asks Git for
    // the tree's status and revision, start in this copy of the environment, which holds
    // the three targets set off where the caller leaves them unset or empty: a Git process
    // that inherits them writes no such trace. A tool that the admission or the read-only
    // path of `credit` starts holds none of this copy: its start sets the same targets off
    // in this process's environment.
    untraced(&mut environ);
    // A caller's environment, a hook of Git among the callers, can name another repository,
    // work tree, index or object store than the checkout's own. The command's Git calls and
    // the children it starts in its own copy of the environment run without those variables:
    // the check that the checkout holds no tracked change reads the files and the index of
    // the checkout that the command judges, and the lane, the reading of a package's targets
    // and a rerun, whose reproducer asks Git for the tree's status and revision, read the
    // repository of the scratch copy they run in. The names of a shell's start-up files go
    // with them, ahead of the command's first Git call: a shell that Git starts, for a filter
    // or a hook of the repository's configuration, would run the caller's file, as a child
    // of the arm would. A tool that the admission or the read-only path of `credit` starts
    // holds this process's environment without the same variables, by its start.
    for name in REPOSITORY_VARIABLES.iter().chain(&STARTUP_FILES) {
        environ::remove(&mut environ, name);
    }
    let environ = &environ;
    // The words come ahead of the place: a run whose words are refused has asked for no
    // judgment, and removes no receipt of an earlier run.
    let asked = asked(values)?;
    let evidence = environ::get(environ, "EVIDENCE");
    let stored = evidence.filter(|named| !named.is_empty());
    let stored = stored.map(PathBuf::from);
    let mut closed = vec![top.to_owned()];
    for directory in ["--absolute-git-dir", "--git-common-dir"] {
        closed.push(top.join(git_path(top, environ, directory)?));
    }
    closed.extend(stored.clone());
    let place = match values.all("--receipt") {
        [] => None,
        [path] if !path.is_empty() => Some(placed(Path::new(path), &closed)?),
        _ => return Err(refusal("row takes --receipt once, with the path of a file")),
    };
    let (ledger, id, job) = (asked.ledger, asked.row, asked.job);
    if evidence.is_some() && stored.is_none() {
        let unset = "EVIDENCE is set and names no directory; unset it to run the lane's recipe";
        return Err(refusal(unset));
    }
    // Every run holds the handlers from here, ahead of its read of the commit that `HEAD`
    // names and of every read of the checkout's files behind it: the
    // opening comparison of the checkout with its commit, the listing of the inputs that Git
    // does not track and the admission's census each take the time in which a signal can
    // arrive, as the closing comparison does. The census holds a guard of its own over its
    // child and hands a signal that it recorded on to these handlers at its end.
    let unheld = |error| refusal(format!("no signal handler stands: {error}"));
    process::install_handlers().map_err(unheld)?;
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
    if asked.record().is_none() && !arm.exact() {
        return Err(refusal(format!(
            "the judge selects exact tests, which the arm of the job {job} does not judge"
        )));
    }
    let filed = |path: &str, shown: &str| {
        let unfiled = || refusal(format!("{shown} is no regular file of the judged commit"));
        side.file(path)?.ok_or_else(unfiled)
    };
    let (statement_bytes, target) = (
        filed(statement, &format!("the row's statement.path {statement}"))?,
        filed(
            mutant.path,
            &format!("the row's mutant.path {}", mutant.path),
        )?,
    );
    let inputs = [
        (statement, hexdigest(&statement_bytes)),
        (mutant.path, hexdigest(&target)),
    ];
    // The declared inputs are read by their paths in the checkout, which the run holds to the
    // judged commit's entries and to nothing the commit does not name: each is a regular file
    // of that commit, so none is a file that no commit holds or a link that a read or a child
    // of the lane would follow. So is the lock file: a link there compares equal by its text,
    // and the Cargo of a copy follows it. So is the manifest at the top: a copy of a commit
    // with none there is a directory from which Cargo describes a workspace above the copy.
    // So is the census's declaration, which the admission's census reads by its path in the
    // checkout, as the admission reads the catalog. So is each file that the arm declares beside the
    // six, which the admission and the lane's judge read by its path as well: the comparison
    // of the checkout with the commit passes over a file that the commit does not name, so a
    // copy of such a file that no commit holds would supply what the row is judged by.
    let six = [INVENTORY, REGISTRY, CATALOG, WORKFLOW, LANE_SCRIPT, LOCK];
    let further = [MANIFEST, CENSUS];
    for declared in six.into_iter().chain(further).chain(arm.declared()) {
        filed(declared, declared)?;
    }
    // The admission reads files of the packages by their paths in this checkout. An entry at
    // the four names of a package that Git does not track here ends the run ahead of the
    // admission, with no receipt and no child of the lane. This look says nothing of the
    // checkout that a stored run was built in.
    unnamed(top, environ)?;
    // A link is compared by its own text and never by what it leads to. A run from a clean
    // tree holds the judged commit's links to the commit where it makes its copy; a run on a
    // stored lane run may make no copy, and holds them here, ahead of the admission and of a
    // credit.
    if stored.is_some() {
        tethered(top, environ, &commit)?;
    }
    // The run makes its own files under one temporary directory: the admission's census
    // stages two files there on every run, a run on a stored lane run among them, and a
    // scratch copy stands there. The directory is resolved and checked once, here, ahead of
    // the census: the command's environment and its process name one directory, it stands
    // outside the tree, its Git directories and the stored evidence, and no other user can
    // replace its name. From here the run's environment names that directory as resolved,
    // and the census is given it, so neither writer takes another directory.
    let root = temporary(environ, &std::env::temp_dir(), &closed)?;
    let mut rooted = environ.clone();
    environ::set(&mut rooted, "TMPDIR", root.clone().into_os_string());
    let environ = &rooted;
    let (project, covered) = frozen(&asked, &side, mutant.path)?;
    let mutated = values.flag("--mutant");
    if mutated {
        let path = mutant.path;
        if !covered {
            return Err(refusal(format!(
                "no item of frozen_paths of the project file {project} covers the mutant's target {path}"
            )));
        }
        let text = String::from_utf8(target);
        let text = text.map_err(|_| refusal(format!("{path} is no UTF-8 text")))?;
        mutant.applied(&text)?;
    }
    if let Some(named) = &stored {
        let shown = named.display();
        let stands = match fs::metadata(named) {
            Ok(found) if found.is_dir() => None,
            Ok(_) => Some("is no directory".to_owned()),
            Err(error) => Some(format!("cannot be read as a directory: {error}")),
        };
        if let Some(why) = stands {
            return Err(refusal(format!(
                "EVIDENCE names {shown}, which {why}; name the evidence directory of a stored lane run, or unset EVIDENCE to run the lane's recipe"
            )));
        }
        let saved = fs::symlink_metadata(named.join("receipt.json"));
        if saved.is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
            return Err(refusal(format!(
                "EVIDENCE names {shown}, which holds no receipt.json: a stored lane run holds the receipt that the lane's receipt step, {TOOL} credit, saved in its evidence directory"
            )));
        }
    }
    let checkout = Checkout::read(top)?;
    // The admission's judgment of the catalog reads a checker's declaration by its path in
    // the checkout for each checker job that a record names or the workflow credits by
    // profiles, whatever lane the row is of. Each such file is held to the judged commit as
    // the declared inputs are, ahead of the admission: a copy that the checkout holds and no
    // commit names, or a link there, supplies the tests or the profiles of no admission.
    for declared in checkout.checker_files()? {
        filed(declared, declared)?;
    }
    if let Some(refused) = admission_refusals(&checkout, &root)?.first() {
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
    // The record that a judge selects is a record of the judge's own job. The live judgment
    // takes a refusal of the whole lane run ahead of its look into the records that the run
    // judged, so a run that stopped would end as incomplete, with a receipt, a row whose
    // judge selects a record that the catalog lacks or that another lane judges.
    if let Some(own) = asked.record() {
        let lane = match record(&checkout.catalog, own)? {
            Some(Value::Object(held)) => text(held, "job"),
            _ => {
                return Err(refusal(format!(
                    "the judge of the row {id} selects the record {own}, which the catalog lacks"
                )));
            }
        };
        if lane != Some(job) {
            return Err(refusal(format!(
                "the judge of the row {id} selects the record {own}, which is no record of the job {job}: the catalog holds it under {}",
                lane.map_or("no job".to_owned(), |lane| format!("the job {lane}"))
            )));
        }
    }
    let mut run = Run {
        top,
        environ,
        checkout: &checkout,
        commit: &commit,
        side,
        judge: &asked,
        mutant,
        reported: None,
    };
    let mut stopped = None;
    // The judge's own target is resolved ahead of the lane's run, which takes the lane's whole
    // time from a clean tree: a target that the judged commit does not hold, or that the
    // lane's run reports under no one name, credits nothing.
    match arm.planned(&run, mutated)? {
        Ok(own) => run.reported = own,
        Err(reason) => stopped = Some(reason),
    }
    if let (
        Selection::Exact {
            package, target, ..
        },
        Some(own),
    ) = (&asked.selection, &run.reported)
    {
        reported(&checkout.inventory, package, target, own)?;
    }
    // A signal in the arm's plan ends the run ahead of the lane run's judgment, so its report and its
    // receipt name no lane run.
    let planned = stopped.is_none();
    let (mut judged, lane_receipt) = match stopped {
        Some(reason) => {
            let stopped = Verdict::ended(&asked, Outcome::Incomplete, "interrupted", &reason);
            (stopped, None)
        }
        None => live(&run, arm, stored.as_deref(), &assumed, mutated)?,
    };
    let mut applied = false;
    if mutated {
        judged = match (judged.outcome, INTERRUPT.recorded()) {
            (Outcome::Credited, None) => {
                keyed(id, &one_line(&judged.detail))?;
                match arm.mutant(&run)? {
                    Ok(verdict) => {
                        applied = true;
                        verdict
                    }
                    Err(reason) => {
                        Verdict::ended(&asked, Outcome::Incomplete, "interrupted", &reason)
                    }
                }
            }
            (Outcome::Credited, Some(signal)) => {
                let reason = format!("signal {signal} ahead of the mutant's run");
                Verdict::ended(&asked, Outcome::Incomplete, "interrupted", &reason)
            }
            _ => judged,
        };
    }
    // A signal recorded by now ends the run as incomplete and not as the verdict it
    // interrupted. The record is read twice: ahead of the closing comparison, and behind it,
    // since that comparison reads the checkout's every entry and takes the time in which a
    // signal can arrive. Beside it the packages' inputs are asked once more
    // for an entry that Git does not track: one that entered during the run and stands at its
    // end gives no receipt. Where the comparison or that listing fails and a signal is
    // recorded, the run ends as incomplete, with the failure beside the signal: a signal that
    // reaches the command reaches its Git children as well, as a terminal's interrupt does,
    // and ends a comparison that way. Such a run writes no receipt, since no comparison held
    // the checkout to the commit that a receipt would name. With no signal recorded the
    // failure ends the run as its own refusal.
    let settled = |judged: Verdict| match (judged.outcome, INTERRUPT.recorded()) {
        (Outcome::Credited | Outcome::Mismatch, Some(signal)) => {
            let reason = format!("signal {signal} ahead of the verdict");
            Verdict::ended(&asked, Outcome::Incomplete, "interrupted", &reason)
        }
        _ => judged,
    };
    let mut judged = settled(judged);
    let mut compared = false;
    if judged.outcome != Outcome::Failure {
        keyed(id, &one_line(&judged.detail))?;
        let closing = unmoved(top, environ, &commit).and_then(|()| unnamed(top, environ));
        let closing = closing.and_then(|()| arm.closing(&run));
        judged = match (closing, INTERRUPT.recorded()) {
            (Ok(()), _) => {
                compared = true;
                settled(judged)
            }
            (Err(fault), Some(signal)) => {
                let reason = format!(
                    "signal {signal} ahead of the verdict, and the closing comparison of the checkout did not pass: {}",
                    fault.reason()
                );
                Verdict::ended(&asked, Outcome::Incomplete, "interrupted", &reason)
            }
            (Err(fault), None) => return Err(fault),
        };
    }
    let (outcome, detail) = (judged.outcome, one_line(&judged.detail));
    let mode = if mutated { "mutant" } else { "live" };
    let evidence = match (planned, stored) {
        (false, _) => "none",
        (true, Some(_)) => "stored",
        (true, None) => "clean-tree",
    };
    let place = place.filter(|_| compared && applied == mutated);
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
            evidence,
            lane_receipt: lane_receipt.as_deref(),
        };
        written(place, &receipt)?;
    }
    let verdict = Verdict {
        outcome,
        detail,
        said: one_line(&judged.said),
    };
    Ok(report(id, mode, evidence, &verdict, place.as_deref()))
}

/// `row_command` judges the row `values` name and returns its [`report`]. Exit 0 is credited,
/// 1 a mismatch, 3 an incomplete run and 2 a tool failure. A request the command refuses and a
/// fault of the judgment end as a crash document of one line, exit 2, and write no receipt;
/// [`ran`] states what such a run leaves at the receipt's place.
pub(super) fn row_command(top: &Path, values: &Values, environ: &Environ) -> Output {
    ran(top, values, environ).unwrap_or_else(|fault| {
        let reason = one_line(&fault.reason().to_string());
        crashed("row", &Fault::new(fault.class(), reason), String::new())
    })
}
