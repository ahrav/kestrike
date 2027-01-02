//! [`moved`] loads `state.json` and the stored copy it names with the
//! runner's parsers and checks the build with [`build::verify_recorded`].

use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use crate::capture::{self, Halt};
use crate::cli::Retire;
use crate::state::{Root, State};
use crate::{build, file, instance, signal, snapshot, state};

/// All root listings succeeded, or `campaign dispose` exited 0.
pub const EXIT_DONE: u8 = 0;
/// At least one root listing failed.
pub const EXIT_UNLISTED: u8 = 1;
/// `retire` refused the call before it started `campaign dispose`.
pub const EXIT_REFUSED: u8 = 2;
/// `campaign dispose` ended outside its exits 0, 2, 3 and 4, so the
/// outcome of its write is unknown.
pub const EXIT_UNKNOWN: u8 = 10;
/// `campaign dispose` exited 2: it refused the call.
pub const EXIT_DISPOSE_REFUSED: u8 = 12;
/// `campaign dispose` exited 3 (busy).
pub const EXIT_DISPOSE_BUSY: u8 = 13;
/// `campaign dispose` exited 4 (held).
pub const EXIT_DISPOSE_HELD: u8 = 14;
/// `retire` exits before `campaign dispose` when the listing's disposition
/// count for the finding differs from the count the call names.
pub const EXIT_HISTORY: u8 = 15;

const DISPOSE_WAIT: Duration = Duration::from_secs(600);
/// `LISTINGS_BOUND` caps total listing bytes per document. It equals the
/// bound of one listing, so the first root of a call fits.
const LISTINGS_BOUND: u64 = snapshot::OUTPUT_BOUND;

/// The state directory `dir` after [`moved`] checked it for `build`.
struct Moved {
    dir: PathBuf,
    state: State,
    build: String,
    instance: String,
    /// The build that the copy in force names.
    assigned: String,
}

/// `moved` loads `state.json` and the stored copy that `state.json`
/// names, and checks `build` against its own record.
///
/// # Errors
///
/// `moved` returns the refusal when `state.json` or the copy fails its
/// parser, when `state.json` names no copy, when the copy names `build`,
/// or when [`build::verify_recorded`] returns an error.
fn moved(dir: &Path, build: &str, instance: &str) -> Result<Moved, String> {
    file::existing_private_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for held in [
        build::builds(dir),
        build::dir(dir, build),
        state::assignments(dir),
        state::roots(dir),
    ] {
        match file::existing_private_dir(&held) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(format!("{}: {error}", held.display()));
            }
            _ => {}
        }
    }
    build::verify_recorded(dir, build)?;
    let state =
        state::stored(dir)?.ok_or_else(|| format!("{} is missing", state::path(dir).display()))?;
    let digest = state
        .assignment
        .as_deref()
        .ok_or("state.json names no copy in force")?;
    let assigned = state::copy(dir, digest)?.commit.build;
    if assigned == build {
        return Err(format!(
            "the copy in force names build {build}: the host has not moved to another build"
        ));
    }
    Ok(Moved {
        dir: dir.to_owned(),
        state,
        build: build.to_owned(),
        instance: instance.to_owned(),
        assigned,
    })
}

impl Moved {
    /// `retirable` returns the key and the record of `campaign` in
    /// `state.json`.
    ///
    /// # Errors
    ///
    /// `retirable` returns a reason for refusal when `state.json` records
    /// no such root, when the root's build or instance differs from this
    /// call's, when the root is the current root, or when the root is
    /// marked deleting.
    fn retirable(&self, campaign: &str) -> Result<(&str, &Root), String> {
        let (key, root) = self
            .state
            .roots
            .get_key_value(campaign)
            .ok_or_else(|| format!("state.json records no root {campaign:?}"))?;
        if root.build != self.build {
            return Err(format!(
                "root {key} is of build {}, not of build {}",
                root.build, self.build
            ));
        }
        if root.instance != self.instance {
            return Err(format!(
                "root {key} is recorded under instance {}, and this instance is {}",
                root.instance, self.instance
            ));
        }
        if self.state.current.as_deref() == Some(key.as_str()) {
            return Err(format!("root {key} is the current root"));
        }
        if root.deleting {
            return Err(format!("root {key} is marked deleting"));
        }
        Ok((key, root))
    }

