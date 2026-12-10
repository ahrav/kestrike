//! The harness starts the judge of the scenario row and of each invariant the row lists, each as a
//! child under [`JUDGE_WAIT`], and keeps a receipt only when it describes that judgement.
//!
//! A judge writes its receipt into the run's staging directory. The harness copies a receipt it
//! accepts to its final name through an exclusive create, and removes the staged file whatever the
//! outcome.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::chaos_contract::locale;
use crate::chaos_judges::core::values::{held, member, object, string};
use crate::chaos_judges::core::{BROKEN, Code, HELD, INCOMPLETE, INVALID, row_digest};
use crate::environ::{self, Environ};
use crate::json::{Object, Text, Value};
use crate::process;
use crate::python;
use crate::text::text;

use super::files::{at, create_new, parsed_below, read_bounded, sha256, text_of, write_new};
use super::settings::Judged;
use super::stopper::{Reach, Started, ended, reaped_elsewhere, signalled, started};
use super::sweep::Fault;

pub use crate::chaos_replay::JUDGE_WAIT;

/// The most bytes the harness reads of one receipt.
pub const RECEIPT_BYTES: u64 = 1 << 24;
/// The script's calls between its read of the ledger and its read of a receipt.
const RECEIPT_CALLS: usize = 4;

/// A source reader maps the judge's source paths to the digests its receipt must carry.
pub type Sources = fn(&Path, &str) -> Result<Object, Text>;

/// `tree_sources` hashes regular files in the judge's family and shared core, visiting each
/// directory once. The script path comes from the checked ledger row.
///
/// # Errors
///
/// A failed listing or read, a link or a non-regular file leaves the judgement undecided.
pub fn tree_sources(top: &Path, script: &str) -> Result<Object, Text> {
    let path = Path::new(script);
    let family = path
        .parent()
        .ok_or_else(|| Text::from("a judge has no family"))?;
    let folders = std::collections::BTreeSet::from([Path::new("chaos/judges/core"), family]);
    let mut digests = Object::new();
    for folder in folders {
        let directory = top.join(folder);
        if !fs::symlink_metadata(&directory).is_ok_and(|m| m.is_dir()) {
            return Err(text!(
                super::files::decoded(&directory),
                " is no directory of the judges"
            ));
        }
        let entries = at(fs::read_dir(&directory), &directory).map_err(|e| e.words())?;
        let mut names = Vec::new();
        for entry in entries {
            names.push(at(entry, &directory).map_err(|e| e.words())?.file_name());
        }
        names.sort_by_key(|name| locale::decode(name));
        for name in names {
            let relative = folder.join(name);
            let file = top.join(&relative);
            if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
                return Err(text!(
                    super::files::decoded(&file),
                    " is no regular file; the harness and the judges run beside regular files only"
                ));
            }
            let digest = sha256(&file).map_err(|e| e.words().clone())?;
            digests.insert(
                super::files::decoded(&relative),
                Value::String(digest.into()),
            );
        }
    }
    Ok(digests)
}

/// `Note` pairs a relay stream (1 for stdout, 2 for stderr) with text. Captured text can span
/// multiple lines; the harness also sends judge-start errors to stream 2.
pub type Note = (u8, Text);

/// A judged row's id with its judge's code, `None` when the judge decided nothing.
pub type Decided = (String, Option<Code>);

/// `Judges` holds what each judge of one run starts with.
pub struct Judges<'a> {
    /// The checkout's top, which is each judge's working directory.
    pub top: &'a Path,
    /// `started` uses the first element as the executable and passes the remaining elements before
    /// `row.tool`. An empty slice yields an `InvalidInput` error note.
    pub program: &'a [OsString],
    /// `judge_all` reads each row's judge through `sources` ahead of its start and binds the
    /// row's receipt to the digest it returns.
    pub sources: Sources,
    /// Each judge receives `environ` in place of the inherited environment.
    pub environ: &'a Environ,
    /// The longest time one judge runs.
    pub wait: Duration,
}

/// `Places` groups directories for one run. The harness captures each judge's output in `scratch`.
pub struct Places<'a> {
    pub evidence: &'a Path,
    pub staging: &'a Path,
    pub receipts: &'a Path,
    pub scratch: &'a Path,
}

