//! The two commands of `measure-drive`: `plan` prints the driver's plan of a workload file, and
//! `dry` runs the driver on the stand-in client, creates the samples file of the run and prints
//! the SHA-256 of that file's bytes.
//!
//! This file states four facts for the driver, whose own files name neither the tools crate nor a
//! build configuration: `plan` computes the SHA-256 of the workload file's bytes for the plan's
//! last line, and `dry` reads this build's `cfg!(debug_assertions)` for the samples header,
//! states for the header's `patches` that this tool links no native install, and computes the
//! SHA-256 of the samples file it closed for its one line on standard output.
//!
//! `run` returns the exit status: 0 where the plan is printed, or the samples file closed and
//! its digest line is printed; 1 where the driver stopped ahead of the closing line, the samples
//! file did not take every byte or is not read again for its digest, or the plan or the digest
//! line is not printed whole; and 2 for a usage or input fault. A run that exits 2 prints
//! nothing on standard output and creates no file, and a dry run prints its line at exit 0
//! alone, short of a line that is not printed whole.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::NAME;
use super::client::Client;
use super::driver::drive;
use super::plan::Plan;
use super::stand_in::StandIn;
use super::tape::Tape;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::workload::Workload;

const FILE_MAX_BYTES: u64 = 1 << 20;
const TAPE_MAX_BYTES: u64 = 1 << 32;

const USAGE: &str = "usage: measure-drive plan --workload FILE --run RUN
       measure-drive dry --plan FILE --tape FILE --samples FILE
plan prints the measuring driver's plan of a workload file: seven lines, each a name, a space and
its values, run, object_bytes and metadata_bytes (one number a class), concurrency, steady_s,
saturation_s and workload_sha256, the SHA-256 of the workload file's bytes in 64 lowercase
hexadecimal digits. RUN is the run's id, 1 to 64 bytes of lower-case letters, digits and hyphens;
the tool takes no value that begins with two hyphens, so a RUN it takes begins otherwise.
dry runs the driver on a stand-in client and creates the samples file of form 2 at the path of
--samples, which must name no entry. The tape is the output of measure-tape tape for the plan's
workload: dry refuses a tape whose header names another workload digest than the plan's last
line. The samples header's last member, debug_assertions, is true where this tool was built with
debug assertions on; measure-pair prints no line of the kind from such a file. The header's
patches is null: this tool links no native install, and measure-pair carries the mark no_install
in each line of such a file. The
stand-in is an in-memory store that admits every request, answers it at the next turn
of 1,000 microseconds on its own clock, names the owner 0 and reads the wall clock as 0; it keeps
every object of the run in memory. A row's last three members are order, the count of the run's
calls that the stand-in admitted ahead of it, in_flight, the count of requests the stand-in held
admitted directly behind its admission, itself among them, and engine_us, the instant of an
engine's admission, which is null: the stand-in reports none. Each phase's opening and closing
line holds, behind its stamp, counters, the six counts of the client's port at that bound, each
null on the stand-in, which reads no port, handle_counters, the client's own counters by name,
an empty map on the stand-in, and poll_turns, the cumulative count of turns of the thread that
turns the client's poll, read at that bound: the driver's own count of its turns on the
stand-in, whose poll the driver's thread turns. A driver whose client's runtime turns the poll
on a thread of its own writes that runtime's count there, and no such member where the runtime
gives none; the member is never 0 in a missing count's place and never a member of the header.
The read-back between the steady phase and the saturation writes
an opening and a closing line of the word read_back, with the same members and no row between
them. The driver writes the rows of a
phase when the phase closes, so
a dry run also holds, until its saturation phase closes, one row for each request of that phase: on
the stand-in that is concurrency * 1,000 * saturation_s rows. The samples file is created with the
mode 0644 at most, so that no group and no other account can write it.
Behind the close of the samples file of a run that closed, dry reads the file again whole and
prints one line on standard output and nothing else there: samples_sha256, a space and the
SHA-256 of the file's bytes in 64 lowercase hexadecimal digits, the value that measure-pair
lines takes as --samples-sha256. A run that ends otherwise prints no such line.
A workload file and a plan are read up to 1 MiB and a tape up to 4 GiB.
Exit 0 where the plan is printed, or the samples file closed and its line is printed. Exit 1
where the driver stopped ahead of the closing line or the samples file did not take every byte,
with the samples file left as the driver wrote it, where the closed file is not read again for
its digest, or where the plan or the line samples_sha256 is not printed whole. Exit 2 for a
usage fault, an input that is
refused or unread, a samples file that is not created (an entry at the path of --samples, or a
directory of that path that takes no new file), and a target other than 64-bit Linux on x86-64 or
aarch64, with standard output empty and no file created.";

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

