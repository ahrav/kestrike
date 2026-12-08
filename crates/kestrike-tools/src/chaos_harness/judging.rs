//! The harness starts the judge of the scenario row and of each invariant the row lists, each as a
//! child under [`JUDGE_WAIT`], and keeps a receipt only when it describes that judgement.
//!
//! A judge writes its receipt into the run's staging directory. The harness moves a receipt it
//! accepts to its final name by an exclusive create, and removes the staged file whatever the outcome.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::chaos_judges::core::values::{member, object, string};
use crate::chaos_judges::core::{OUTCOMES, parse, row_digest};
use crate::environ::{self, Environ};
use crate::fixtures::close;
use crate::json::{Object, Text, Value};
use crate::process;
use crate::python;
use crate::text::text;

use super::files::{create_new, read_bounded, sha256, text_of};
use super::settings::{Judge, Judged};
use super::sweep::Fault;

pub use crate::chaos_replay::JUDGE_WAIT;

/// The most bytes the harness reads of one receipt.
pub const RECEIPT_BYTES: u64 = 1 << 24;

/// `Note` pairs a relay stream (1 for stdout, 2 for stderr) with text. Captured text can span
/// multiple lines; the harness also sends judge-start errors to stream 2.
pub type Note = (u8, Text);

/// A judged row's id with its judge's exit, `None` when the judge decided nothing.
pub type Decided = (String, Option<u8>);