impl Places<'_> {
    fn staged(&self, name: &str) -> PathBuf {
        self.staging.join(format!("{name}.json"))
    }

    fn capture(&self, name: &str, ending: &str) -> PathBuf {
        self.scratch.join(format!("judge-{name}{ending}"))
    }
}

/// `evidence_digests` maps each regular file of `folder` to its SHA-256 and each link to `null`.
///
/// # Errors
///
/// `evidence_digests` returns the fault of a listing or a read that fails.
pub fn evidence_digests(folder: &Path) -> Result<Object, Fault> {
    let mut found = Vec::new();
    for entry in at(fs::read_dir(folder), folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = locale::decode(&entry.file_name());
        if kind.is_symlink() {
            found.push((name, Value::Null));
        } else if kind.is_file() {
            let digest = sha256(&folder.join(entry.file_name()))?;
            found.push((name, Value::String(Text::from(digest))));
        }
    }
    found.sort_by(|one, other| one.0.cmp(&other.0));
    let mut digests = Object::new();
    for (name, digest) in found {
        digests.insert(name, digest);
    }
    Ok(digests)
}

fn stamped(judged: &Text) -> bool {
    let bytes = judged.as_bytes();
    let dated = |byte: &u8| byte.is_ascii_digit() || *byte == b'-';
    let timed = |byte: &u8| byte.is_ascii_digit() || *byte == b':';
    bytes.len() == 20
        && bytes[..10].iter().all(dated)
        && bytes[10] == b'T'
        && bytes[11..19].iter().all(timed)
        && bytes[19] == b'Z'
}

fn key_text<'a>(object: &'a Object, name: &str) -> Option<&'a Text> {
    object.get(name).and_then(string)
}

/// For `receipt_accepted` to return `true`, the `key` in `data` must match `expected` on the
/// following fields: `row`, `scenario`, `mode`, `defect`, `command`, `evidence`, `system_build`,
/// `harness`, `judge`, and `rows`. A member the receipt lacks reads as `null`. The key's `outcome`
/// must be the word of `code`, and `detail` must be text. The `run` in `data` must match `expected`
/// on `run_id` and `started`, and its `judged` must hold ten digits or hyphens, `T`, eight digits or
/// colons and `Z`, and compare lexicographically greater than or equal to `started`. For
/// [`Code::Broken`], `rule` must be `Some`, and `detail` must contain the rule text.
pub fn receipt_accepted(data: &[u8], expected: &Object, rule: Option<&Text>, code: Code) -> bool {
    let Ok(receipt) = parsed_below(data, RECEIPT_CALLS) else {
        return false;
    };
    let (key, run) = (member(&receipt, "key"), member(&receipt, "run"));
    let (Some(key), Some(run)) = (object(key), object(run)) else {
        return false;
    };
    let matched = |part: &Object, name: &str| {
        let wanted = expected.get(name);
        wanted.is_some_and(|wanted| python::equal(held(part, name), wanted))
    };
    let named = [
        "row",
        "scenario",
        "mode",
        "defect",
        "command",
        "evidence",
        "system_build",
        "harness",
        "judge",
        "rows",
    ];
    let decided = key_text(key, "outcome").and_then(Text::to_str);
    if !named.iter().all(|name| matched(key, name)) || decided != Some(code.word()) {
        return false;
    }
    let (judged, started) = (key_text(run, "judged"), key_text(expected, "started"));
    let (Some(judged), Some(started)) = (judged, started) else {
        return false;
    };
    if !matched(run, "run_id") || !matched(run, "started") || !stamped(judged) || judged < started {
        return false;
    }
    let Some(detail) = key_text(key, "detail") else {
        return false;
    };
    code != BROKEN || rule.is_some_and(|rule| detail.contains(rule))
}

/// `result` gives the run's exit from its judges' codes: 3 when a judge decided nothing, else 1 when
/// an invariant's judge reports broken, else the largest code or 3 if `codes` is empty.
pub fn result(scenario: &str, codes: &[Decided]) -> u8 {
    if codes.iter().any(|(_, code)| code.is_none()) {
        return 3;
    }
    let broken = |(name, code): &Decided| name != scenario && *code == Some(BROKEN);
    if codes.iter().any(broken) {
        return 1;
    }
    let exits = codes.iter().filter_map(|(_, code)| code.map(Code::exit));
    exits.max().unwrap_or(3)
}

