//! The campaign commands of one run, in order: the worker's listing, the sweep of a new root,
//! `sweep-status`, `confirm` and `findings`, each run from the harness's own copy of the campaign
//! binary, and the evidence copies a sweep's exit calls for.
//!
//! The harness omits wall-clock fields from evidence copies and `history.jsonl`. Sweep exit codes 2
//! and 3 indicate root rejection. The harness skips group cleanup after those exits. After any other
//! sweep exit and after any end of `confirm`, the harness counts and kills the groups that command
//! made before it reads anything else.
//!
//! The harness's process ignores SIGXFSZ ahead of [`Sweep::run`], as the script's interpreter does,
//! so a harness write that the soft file size limit blocks entirely yields `EFBIG` as a [`Fault`].

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io::{self, BufRead as _, BufReader, BufWriter, Read as _, Write as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use crate::chaos_judges::core::values::{member, object};
use crate::chaos_judges::core::{distinct, finite, row_digest, without_wall_clock};
use crate::environ::{self, Environ};
use crate::fixtures::close;
use crate::json::{self, Integer, Object, Text, Value};
use crate::python;
use crate::python_errors::os_error_class;
use crate::text::text;

use super::cgroup::{LOCK_HELD, Root};
use super::files::{
    RunError, absent, at, create_new, decoded, ended, hashed, open_regular, os_words, parsed_below,
    read_json, read_json_below, sha256, unparsed, walked, whole_lines_of, write_new,
};
use super::listing::{Line, parse_listing};
use super::settings::Settings;
use super::stopper::Stopper;

/// The most bytes the harness reads of `sweep.json`, campaign's bound on its checkpoint.
pub const CHECKPOINT_BYTES: u64 = 1 << 24;
/// The most bytes of one line of `suspects.jsonl` with its line feed, campaign's bound on a line.
pub const LINE_BYTES: u64 = 1 << 24;
/// The most bytes the harness reads of one command's JSON output.
pub const OUTPUT_BYTES: u64 = 1 << 28;
/// The script's calls between its read of the ledger and its reads of the status and of one
/// line of `suspects.jsonl`.
const STATUS_CALLS: usize = 4;
const LINE_CALLS: usize = 5;
/// The call levels at which the script's `sweep`, `copied` and `copy_line` stand when each
/// copies a document without its wall-clock members.
const SWEEP_CALLER: usize = 5;
const STATUS_CALLER: usize = 6;
const LINE_CALLER: usize = 8;

/// A fault ends a run early. `Named` holds a failed system call with the quoted path or the
/// descriptor's number its words name, and `Shape` holds a class and its words.
#[derive(Debug)]
pub enum Fault {
    Run(RunError),
    Os(io::Error),
    Named(io::Error, String),
    Shape(&'static str, Text),
}

impl Fault {
    /// `words` returns the message that `shown` places after the class prefix.
    pub fn words(&self) -> Text {
        match self {
            Self::Run(error) => error.words().clone(),
            Self::Os(error) => os_words(error, None),
            Self::Named(error, named) => os_words(error, Some(named)),
            Self::Shape(_, words) => words.clone(),
        }
    }

    /// The class and the words the run record's `error` holds.
    pub fn shown(&self) -> Text {
        let class = match self {
            Self::Run(_) => "RunError",
            Self::Os(error) | Self::Named(error, _) => {
                error.raw_os_error().map_or("OSError", os_error_class)
            }
            Self::Shape(class, _) => class,
        };
        text!(class, ": ", self.words())
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.words().fmt(f)
    }
}

impl std::error::Error for Fault {}

impl PartialEq for Fault {
    fn eq(&self, other: &Self) -> bool {
        self.shown() == other.shown()
    }
}

impl From<RunError> for Fault {
    fn from(error: RunError) -> Self {
        Self::Run(error)
    }
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Self::Os(error)
    }
}

/// Each run receives its checked settings, paths, and two digests before its first command. Every
/// path is absolute: a command runs in `scratch` and takes the others as arguments.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The run's id, which is the sweep's campaign name.
    pub run_id: String,
    /// The defect of a control run, empty for a live run.
    pub defect: String,
    pub settings: Settings,
    /// The simulation archive, whose `build` file names the build.
    pub archive: PathBuf,
    /// The campaign binary at the path its caller named.
    pub campaign: PathBuf,
    /// The new sweep root.
    pub root: PathBuf,
    /// The harness's own directory, which holds the copy of the binary and each command's output.
    pub scratch: PathBuf,
    /// The run's evidence directory.
    pub out: PathBuf,
    /// The SHA-256 of the archive's `build` file, taken ahead of the first command.
    pub system_build: String,
    /// The SHA-256 of the campaign binary, taken ahead of the first command.
    pub binary: String,
}