/// Runs the driver on the stand-in, creates the samples file and returns the dry run's line for
/// standard output, as [`dried`] gives it. The error holds the exit status and its reason: 2
/// ahead of the driver's start, with no file created, and the errors of [`dried`].
pub(super) fn dry(plan: &Path, tape: &Path, samples: &Path) -> Result<String, (u8, String)> {
    let refused = |path: &Path, reason: String| (2, format!("{path:?}: {reason}"));
    let text = |path: &Path, limit: u64| {
        let bytes = input::file(path, limit)?;
        String::from_utf8(bytes).map_err(|_| "the file is not UTF-8".to_owned())
    };
    let plan_read = text(plan, FILE_MAX_BYTES).and_then(|text| Plan::read(&text));
    let plan_read = plan_read.map_err(|reason| refused(plan, reason))?;
    let tape_read = text(tape, TAPE_MAX_BYTES).and_then(|text| Tape::read(&text, plan_read));
    let tape_read = tape_read.map_err(|reason| refused(tape, reason))?;
    dried(&mut StandIn::default(), &tape_read, samples)
}

/// Creates the samples file at `samples` and runs the driver on `client` into it, with this
/// build's word on debug assertions and no patch set for the header: this tool links no native
/// install. Behind the close of the file of a run that closed, reads the file again whole and
/// returns the one line of a dry run's standard output: `samples_sha256`, a space, the SHA-256
/// of the file's bytes and a line feed. The digest is of the bytes that stand at the path, so
/// it is the one a later reader of the file computes.
///
/// # Errors
///
/// The exit status and its reason, and no line: 2 for a samples file that is not created, and 1
/// for a driver's stop, with the file left as the driver wrote it, and for a closed file that
/// is not read again.
pub(super) fn dried<C: Client>(
    client: &mut C,
    tape: &Tape,
    samples: &Path,
) -> Result<String, (u8, String)> {
    let named = |reason: String| format!("{samples:?}: {reason}");
    // The open asks for no write bit of the group or of others, less what the umask takes.
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(samples);
    let out = BufWriter::new(created.map_err(|error| (2, named(error.to_string())))?);
    // The driver owns the writer and drops it where it returns, which closes the file.
    let driven = drive(client, tape, cfg!(debug_assertions), None, out);
    driven.map_err(|stop| (1, stop.to_string()))?;
    let bytes = input::file(samples, u64::MAX).map_err(|reason| (1, named(reason)))?;
    Ok(format!("samples_sha256 {}\n", sha256::hex(&bytes)))
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let word = match input::admit(os, arch, args, arguments) {
        Ok(word) => word,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    // What the word gives standard output, with the name of that text for a failed write.
    let (text, what) = match &word {
        Word::Plan { workload, run } => {
            let plan = plan(workload, run).map_err(|reason| (2, reason));
            (plan.map(|plan| plan.text()), "the plan")
        }
        Word::Dry {
            plan,
            tape,
            samples,
        } => (dry(plan, tape, samples), "the line samples_sha256"),
    };
    let done = text.and_then(|text| {
        // The text goes to a duplicate of the descriptor: the standard library's handle takes
        // a write to a descriptor that is open for no writing as done.
        let out = io::stdout().as_fd().try_clone_to_owned();
        let printed = out.and_then(|out| File::from(out).write_all(text.as_bytes()));
        printed.map_err(|error| (1, format!("{what} is not printed whole: {error}")))
    });
    match done {
        Ok(()) => 0,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            status
        }
    }
}