    /// `roots` returns the `state.json` entries that [`Moved::retirable`]
    /// admits, in the order of their keys.
    fn roots(&self) -> Vec<(&str, &Root)> {
        self.state
            .roots
            .keys()
            .filter_map(|campaign| self.retirable(campaign).ok())
            .collect()
    }

    /// `dispose_args` returns the arguments of the `campaign dispose` call
    /// that resolves `finding` of the root `campaign`. The `--state` path
    /// is `<state directory>/roots/<key>/confirm/state`, where `<key>` is
    /// the root's `state.json` key.
    ///
    /// # Errors
    ///
    /// `dispose_args` returns the refusal of [`Moved::retirable`].
    fn dispose_args(&self, campaign: &str, finding: &str) -> Result<Vec<OsString>, String> {
        let (key, _) = self.retirable(campaign)?;
        let confirm = state::roots(&self.dir).join(key).join("confirm/state");
        file::existing_private_dir(&confirm)
            .map_err(|error| format!("{}: {error}", confirm.display()))?;
        Ok(vec![
            "dispose".into(),
            "--state".into(),
            confirm.into_os_string(),
            "--finding".into(),
            finding.into(),
            "--disposition".into(),
            "resolved".into(),
            "--evidence".into(),
            format!("the assignment moved to build {}", self.assigned).into(),
        ])
    }

    /// Both forms of `retire` list a root through `listing`, so each
    /// listing follows the cursor check of [`snapshot::confirmed`].
    fn listing(&self, key: &str) -> Result<(Vec<u8>, Value), String> {
        let dir = state::roots(&self.dir).join(key);
        let program = build::campaign(&self.dir, &self.build);
        let confirmed = snapshot::confirmed(&dir)?;
        snapshot::listing(&program, &dir, confirmed, Halt::OnStop)
    }

    fn history(&self, campaign: &str, finding: &str) -> Result<u64, String> {
        let (key, _) = self.retirable(campaign)?;
        let (_, listing) = self.listing(key)?;
        let (rows, _) = snapshot::arrays(&listing)
            .ok_or("campaign findings printed no findings and release_blockers arrays")?;
        let mut held = rows.iter().filter(|row| row["id"] == finding);
        let (Some(row), None) = (held.next(), held.next()) else {
            return Err(format!(
                "the listing of root {key} holds no one row of finding {finding}"
            ));
        };
        let entries = row["dispositions"].as_array().ok_or_else(|| {
            format!("the listing of root {key} holds no dispositions of finding {finding}")
        })?;
        Ok(entries.len() as u64)
    }
}