impl Plan {
    pub fn staged(&self) -> PathBuf {
        self.scratch.join("campaign")
    }

    pub fn scenario_row(&self) -> String {
        let row = self.settings.rows.first();
        row.map(|judged| row_digest(&judged.row))
            .unwrap_or_default()
    }
}

/// What the commands of one run recorded. Each member stays as the last command that reached it
/// left it, whatever ended the run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Swept {
    /// The swept profiles: the row's set, with a control's defect where the worker lists it.
    pub profiles: Vec<String>,
    /// Each swept profile with its line of the worker's listing.
    pub listing: Vec<(String, Option<Line>)>,
    /// `Sweep::command` appends `(name, argv)` before `Stopper::run` attempts to start the command.
    pub commands: Vec<(&'static str, Vec<OsString>)>,
    pub listing_exit: Option<i32>,
    pub sweep_exit: Option<i32>,
    pub status_exit: Option<i32>,
    pub status_refusal: Option<Text>,
    pub confirm_exit: Option<i32>,
    pub confirm_dispatch: Option<Value>,
    pub findings_exit: Option<i32>,
    pub root_build: Option<Value>,
    pub archive_build_after: Option<String>,
    pub archive_verified: bool,
    /// The count of the processes the sweep and `confirm` left in the groups they made. It is a
    /// subtotal: the run's caller adds the processes of every other group under the cgroup root.
    pub left_a_process: Option<u64>,
    /// Why no group was counted: the sweep accepted no root, or [`LOCK_HELD`].
    pub cause: Option<Text>,
    /// The status's final elapsed time as printed.
    pub sweep_elapsed_s: Option<Value>,
    /// Each distinct swept profile with its run range, `first` and `next`.
    pub runs: Vec<(String, Value)>,
}

/// `stage` copies the campaign binary to the new executable file `target` and hashes the bytes it
/// copies.
///
/// # Errors
///
/// `stage` refuses a binary it cannot read and one whose copied bytes hash to another digest than
/// `digest`.
pub fn stage(source: &Path, target: &Path, digest: &str) -> Result<(), Fault> {
    let mut file = open_regular(None, source)?.ok_or_else(|| absent(source))?;
    let mut copy = at(create_new(target, 0o700), target)?;
    let copied = hashed(&mut file, Some(&mut copy))?;
    close(copy)?;
    if copied != digest {
        let rule = " changed between its first hash and its copy";
        return Err(RunError::new(text!(decoded(source), rule)).into());
    }
    Ok(())
}

/// `copy_line` returns one complete line of `suspects.jsonl` with wall-clock members removed and
/// sorted member names. If [`parsed_below`] refuses the input, or [`walked`] refuses its value at
/// the script's call level of `copy_line`, `copy_line` returns the input bytes followed
/// by a line feed.
///
/// # Errors
///
/// `copy_line` returns `MemoryError` if the parser cannot reserve memory.
pub fn copy_line(line: &[u8]) -> Result<Vec<u8>, Fault> {
    let mut copy = match parsed_below(line, LINE_CALLS) {
        Ok(value) if walked(&value, LINE_CALLER).is_ok() => {
            json::line_sorted(&without_wall_clock(&value)).into_bytes()
        }
        Ok(_) => line.to_vec(),
        Err(error) => unparsed(error).map(|_| line.to_vec())?,
    };
    copy.push(b'\n');
    Ok(copy)
}

/// `copy_suspects` copies each complete line of the root's `suspects.jsonl` through [`copy_line`]
/// into the new file `target`. An absent log gives an empty file. `copy_suspects` skips the final
/// line if it lacks a line feed.
///
/// # Errors
///
/// `copy_suspects` refuses a log that is a link or no regular file and a line of more than
/// [`LINE_BYTES`] bytes with its line feed.
pub fn copy_suspects(source: &Path, target: &Path) -> Result<(), Fault> {
    let file = open_regular(None, source)?;
    let mut copy = BufWriter::new(at(create_new(target, 0o644), target)?);
    if let Some(file) = file {
        let mut lines = BufReader::new(file);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            let most = LINE_BYTES.saturating_add(1);
            if lines.by_ref().take(most).read_until(b'\n', &mut raw)? == 0 {
                break;
            }
            if u64::try_from(raw.len()).map_or(true, |length| length > LINE_BYTES) {
                let bound = LINE_BYTES.to_string();
                let rule = text!(" holds a line of more than ", bound, " bytes");
                return Err(RunError::new(text!(decoded(source), rule)).into());
            }
            if let Some(line) = raw.strip_suffix(b"\n") {
                copy.write_all(&copy_line(line)?)?;
            }
        }
    }
    let copy = copy.into_inner().map_err(io::IntoInnerError::into_error)?;
    Ok(close(copy)?)
}

