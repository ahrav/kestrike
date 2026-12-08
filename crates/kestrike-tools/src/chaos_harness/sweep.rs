//! The campaign commands of one run, in order: the worker's listing, the sweep of a new root,
//! `sweep-status`, `confirm` and `findings`, each run from the harness's own copy of the campaign
//! binary, and the evidence copies a sweep's exit calls for.
//!
//! The harness omits wall-clock fields from evidence copies and `history.jsonl`. Sweep exit codes 2
//! and 3 indicate root rejection. The harness skips group cleanup after those exits. After any other
//! sweep exit and after any end of `confirm`, the harness counts and kills the groups that command
//! made before it reads anything else.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use crate::chaos_judges::core::values::{member, object};
use crate::chaos_judges::core::{distinct, finite, parse, row_digest, without_wall_clock};
use crate::environ::Environ;
use crate::fixtures::close;
use crate::host_stop_controller::os_error_class;
use crate::json::{self, Integer, Object, Text, Value};
use crate::text::text;

use super::cgroup::{LOCK_HELD, Root};
use super::files::{
    RunError, create_new, hashed, open_regular, read_json, sha256, text_of, write_new,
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

/// Why a run stopped early: a record it could not read, a failed system call, or a campaign record of
/// another shape than the harness reads.
#[derive(Debug)]
pub enum Fault {
    Run(RunError),
    Os(io::Error),
    Shape(&'static str, Text),
}

impl Fault {
    /// The class and the words the run record's `error` holds.
    pub fn shown(&self) -> Text {
        match self {
            Self::Run(error) => text!("RunError: ", error.words()),
            Self::Os(error) => {
                let class = error.raw_os_error().map_or("OSError", os_error_class);
                text!(class, ": ", error.to_string())
            }
            Self::Shape(class, words) => text!(*class, ": ", words),
        }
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

/// Each run receives its checked settings, paths, and two digests before its first command.
#[derive(Clone, Debug)]
pub struct Plan {
    pub run_id: String,
    /// The defect of a control run, empty for a live run.
    pub defect: String,
    pub settings: Settings,
    pub archive: PathBuf,
    pub campaign: PathBuf,
    /// The new sweep root.
    pub root: PathBuf,
    /// The harness's own directory, which holds the copy of the binary and each command's output.
    pub scratch: PathBuf,
    /// The run's evidence directory.
    pub out: PathBuf,
    pub system_build: String,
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
    pub profiles: Vec<String>,
    pub listing: Vec<(String, Option<Line>)>,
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
    /// The count of the processes the run's commands left in the groups they made.
    pub left_a_process: Option<u64>,
    pub cause: Option<Text>,
    /// The status's final elapsed time as printed.
    pub sweep_elapsed_s: Option<Value>,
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
    let absent = || RunError::new(text!("cannot read ", source, ": it does not exist"));
    let mut file = open_regular(None, source)?.ok_or_else(absent)?;
    let mut copy = create_new(target, 0o700)?;
    let copied = hashed(&mut file, Some(&mut copy))?;
    close(copy)?;
    if copied != digest {
        let rule = " changed between its first hash and its copy";
        return Err(RunError::new(text!(source, rule)).into());
    }
    Ok(())
}

/// `copy_line` returns one complete line of `suspects.jsonl` with wall-clock members removed and
/// sorted member names. If the input contains invalid UTF-8, invalid JSON, or duplicate member names,
/// `copy_line` returns the input bytes followed by a line feed.
pub fn copy_line(line: &[u8]) -> Vec<u8> {
    match parse(line) {
        Ok(value) => format!("{}\n", json::line_sorted(&without_wall_clock(&value))).into_bytes(),
        Err(_) => [line, b"\n"].concat(),
    }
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
    let mut copy = create_new(target, 0o644)?;
    let mut lines = file.map(BufReader::new);
    let mut raw = Vec::new();
    while let Some(lines) = lines.as_mut() {
        raw.clear();
        let most = LINE_BYTES.saturating_add(1);
        if lines.take(most).read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        if u64::try_from(raw.len()).map_or(true, |length| length > LINE_BYTES) {
            let bound = LINE_BYTES.to_string();
            let rule = text!(" holds a line of more than ", bound, " bytes");
            return Err(RunError::new(text!(source, rule)).into());
        }
        if let Some(line) = raw.strip_suffix(b"\n") {
            copy.write_all(&copy_line(line))?;
        }
    }
    Ok(close(copy)?)
}

fn indented(value: &Value) -> String {
    format!("{}\n", json::indented_by_nonfinite(value, 1))
}

fn words(path: &Path) -> OsString {
    path.as_os_str().to_owned()
}

/// Whether `elapsed` is a finite number of at least `for_s`.
fn lasted(elapsed: &Value, for_s: u64) -> bool {
    match elapsed {
        Value::Integer(elapsed) => *elapsed >= Integer::from(for_s),
        // For `0.0 <= seconds < 2^64`, the truncated value fits in `u64`.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Value::Float(seconds) if finite(elapsed) && *seconds >= 0.0 => {
            *seconds >= 18_446_744_073_709_551_616.0 || seconds.trunc() as u64 >= for_s
        }
        _ => false,
    }
}

/// The commands in one run share this execution context.
pub struct Sweep<'a, 'i> {
    pub plan: &'a Plan,
    pub stopper: &'a mut Stopper<'i>,
    pub environ: &'a Environ,
    pub cgroup: &'a Root,
    pub counted: &'a mut BTreeSet<u64>,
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
        Ok(self.stopper.run(&argv, self.environ, scratch, &out, &err)?)
    }

    /// `run` writes evidence for one sweep. `Ok(true)` requires all of the following:
    /// The listing exits 0, the sweep returns a nonnegative exit code, and `self.stopper.stopped()`
    /// is false. For sweep exits above 1, `sweep-status` must return an exit code. For sweep
    /// exits 0 and 1, `swept.left_a_process` must hold the restoration count, `sweep-status` must
    /// exit 0, the status's final elapsed time must reach `plan.settings.for_s`, `confirm` must exit
    /// 0 and report dispatch state `queue_empty`, and `findings` must exit 0.
    ///
    /// # Errors
    ///
    /// `run` returns the fault that stopped the run early. `swept` holds what the commands recorded
    /// up to it.
    pub fn run(&mut self, swept: &mut Swept) -> Result<bool, Fault> {
        let plan = self.plan;
        let (scratch, root, out) = (&plan.scratch, &plan.root, &plan.out);
        swept.profiles = plan.settings.profiles.clone();
        DirBuilder::new()
            .mode(0o700)
            .create(scratch.join("listing"))?;
        stage(&plan.campaign, &plan.staged(), &plan.binary)?;
        let artifacts = words(&scratch.join("listing"));
        let listing = ["sim", "capabilities", "--archive"].map(OsString::from);
        let paths = [words(&plan.archive), "--artifacts".into(), artifacts];
        swept.listing_exit = self.command(swept, "listing", [&listing[..], &paths].concat())?;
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
        swept.listing = swept.profiles.iter().map(line).collect();
        let code = self.swept_root(swept)?;
        let Some(code) = code.filter(|&code| code >= 0 && !self.stopper.stopped()) else {
            return Ok(false);
        };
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
        let status = vec!["sweep-status".into(), "--root".into(), words(root)];
        swept.status_exit = self.command(swept, "sweep-status", status)?;
        if swept.status_exit != Some(0) {
            swept.status_refusal = Some(text_of(&scratch.join("sweep-status.err")));
        }
        if !accepted {
            if !matches!(code, 3 | 4) {
                let refusal = text_of(&scratch.join("sweep.err")).to_string();
                write_new(&out.join("sweep-refusal.txt"), &refusal)?;
            }
            return Ok(swept.status_exit.is_some());
        }
        if swept.status_exit != Some(0) || swept.left_a_process.is_none() {
            return Ok(false);
        }
        let elapsed = self.copied(swept)?;
        if !lasted(&elapsed, plan.settings.for_s) {
            return Ok(false);
        }
        swept.confirm_exit = self.confirmed(swept)?;
        if swept.confirm_exit != Some(0) {
            return Ok(false);
        }
        let report = read_json(&scratch.join("confirm.out"), OUTPUT_BYTES)?;
        let dispatch = member(&report, "dispatch").clone();
        let emptied = dispatch == Value::String(Text::from("queue_empty"));
        swept.confirm_dispatch = Some(dispatch);
        if !emptied {
            return Ok(false);
        }
        let state = words(&root.join("confirm").join("state"));
        let findings = vec!["findings".into(), "--state".into(), state];
        swept.findings_exit = self.command(swept, "findings", findings)?;
        if swept.findings_exit != Some(0) {
            return Ok(false);
        }
        let findings = read_json(&scratch.join("findings.out"), OUTPUT_BYTES)?;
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
        let mut sweep: Vec<OsString> = vec!["sweep".into(), "--root".into(), words(&plan.root)];
        sweep.extend(["--archive".into(), words(&plan.archive)]);
        let profiles = swept.profiles.join(",");
        let numbers = [settings.workers, settings.batch_s, settings.for_s].map(|n| n.to_string());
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
        let confirm = vec!["confirm".into(), "--root".into(), words(&plan.root)];
        let archive = vec!["--archive".into(), words(&plan.archive)];
        let ran = self.command(swept, "confirm", [confirm, archive].concat());
        if let Ok(code) = &ran {
            swept.confirm_exit = *code;
        }
        let made = swept.left_a_process.take().unwrap_or(0);
        let attempts = self.cgroup.attempts_left(self.counted)?;
        swept.left_a_process = Some(made.saturating_add(attempts));
        ran
    }

    /// `copied` writes the copies of a sweep that exited 0 or 1: the status, the suspects and
    /// `history.jsonl`, one line for each distinct swept profile. It returns the status's final
    /// elapsed time as printed.
    fn copied(&mut self, swept: &mut Swept) -> Result<Value, Fault> {
        let plan = self.plan;
        let printed = read_json(&plan.scratch.join("sweep-status.out"), OUTPUT_BYTES)?;
        let elapsed = member(&printed, "elapsed_s").clone();
        swept.sweep_elapsed_s = Some(elapsed.clone());
        let status = without_wall_clock(&printed);
        write_new(&plan.out.join("sweep-status.json"), &indented(&status))?;
        let suspects = plan.root.join("suspects.jsonl");
        copy_suspects(&suspects, &plan.out.join("suspects.jsonl"))?;
        let empty = Object::new();
        let entries = match object(&status).and_then(|status| status.get("profiles")) {
            None => &empty,
            Some(Value::Object(entries)) => entries,
            Some(_) => {
                let words = Text::from("the status's profiles are no object");
                return Err(Fault::Shape("AttributeError", words));
            }
        };
        let text_of = |text: &str| Value::String(Text::from(text));
        let mut history = String::new();
        for profile in distinct(&swept.profiles) {
            let entry = entries.get(&profile);
            let next = entry.map_or(Value::Null, |entry| member(entry, "next").clone());
            let mut runs = Object::new();
            runs.insert("first", Value::Integer(Integer::from(0_u64)));
            runs.insert("next", next);
            let mut line = Object::new();
            line.insert("profile", text_of(&profile));
            line.insert("campaign", text_of(&plan.run_id));
            line.insert("counts", Value::Object(plan.settings.counts.clone()));
            line.insert("build", text_of(&plan.system_build));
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