/// `path` as one word of a shell's command line: as it stands where a shell reads each of its characters
/// as itself, and in single quotes elsewhere. A `=` is no such character: a shell reads the word
/// `data=one/tool` at the start of a command as an assignment.
fn word(path: &Path) -> String {
    let text = path.display().to_string();
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-+:,@%".contains(&byte);
    if text.bytes().all(plain) {
        text
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The command by which `program` lists the findings of the confirm state `state`,
/// as a shell reads it.
fn listing_command(program: &Path, state: &Path) -> String {
    format!("{} findings --state {}", word(program), word(state))
}

/// `listed` returns a per-root listing report and a completeness flag.
/// `listed` retains a row for every root that [`Moved::roots`] returns,
/// including a root whose confirmed count or listing fails: that row
/// carries the error in the listing's place and clears the flag.
fn listed(moved: &Moved, bound: u64) -> (Value, bool) {
    let program = build::campaign(&moved.dir, &moved.build);
    let mut complete = true;
    let mut held: u64 = 0;
    let roots: Vec<Value> = moved
        .roots()
        .into_iter()
        .map(|(campaign, root)| {
            let state = state::roots(&moved.dir)
                .join(campaign)
                .join("confirm/state");
            let past = |held: u64, phrase: &str| {
                format!(
                    "the listings of this call hold {held} bytes {phrase}, past their total of \
                     {bound}: list this root by itself with {}",
                    listing_command(&program, &state)
                )
            };
            let listing = unstopped()
                .and_then(|()| {
                    if held > bound {
                        Err(past(held, "ahead of this root"))
                    } else {
                        Ok(())
                    }
                })
                .and_then(|()| moved.listing(campaign))
                .and_then(|(bytes, listing)| {
                    if snapshot::arrays(&listing).is_none() {
                        return Err(
                            "campaign findings printed no findings and release_blockers arrays"
                                .to_owned(),
                        );
                    }
                    held = held.saturating_add(bytes.len() as u64);
                    if held > bound {
                        return Err(past(held, "with this root's"));
                    }
                    Ok(listing)
                });
            let mut row = json!({
                "campaign": campaign,
                "confirmation": root.confirmation.name(),
                "pending": root.pending,
            });
            match listing {
                Ok(listing) => row["listing"] = listing,
                Err(error) => {
                    complete = false;
                    row["error"] = json!(error);
                }
            }
            row
        })
        .collect();
    let document = json!({
        "build": moved.build,
        "assigned": moved.assigned,
        "instance": moved.instance,
        "roots": roots,
    });
    (document, complete)
}

fn disposed(program: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut command = Command::new(program);
    command.args(args);
    let ended = capture::run(
        "campaign dispose",
        &mut command,
        DISPOSE_WAIT,
        snapshot::OUTPUT_BOUND,
        Halt::OnStop,
    );
    let output = match ended {
        Ok(output) => output,
        Err(error) => {
            let _ = writeln!(
                err,
                "sim-host retire: {error}; the outcome of the write is unknown"
            );
            return EXIT_UNKNOWN;
        }
    };
    let passed = out.write_all(&output.stdout).and_then(|()| out.flush());
    if let Err(error) = err.write_all(&output.stderr).and(passed) {
        let _ = writeln!(
            err,
            "sim-host retire: the output of campaign dispose was not passed on: {error}"
        );
    }
    match output.code {
        0 => EXIT_DONE,
        2 => EXIT_DISPOSE_REFUSED,
        3 => EXIT_DISPOSE_BUSY,
        4 => EXIT_DISPOSE_HELD,
        code => {
            let _ = writeln!(
                err,
                "sim-host retire: campaign dispose ended with code {code}, an exit code or 128 \
                 plus a signal's number; the outcome of the write is unknown"
            );
            EXIT_UNKNOWN
        }
    }
}

fn retire(
    options: &Retire,
    instance: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let moved = moved(&options.state, &options.build, instance)?;
    let Some(disposal) = &options.disposal else {
        let (document, complete) = listed(&moved, LISTINGS_BOUND);
        out.write_all(format!("{document:#}\n").as_bytes())
            .and_then(|()| out.flush())
            .map_err(|error| format!("standard output: {error}"))?;
        return Ok(if complete { EXIT_DONE } else { EXIT_UNLISTED });
    };
    let args = moved.dispose_args(&disposal.root, &disposal.finding)?;
    unstopped()?;
    let held = moved.history(&disposal.root, &disposal.finding)?;
    if held != disposal.dispositions {
        let _ = writeln!(
            err,
            "sim-host retire: finding {} of root {} holds {held} dispositions and the call names \
             {}; no disposition was written",
            disposal.finding, disposal.root, disposal.dispositions
        );
        return Ok(EXIT_HISTORY);
    }
    unstopped()?;
    let program = build::campaign(&moved.dir, &moved.build);
    Ok(disposed(&program, &args, out, err))
}

fn unstopped() -> Result<(), String> {
    if signal::stopping() {
        return Err("a stop was requested, so no command of the build was started".into());
    }
    Ok(())
}

pub fn run(options: &Retire) -> u8 {
    let ended = signal::install()
        .map_err(|error| format!("signal handlers: {error}"))
        .and_then(|()| instance::instance_id())
        .and_then(|instance| {
            let mut out =
                crate::standard_output().map_err(|error| format!("standard output: {error}"))?;
            retire(options, &instance, &mut out, &mut std::io::stderr())
        });
    match ended {
        Ok(code) => code,
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "sim-host retire: {refusal}");
            EXIT_REFUSED
        }
    }
}

#[cfg(test)]
#[path = "retire_tests.rs"]
mod tests;