fn indented(value: &Value) -> String {
    format!("{}\n", json::indented_by_nonfinite(value, 1))
}

/// `relative` applies `places` in slice order, so later pairs can match text inserted by earlier
/// pairs.
pub fn relative(text: &Text, places: &[(Text, Text)]) -> Text {
    let replaced = |text: Text, (from, to): &(Text, Text)| text.replace(from, to);
    places.iter().fold(text.clone(), replaced)
}

fn refusal(capture: &Path, places: &[(Text, Text)]) -> String {
    let placed = relative(&whole_lines_of(capture), places);
    ended(&crate::hook::unhosted(&placed.to_string()))
}

/// Whether `elapsed` is a finite number of at least `for_s`.
fn lasted(elapsed: &Value, for_s: &Integer) -> bool {
    let for_s = Value::Integer(for_s.clone());
    finite(elapsed) && python::less(elapsed, &for_s) == Some(false)
}

/// The commands in one run share this execution context. Each command gets the variables of
/// `environ` and `CAMPAIGN_CGROUP_ROOT` as the path of `cgroup`, the root the harness counts and
/// kills in.
pub struct Sweep<'a, 'i> {
    pub plan: &'a Plan,
    pub stopper: &'a mut Stopper<'i>,
    pub environ: &'a Environ,
    pub cgroup: &'a Root,
    pub counted: &'a mut BTreeSet<u64>,
    /// `run` uses `places` to convert absolute paths in `sweep.err` to relative paths in
    /// `sweep-refusal.txt`.
    pub places: &'a [(Text, Text)],
}

impl Sweep<'_, '_> {
    fn command(
        &mut self,
        swept: &mut Swept,
        name: &'static str,
        words: Vec<OsString>,
    ) -> Result<Option<i32>, Fault> {
        let scratch = &self.plan.scratch;
        let argv = [vec![self.plan.staged().into_os_string()], words].concat();
        swept.commands.push((name, argv.clone()));
        let out = scratch.join(format!("{name}.out"));
        let err = scratch.join(format!("{name}.err"));
        let mut environ = self.environ.clone();
        let root = self.cgroup.path().as_os_str().to_owned();
        environ::set(&mut environ, "CAMPAIGN_CGROUP_ROOT", root);
        self.stopper.run(&argv, &environ, scratch, &out, &err)
    }