pub struct Judges<'a> {
    /// The checkout's top, which is each judge's working directory.
    pub top: &'a Path,
    /// The program and the leading words ahead of a judge tool's name.
    pub program: &'a [OsString],
    pub table: &'a [Judge<'a>],
    pub environ: &'a Environ,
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
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = Text::from_os(&entry.file_name());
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
/// `harness`, `judge`, and `rows`. The key's `outcome` must match `OUTCOMES[code]`, and `detail`
/// must be text. The `run` in `data` must match `expected` on `run_id` and `started`, and its
/// `judged` must pass `stamped` and compare lexicographically greater than or equal to `started`.
/// For `code == 1`, `rule` must be `Some`, and `detail` must contain the rule text.
pub fn receipt_accepted(data: &[u8], expected: &Object, rule: Option<&Text>, code: u8) -> bool {
    let Ok(receipt) = parse(data) else {
        return false;
    };
    let (key, run) = (member(&receipt, "key"), member(&receipt, "run"));
    let (Some(key), Some(run)) = (object(key), object(run)) else {
        return false;
    };
    let held = |held: &Object, name: &str| match (held.get(name), expected.get(name)) {
        (Some(held), Some(expected)) => python::equal(held, expected),
        (None, Some(Value::Null)) => true,
        _ => false,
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
    let outcome = OUTCOMES.get(usize::from(code)).copied();
    let decided = key_text(key, "outcome").and_then(Text::to_str);
    if !named.iter().all(|name| held(key, name)) || outcome.is_none() || decided != outcome {
        return false;
    }
    let (judged, started) = (key_text(run, "judged"), key_text(expected, "started"));
    let (Some(judged), Some(started)) = (judged, started) else {
        return false;
    };
    let timed = held(run, "run_id") && held(run, "started") && stamped(judged) && judged >= started;
    let Some(detail) = key_text(key, "detail").filter(|_| timed) else {
        return false;
    };
    code != 1 || rule.is_some_and(|rule| detail.contains(rule))
}

/// `result` gives the run's exit from its judges' exits: 3 when a judge decided nothing, else 1 when
/// an invariant's judge reports broken, else the largest code or 3 if `codes` is empty.
pub fn result(scenario: &str, codes: &[Decided]) -> u8 {
    let decided: Option<Vec<u8>> = codes.iter().map(|(_, code)| *code).collect();
    let Some(decided) = decided else {
        return 3;
    };
    let broken = |(name, code): &Decided| name != scenario && *code == Some(1);
    if codes.iter().any(broken) {
        return 1;
    }
    decided.into_iter().max().unwrap_or(3)
}

impl Judges<'_> {
    /// `started` runs one judge to its end and returns its exit, negative for a signal.
    ///
    /// # Errors
    ///
    /// On timeout, `started` kills and reaps the judge and returns an error note. `started` also
    /// returns an error note if setup, spawning, waiting, or timeout cleanup fails.
    fn started(&self, row: &Judged, places: &Places<'_>) -> Result<i32, Text> {
        let name = row.id.as_str();
        let unrun = |error: io::Error| {
            let head = text!("run_scenario: cannot run the judge of ", name, ": ");
            text!(head, error.to_string())
        };
        let stderr = create_new(&places.capture(name, ".err"), 0o600).map_err(unrun)?;
        let stdout = create_new(&places.capture(name, ".out"), 0o600).map_err(unrun)?;
        let Some((program, leading)) = self.program.split_first() else {
            return Err(unrun(io::ErrorKind::InvalidInput.into()));
        };
        let mut command = Command::new(program);
        command.args(leading).args([&row.tool, name, "--evidence"]);
        command.arg(places.evidence).arg("--receipt");
        command.arg(places.staged(name));
        command.env_clear().current_dir(self.top);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        environ::give(&mut command, self.environ);
        let spawned = environ::check(self.environ).and_then(|()| command.spawn());
        drop(command);
        let mut child = spawned.map_err(unrun)?;
        match process::exited_within(&mut child, self.wait, None) {
            Ok(Some(status)) => Ok(python::returncode(status)),
            Ok(None) => {
                child.kill().and_then(|()| child.wait()).map_err(unrun)?;
                let seconds = self.wait.as_secs().to_string();
                let head = text!(
                    "run_scenario: the judge of ",
                    name,
                    " ran past JUDGE_WAIT_S, "
                );
                Err(text!(head, seconds, " s, and decided nothing"))
            }
            Err(error) => {
                let _ = child.kill().and_then(|()| child.wait());
                Err(unrun(error))
            }
        }
    }

    /// `judge` runs the judge of `row` and returns its exit, or `None` when the judge decided
    /// nothing, with the lines to relay: the judge's standard error and standard output, then the
    /// harness's own notes. A judge decided nothing when it returned a code outside `0..=3`, left no
    /// receipt, left one that [`receipt_accepted`] refuses, or when the harness failed to save the
    /// receipt at its final name as a new file.
    pub fn judge(
        &self,
        row: &Judged,
        expected: &Object,
        rule: Option<&Text>,
        places: &Places<'_>,
    ) -> (Option<u8>, Vec<Note>) {
        let name = row.id.as_str();
        let (code, note) = match self.started(row, places) {
            Ok(code) => (u8::try_from(code).ok().filter(|&code| code <= 3), None),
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
            let mut file = create_new(&places.receipts.join(format!("{name}.json")), 0o644)?;
            file.write_all(&data)?;
            close(file)?;
            Ok::<_, Fault>(Some(code))
        });
        let _ = fs::remove_file(&staged);
        let code = kept.unwrap_or_else(|fault| {
            let words = match &fault {
                Fault::Run(error) => error.words().clone(),
                Fault::Os(error) => Text::from(error.to_string()),
                Fault::Shape(_, words) => words.clone(),
            };
            let head = text!("run_scenario: the receipt of ", name, " was not kept: ");
            notes.push((2, text!(head, words)));
            None
        });
        (code, notes)
    }

    /// `judge_all` runs the judge of each row of `rows`, the scenario's first, against the binding
    /// its receipt must name. It returns `Some(code)` for a row only when `code` is 0–3 and the
    /// judge's receipt is accepted and kept; otherwise the row gets `None`. The second vector holds
    /// the lines to relay. `binding` holds the run's `scenario`, `mode`, `defect`, `system_build`,
    /// `harness`, `run_id` and `started`.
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
        fs::DirBuilder::new().mode(0o700).create(places.staging)?;
        let (mut codes, mut said) = (Vec::new(), Vec::new());
        let scenario = rows.first();
        let text_of = |text: &str| Value::String(Text::from(text));
        for row in rows {
            let tool = self.table.iter().find(|judge| judge.tool == row.tool);
            let digest = tool.map_or("", |judge| judge.digest);
            let mut expected = binding.clone();
            expected.insert("row", text_of(&row.id));
            let command = vec![text_of(&row.tool), text_of(&row.id)];
            expected.insert("command", Value::Array(command));
            let mut digests = Object::new();
            digests.insert(row.id.as_str(), text_of(&row_digest(&row.row)));
            if let Some(scenario) = scenario {
                digests.insert(scenario.id.as_str(), text_of(&row_digest(&scenario.row)));
            }
            expected.insert("rows", Value::Object(digests));
            let mut judge = Object::new();
            judge.insert(row.tool.as_str(), text_of(digest));
            expected.insert("judge", Value::Object(judge));
            let invariant = scenario.is_some_and(|scenario| scenario.id != row.id);
            let control = row.row.get("control").filter(|_| invariant);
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