impl Judges<'_> {
    /// `started` runs one judge to its end and returns its exit, negative for a signal, and 0
    /// where the wait finds no child. For a judge started under a
    /// SIGCHLD action that is ignored or carries `SA_NOCLDWAIT`, `Started::exit` returns 0. A
    /// wait that reports a stop
    /// under a tracer gives the negated number of the stop's signal, the script's exit for it,
    /// once [`ended`] has killed the judge and waited for it.
    ///
    /// # Errors
    ///
    /// On timeout and on a wait that fails, `started` kills the judge and waits for it whatever
    /// the kill returned. It returns the timeout's note, or the note of the kill or the reap
    /// that first reports an error other than `ESRCH` or one matching `reaped_elsewhere`. If the
    /// initial wait fails, `started` returns that wait's error note. `started` also returns an
    /// error note if setup or spawning fails, and if [`ended`] fails behind a stop under a tracer.
    fn started(&self, row: &Judged, places: &Places<'_>) -> Result<i32, Text> {
        let name = row.id.as_str();
        let unrun = |fault: Fault| {
            let head = text!("run_scenario: cannot run the judge of ", name, ": ");
            text!(head, fault.words())
        };
        let (err, out) = (places.capture(name, ".err"), places.capture(name, ".out"));
        let stderr = at(create_new(&err, 0o600), &err).map_err(unrun)?;
        let stdout = at(create_new(&out, 0o600), &out).map_err(unrun)?;
        let Some((program, leading)) = self.program.split_first() else {
            return Err(unrun(io::Error::from(io::ErrorKind::InvalidInput).into()));
        };
        let mut command = Command::new(program);
        command.args(leading).args([&row.tool, name, "--evidence"]);
        command.arg(places.evidence).arg("--receipt");
        command.arg(places.staged(name));
        command.current_dir(self.top);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        let spawned =
            environ::check(self.environ).and_then(|()| started(command, self.environ, false));
        let mut child = at(spawned, Path::new(program)).map_err(unrun)?;
        let unrun = |error: io::Error| unrun(Fault::Os(error));
        let gone = |error: &io::Error| {
            reaped_elsewhere(error) || error.raw_os_error() == Some(libc::ESRCH)
        };
        let reaped = |child: &mut Started| {
            let killed = signalled(child, libc::SIGKILL, Reach::Child).map(drop);
            let waited = child.child().wait().map(drop);
            [killed, waited]
                .into_iter()
                .find_map(|step| step.err().filter(|error| !gone(error)))
        };
        match process::exited_within(child.child(), self.wait, None) {
            Ok(Some(status)) => {
                if status.stopped_signal().is_some() {
                    ended(&child, Reach::Child).map_err(unrun)?;
                }
                Ok(child.exit(status))
            }
            Ok(None) => {
                if let Some(error) = reaped(&mut child) {
                    return Err(unrun(error));
                }
                let seconds = self.wait.as_secs().to_string();
                let head = text!(
                    "run_scenario: the judge of ",
                    name,
                    " ran past JUDGE_WAIT_S, "
                );
                Err(text!(head, seconds, " s, and decided nothing"))
            }
            Err(error) if reaped_elsewhere(&error) => Ok(0),
            Err(error) => {
                let _the_waits_error_is_the_note = reaped(&mut child);
                Err(unrun(error))
            }
        }
    }

    /// `judge` runs the judge of `row` and returns its code, or `None` when the judge decided
    /// nothing, with the lines to relay: the judge's standard error and standard output, then the
    /// harness's own notes. A judge decided nothing when it could not start, ran past `wait`,
    /// returned an exit outside `0..=3`, left no receipt, left one that [`receipt_accepted`] refuses,
    /// or when the harness failed to save the receipt at its final name as a new file.
    ///
    /// The caller must provide existing `places.staging` and `places.receipts` directories and
    /// unused `.err` and `.out` capture paths for `row` in `places.scratch`.
    pub fn judge(
        &self,
        row: &Judged,
        expected: &Object,
        rule: Option<&Text>,
        places: &Places<'_>,
    ) -> (Option<Code>, Vec<Note>) {
        let name = row.id.as_str();
        let codes = [HELD, BROKEN, INVALID, INCOMPLETE];
        let (code, note) = match self.started(row, places) {
            Ok(exit) => {
                let decided = codes
                    .into_iter()
                    .find(|code| i32::from(code.exit()) == exit);
                (decided, None)
            }
            Err(note) => (None, Some(note)),
        };
        let mut notes = Vec::new();
        for (stream, ending) in [(2, ".err"), (1, ".out")] {
            let relayed = text_of(&places.capture(name, ending)).to_string();
            let relayed = relayed.trim_end_matches('\n');
            if !relayed.is_empty() && relayed != "unreadable: no capture file" {
                notes.push((stream, Text::from(relayed)));
            }
        }
        notes.extend(note.map(|note| (2, note)));
        let staged = places.staged(name);
        let kept = code.map_or(Ok(None), |code| {
            let data = read_bounded(&staged, RECEIPT_BYTES)?;
            if !receipt_accepted(&data, expected, rule, code) {
                return Ok(None);
            }
            write_new(&places.receipts.join(format!("{name}.json")), &data)?;
            Ok::<_, Fault>(Some(code))
        });
        let _ = fs::remove_file(&staged);
        let code = kept.unwrap_or_else(|fault| {
            let head = text!("run_scenario: the receipt of ", name, " was not kept: ");
            notes.push((2, text!(head, fault.words())));
            None
        });
        (code, notes)
    }

    /// `judge_all` runs the judge of each row of `rows`, the scenario's first, against the binding
    /// its receipt must name: the row, the digests of that row and the scenario row, and the
    /// digest `sources` reads for the row's judge. It returns `Some(code)` for a row only when the judge's exit is 0–3 and
    /// the judge's receipt is accepted and kept; otherwise the row gets `None`, as does a row whose
    /// judge `sources` cannot read, which starts no judge and
    /// adds the line `run_scenario: cannot read the judge of <row>: <words>`. The second vector
    /// holds the lines to relay. `binding` holds the run's
    /// `scenario`, `mode`, `defect`, `system_build`, `harness`, `run_id` and `started`.
    ///
    /// # Errors
    ///
    /// `judge_all` returns the fault of an evidence directory it cannot hash and of a staging
    /// directory it cannot make.
    pub fn judge_all(
        &self,
        rows: &[Judged],
        binding: &Object,
        places: &Places<'_>,
    ) -> Result<(Vec<Decided>, Vec<Note>), Fault> {
        let mut binding = binding.clone();
        let evidence = evidence_digests(places.evidence)?;
        binding.insert("evidence", Value::Object(evidence));
        let (mut codes, mut said) = (Vec::new(), Vec::new());
        let Some(scenario) = rows.first() else {
            return Ok((codes, said));
        };
        let staging = places.staging;
        at(fs::DirBuilder::new().mode(0o700).create(staging), staging)?;
        let texted = |text: &str| Value::String(Text::from(text));
        for row in rows {
            let mut expected = binding.clone();
            expected.insert("row", texted(&row.id));
            let command = vec![texted(&row.tool), texted(&row.id)];
            expected.insert("command", Value::Array(command));
            let mut digests = Object::new();
            digests.insert(row.id.as_str(), texted(&row_digest(&row.row)));
            digests.insert(scenario.id.as_str(), texted(&row_digest(&scenario.row)));
            expected.insert("rows", Value::Object(digests));
            let judge = match (self.sources)(self.top, &row.tool) {
                Ok(digest) => digest,
                Err(words) => {
                    let head = text!("run_scenario: cannot read the judge of ", row.id, ": ");
                    said.push((2, text!(head, words)));
                    codes.push((row.id.clone(), None));
                    continue;
                }
            };
            expected.insert("judge", Value::Object(judge));
            let control = row.row.get("control").filter(|_| scenario.id != row.id);
            let rule = control.and_then(|control| string(member(control, "expect")));
            let (code, lines) = self.judge(row, &expected, rule, places);
            codes.push((row.id.clone(), code));
            said.extend(lines);
        }
        let _ = fs::remove_dir(places.staging);
        Ok((codes, said))
    }
}

#[cfg(test)]
#[path = "judging_tests.rs"]
mod tests;