    /// `run` writes evidence for one sweep. `Ok(true)` requires all of the following:
    /// The listing exits 0, the sweep returns a nonnegative exit code, and `self.stopper.stopped()`
    /// is false at the sweep's end. For sweep exits above 1, `sweep-status` must return an exit code.
    /// For sweep exits 0 and 1, `swept.left_a_process` must hold the restoration count,
    /// `sweep-status` must exit 0, the status's final elapsed time must reach `plan.settings.for_s`,
    /// `confirm` must exit 0 and report dispatch state `queue_empty`, and `findings` must exit 0. A
    /// stop behind the last command is the caller's to read from the stopper.
    ///
    /// `run` starts from an empty `swept`.
    ///
    /// # Errors
    ///
    /// `run` returns the first fault. A relative `Plan` path causes a fault. `swept` retains the
    /// command records up to the fault.
    pub fn run(&mut self, swept: &mut Swept) -> Result<bool, Fault> {
        let plan = self.plan;
        let (scratch, root, out) = (&plan.scratch, &plan.root, &plan.out);
        *swept = Swept::default();
        swept.profiles = plan.settings.profiles.clone();
        let paths = [&plan.archive, &plan.campaign, root, scratch, out];
        if let Some(relative) = paths.into_iter().find(|path| !path.is_absolute()) {
            let rule = " is no absolute path: a command runs in the harness's directory";
            return Err(RunError::new(text!(relative, rule)).into());
        }
        let listing = scratch.join("listing");
        at(DirBuilder::new().mode(0o700).create(&listing), &listing)?;
        stage(&plan.campaign, &plan.staged(), &plan.binary)?;
        let artifacts = scratch.join("listing").into_os_string();
        let capabilities = ["sim", "capabilities", "--archive"].map(OsString::from);
        let paths = [(&plan.archive).into(), "--artifacts".into(), artifacts];
        let capabilities = [&capabilities[..], &paths].concat();
        swept.listing_exit = self.command(swept, "listing", capabilities)?;
        if swept.listing_exit != Some(0) {
            return Ok(false);
        }
        let printed = read_json(&scratch.join("listing.out"), OUTPUT_BYTES)?;
        let Value::String(capabilities) = member(&printed, "capabilities") else {
            let rule = "campaign sim capabilities printed no capability listing";
            return Err(RunError::new(rule).into());
        };
        let listing = parse_listing(capabilities);
        swept.profiles = super::listing::swept(&plan.settings.profiles, &plan.defect, &listing);
        let line = |profile: &String| {
            let listed = listing.iter().find(|(name, _)| *name == profile.as_str());
            (profile.clone(), listed.map(|(_, line)| line.clone()))
        };
        swept.listing = distinct(&swept.profiles).iter().map(line).collect();
        let code = self.swept_root(swept)?;
        let Some(code) = code.filter(|&code| code >= 0 && !self.stopper.stopped()) else {
            return Ok(false);
        };
        // A sweep that exits 0 or 1 ran on the root it was asked for. Every other exit leaves the
        // record of that exit and of `sweep-status` as the evidence.
        let accepted = matches!(code, 0 | 1);
        if accepted {
            let after = sha256(&plan.archive.join("build"))?;
            swept.archive_verified = after == plan.system_build;
            swept.archive_build_after = Some(after);
            let checkpoint = root.join("sweep.json");
            if open_regular(None, &checkpoint)?.is_some() {
                let bound = read_json(&checkpoint, CHECKPOINT_BYTES)?;
                swept.root_build = Some(member(&bound, "build").clone());
            }
        }
        let status = vec!["sweep-status".into(), "--root".into(), root.into()];
        swept.status_exit = self.command(swept, "sweep-status", status)?;
        if swept.status_exit != Some(0) {
            let status = refusal(&scratch.join("sweep-status.err"), self.places);
            swept.status_refusal = Some(Text::from(status));
        }
        if !accepted {
            // The judges classify exits 3 and 4 as incomplete. For any other rejected exit, the end of
            // the sweep's standard error is the record file an invalid receipt names.
            if !matches!(code, 3 | 4) {
                let copy = refusal(&scratch.join("sweep.err"), self.places);
                write_new(&out.join("sweep-refusal.txt"), copy)?;
            }
            return Ok(swept.status_exit.is_some());
        }
        if swept.status_exit != Some(0) || swept.left_a_process.is_none() {
            return Ok(false);
        }
        let elapsed = self.copied(swept)?;
        if !lasted(&elapsed, &plan.settings.for_s) {
            return Ok(false);
        }
        if self.confirmed(swept)? != Some(0) {
            return Ok(false);
        }
        let report = read_json(&scratch.join("confirm.out"), OUTPUT_BYTES)?;
        let dispatch = member(&report, "dispatch").clone();
        let emptied = dispatch == Value::String(Text::from("queue_empty"));
        swept.confirm_dispatch = Some(dispatch);
        if !emptied {
            return Ok(false);
        }
        let state = root.join("confirm").join("state").into_os_string();
        let words = vec!["findings".into(), "--state".into(), state];
        swept.findings_exit = self.command(swept, "findings", words)?;
        if swept.findings_exit != Some(0) {
            return Ok(false);
        }
        let findings = read_json(&scratch.join("findings.out"), OUTPUT_BYTES)?;
        walked(&findings, SWEEP_CALLER)?;
        let copy = indented(&without_wall_clock(&findings));
        write_new(&out.join("findings.json"), &copy)?;
        Ok(true)
    }

