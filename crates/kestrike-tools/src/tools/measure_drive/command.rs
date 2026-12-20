//! The two commands of `measure-drive`: `plan` prints the driver's plan of a workload file, and
//! `dry` runs the driver on the stand-in client and creates the samples file of the run.
//!
//! This file states two facts for the driver, whose own files name neither the tools crate nor a
//! build configuration: `plan` computes the SHA-256 of the workload file's bytes for the plan's
//! last line, and `dry` reads this build's `cfg!(debug_assertions)` for the samples header.
//!
//! `run` returns the exit status: 0 where the plan is printed or the samples file closed, 1 where
//! the driver stopped ahead of the closing line, the samples file did not take every byte or the
//! plan is not printed whole, and 2 for a usage or input fault. A run that exits 2 prints nothing
//! on standard output and creates no file. `-h` or `--help` as the one word prints the usage text
//! on standard output: 0, or 1 where it is not printed whole.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::NAME;
use super::driver::drive;
use super::plan::Plan;
use super::stand_in::StandIn;
use super::tape::Tape;
use crate::measure::input;
use crate::measure::workload::Workload;

const FILE_MAX_BYTES: u64 = 1 << 20;
const TAPE_MAX_BYTES: u64 = 1 << 32;

const USAGE: &str = "usage: measure-drive plan --workload FILE --run RUN
       measure-drive dry --plan FILE --tape FILE --samples FILE
       measure-drive -h | --help

plan prints the measuring driver's plan of a workload file: seven lines, each a name, a space and
its values, run, object_bytes and metadata_bytes (one number a class), concurrency, steady_s,
saturation_s and workload_sha256, the SHA-256 of the workload file's bytes in 64 lowercase
hexadecimal digits. RUN is the run's id, 1 to 64 bytes of lower-case letters, digits and hyphens;
the tool takes no value that begins with two hyphens, so a RUN it takes begins otherwise.
dry runs the driver on a stand-in client and creates the samples file of form 2 at the path of
--samples, which must name no entry. The tape is the output of measure-tape tape for the plan's
workload: dry refuses a tape whose header names another workload digest than the plan's last
line. The samples header's last member, debug_assertions, is true where this tool was built with
debug assertions on; measure-pair prints no line of the kind from such a file. The
stand-in is an in-memory store that admits every request, answers it at the next turn
of 1,000 microseconds on its own clock, names the owner 0 and reads the wall clock as 0; it keeps
every object of the run in memory. The driver writes the rows of a phase when the phase closes, so
a dry run also holds, until its saturation phase closes, one row for each request of that phase: on
the stand-in that is concurrency * 1,000 * saturation_s rows. The samples file is created with the
mode 0644 at most, so that no group and no other account can write it.
A workload file and a plan are read up to 1 MiB and a tape up to 4 GiB.
Exit 0 where the plan is printed or the samples file closed. Exit 1 where the driver stopped ahead
of the closing line or the samples file did not take every byte, with the samples file left as the
driver wrote it, or the plan is not printed whole. Exit 2 for a usage fault, an input that is
refused or unread, a samples file that is not created (an entry at the path of --samples, or a
directory of that path that takes no new file), and a target other than 64-bit Linux on x86-64 or
aarch64, with standard output empty and no file created.
-h or --help as the one word prints this text on standard output and exits 0, or 1 where it is not
printed whole. A usage fault prints the usage lines above this text's blank line and, last, the
fault on standard error, and none of the text below that line.";

/// The usage lines of [`USAGE`], which stand above its blank line: the words a refused command
/// line is shown, with none of the rules below them.
fn synopsis() -> &'static str {
    USAGE.split_once("\n\n").map_or(USAGE, |(lines, _)| lines)
}

/// Writes `text` to a duplicate of standard output's descriptor: the standard library's handle
/// takes a write to a descriptor that is open for no writing as done.
fn printed(text: &str) -> io::Result<()> {
    let out = io::stdout().as_fd().try_clone_to_owned()?;
    File::from(out).write_all(text.as_bytes())
}

enum Word {
    Plan {
        workload: PathBuf,
        run: OsString,
    },
    Dry {
        plan: PathBuf,
        tape: PathBuf,
        samples: PathBuf,
    },
}

fn arguments(args: &[OsString]) -> Result<Word, String> {
    let given = |value: Option<&OsString>, name: &str| {
        let value = value.ok_or(format!("{name} is missing"))?;
        Ok::<PathBuf, String>(PathBuf::from(value))
    };
    match args.split_first() {
        Some((word, rest)) if word == "plan" => {
            let [workload, run] = input::flags(rest, ["--workload", "--run"])?;
            Ok(Word::Plan {
                workload: given(workload, "--workload")?,
                run: given(run, "--run")?.into_os_string(),
            })
        }
        Some((word, rest)) if word == "dry" => {
            let [plan, tape, samples] = input::flags(rest, ["--plan", "--tape", "--samples"])?;
            Ok(Word::Dry {
                plan: given(plan, "--plan")?,
                tape: given(tape, "--tape")?,
                samples: given(samples, "--samples")?,
            })
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}

/// The plan of the run `run` on the workload file at `workload`, read by the workload reader,
/// with the SHA-256 of the file's bytes as that reader computes it.
pub(super) fn plan(workload: &Path, run: &OsStr) -> Result<Plan, String> {
    let named = |reason: String| format!("{workload:?}: {reason}");
    let bytes = input::file(workload, FILE_MAX_BYTES).map_err(named)?;
    let read = Workload::read(&bytes).map_err(|refusal| named(refusal.to_string()))?;
    Plan::new(
        run.to_str().ok_or("the run is not UTF-8")?,
        read.object_bytes(),
        read.metadata_bytes(),
        read.concurrency(),
        read.steady_s(),
        read.saturation_s(),
        read.sha256(),
    )
}

/// Runs the driver on the stand-in and creates the samples file. The error holds the exit status
/// and its reason: 2 ahead of the driver's start, with no file created, and 1 for a driver's stop.
pub(super) fn dry(plan: &Path, tape: &Path, samples: &Path) -> Result<(), (u8, String)> {
    let refused = |path: &Path, reason: String| (2, format!("{path:?}: {reason}"));
    let text = |path: &Path, limit: u64| {
        let bytes = input::file(path, limit)?;
        String::from_utf8(bytes).map_err(|_| "the file is not UTF-8".to_owned())
    };
    let plan_read = text(plan, FILE_MAX_BYTES).and_then(|text| Plan::read(&text));
    let plan_read = plan_read.map_err(|reason| refused(plan, reason))?;
    let tape_read = text(tape, TAPE_MAX_BYTES).and_then(|text| Tape::read(&text, plan_read));
    let tape_read = tape_read.map_err(|reason| refused(tape, reason))?;
    // The open asks for no write bit of the group or of others, less what the umask takes.
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(samples);
    let out = BufWriter::new(created.map_err(|error| refused(samples, error.to_string()))?);
    let driven = drive(
        &mut StandIn::default(),
        &tape_read,
        cfg!(debug_assertions),
        out,
    );
    driven.map_err(|stop| (1, stop.to_string()))
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    if let [word] = args
        && (word == "-h" || word == "--help")
    {
        let Err(error) = printed(&format!("{USAGE}\n")) else {
            return 0;
        };
        let _ = writeln!(err, "{NAME}: the usage is not printed whole: {error}");
        return 1;
    }
    let word = match input::admit(os, arch, args, arguments) {
        Ok(word) => word,
        Err(reason) => {
            let _ = writeln!(err, "{}\n{NAME}: {reason}", synopsis());
            return 2;
        }
    };
    let done =
        match &word {
            Word::Plan { workload, run } => plan(workload, run)
                .map_err(|reason| (2, reason))
                .and_then(|plan| {
                    let printed = printed(&plan.text());
                    printed.map_err(|error| (1, format!("the plan is not printed whole: {error}")))
                }),
            Word::Dry {
                plan,
                tape,
                samples,
            } => dry(plan, tape, samples),
        };
    match done {
        Ok(()) => 0,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            status
        }
    }
}