    /// `swept_root` runs `campaign sweep` and records its exit, then counts and kills what this
    /// run's sweep left in its worker groups. For exits 2 and 3, `swept_root` records the cause and
    /// preserves each worker group. A lock another command holds leaves the count unset with
    /// [`LOCK_HELD`] as the cause.
    fn swept_root(&mut self, swept: &mut Swept) -> Result<Option<i32>, Fault> {
        let (plan, settings) = (self.plan, &self.plan.settings);
        let before = self.cgroup.pens()?;
        let mut sweep: Vec<OsString> = vec!["sweep".into(), "--root".into(), (&plan.root).into()];
        sweep.extend(["--archive".into(), (&plan.archive).into()]);
        let profiles = swept.profiles.join(",");
        let numbers = [&settings.workers, &settings.batch_s, &settings.for_s];
        let numbers = numbers.map(ToString::to_string);
        let options = [
            ("--campaign", &plan.run_id),
            ("--profiles", &profiles),
            ("--workers", &numbers[0]),
            ("--batch", &numbers[1]),
            ("--for", &numbers[2]),
        ];
        for (option, value) in options {
            sweep.extend([OsString::from(option), OsString::from(value)]);
        }
        for (key, value) in settings.counts.iter() {
            let set = text!(key, "=", json::text(value));
            sweep.extend(["--set".into(), set.to_os().unwrap_or_default()]);
        }
        let ran = self.command(swept, "sweep", sweep);
        let code = ran.as_ref().map_or(None, |code| *code);
        if ran.is_ok() {
            swept.sweep_exit = code;
        }
        if let Some(code @ (2 | 3)) = code {
            let rule = " and accepted no root, so no group was counted or killed";
            swept.cause = Some(text!("campaign sweep exited ", code, rule));
        } else {
            swept.left_a_process = self.cgroup.restore(&before, self.counted)?;
            let held = swept.left_a_process.is_none();
            swept.cause = held.then(|| Text::from(LOCK_HELD));
        }
        ran
    }

    /// `confirmed` runs `campaign confirm`, then adds to the restoration count the processes in the
    /// groups it made directly under the cgroup root, and kills them. If `attempts_left` returns an
    /// error, `confirmed` leaves `swept.left_a_process` unset.
    fn confirmed(&mut self, swept: &mut Swept) -> Result<Option<i32>, Fault> {
        let plan = self.plan;
        let confirm = vec!["confirm".into(), "--root".into(), (&plan.root).into()];
        let archive = vec!["--archive".into(), (&plan.archive).into()];
        let ran = self.command(swept, "confirm", [confirm, archive].concat());
        if let Ok(code) = &ran {
            swept.confirm_exit = *code;
        }
        let made = swept.left_a_process.take();
        let attempts = self.cgroup.attempts_left(self.counted)?;
        swept.left_a_process = made.map(|made| made.saturating_add(attempts));
        ran
    }

    /// `copied` writes the copies of a sweep that exited 0 or 1: the status, the suspects and
    /// `history.jsonl`, one line for each distinct swept profile. It returns the status's final
    /// elapsed time as printed.
    fn copied(&mut self, swept: &mut Swept) -> Result<Value, Fault> {
        let plan = self.plan;
        let status = plan.scratch.join("sweep-status.out");
        let printed = read_json_below(&status, OUTPUT_BYTES, STATUS_CALLS)?;
        let elapsed = member(&printed, "elapsed_s").clone();
        swept.sweep_elapsed_s = Some(elapsed.clone());
        walked(&printed, STATUS_CALLER)?;
        let status = without_wall_clock(&printed);
        write_new(&plan.out.join("sweep-status.json"), indented(&status))?;
        let suspects = plan.root.join("suspects.jsonl");
        copy_suspects(&suspects, &plan.out.join("suspects.jsonl"))?;
        let empty = Object::new();
        let entries = match object(&status).and_then(|status| status.get("profiles")) {
            None => &empty,
            Some(Value::Object(entries)) => entries,
            Some(other) => {
                let kind = python::type_name(other);
                let words = format!("'{kind}' object has no attribute 'get'");
                return Err(Fault::Shape("AttributeError", Text::from(words)));
            }
        };
        let string = |text: &str| Value::String(Text::from(text));
        let mut history = String::new();
        for profile in distinct(&swept.profiles) {
            let entry = entries.get(&profile);
            let next = entry.map_or(Value::Null, |entry| member(entry, "next").clone());
            let mut runs = Object::new();
            runs.insert("first", Value::Integer(Integer::from(0_u64)));
            runs.insert("next", next);
            let mut line = Object::new();
            line.insert("profile", string(&profile));
            line.insert("campaign", string(&plan.run_id));
            line.insert("counts", Value::Object(plan.settings.counts.clone()));
            line.insert("build", string(&plan.system_build));
            line.insert("runs", Value::Object(runs.clone()));
            history.push_str(&json::line_sorted(&Value::Object(line)));
            history.push('\n');
            swept.runs.push((profile, Value::Object(runs)));
        }
        write_new(&plan.out.join("history.jsonl"), &history)?;
        Ok(elapsed)
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod tests;
