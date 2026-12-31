//! The two commands of `measure-drive`: `plan` prints the driver's plan of a workload file, and
//! `dry` runs the driver on the stand-in client, creates the samples file of the run and prints
//! the SHA-256 of that file's bytes.
//!
//! This file states four facts for the driver, whose own files name neither the tools crate nor a
//! build configuration: `plan` computes the SHA-256 of the workload file's bytes for the plan's
//! last line, and `dry` reads this build's `cfg!(debug_assertions)` for the samples header,
//! states for the header's `patches` that this tool links no native install, and computes the
//! SHA-256 of the bytes the driver wrote into the samples file, which it holds the file to at
//! one read, for its one line on standard output.
//!
//! `run` returns the exit status: 0 where the plan is printed, or the samples file closed and
//! its digest line is printed; 1 where the driver stopped ahead of the closing line, the samples
//! file did not take every byte or is not synced, read for its digest and closed, or the plan or
//! the digest line is not printed whole; and 2 for a usage or input fault and for a SIGXFSZ that
//! cannot be caught. A run that exits 2 prints nothing on standard output and creates no file,
//! and a dry run prints its line at exit 0 alone, short of a line that is not printed whole.

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::NAME;
use super::client::Client;
use super::driver::drive;
use super::plan::Plan;
use super::stand_in::StandIn;
use super::tape::Tape;
use crate::fixtures::close;
use crate::measure::input;
use crate::measure::workload::Workload;
use crate::python::hex;
use crate::stream::{block_file_size_signal, catch_file_size_signal};
use crate::tools::measure_raw_pair::plan::within_ceilings;

const FILE_MAX_BYTES: u64 = 1 << 20;
const TAPE_MAX_BYTES: u64 = 1 << 32;

pub(crate) const SPARE: &str = "the workload file's restart_span_s is above its steady_s, so its \
                                tape would hold open rows that no steady phase reads";

const USAGE: &str = "usage: measure-drive plan --workload FILE --run RUN
       measure-drive dry --plan FILE --tape FILE --samples FILE
On the measurement road this tool stands behind measure-raw-pair and ahead of measure-pair:
docs/agents/tools.md, section The measurement road.
plan prints the measuring driver's plan of a workload file: seven lines, each a name, a space and
its values, run, object_bytes and metadata_bytes (one number a class), concurrency, steady_s,
saturation_s and workload_sha256, the SHA-256 of the workload file's bytes in 64 lowercase
hexadecimal digits. RUN is the run's id, 1 to 64 bytes of lower-case letters, digits and hyphens;
the tool takes no value that begins with two hyphens, so a RUN it takes begins otherwise. plan
refuses a workload file whose restart_span_s is above its steady_s, as measure-pair refuses a
driver's file of such a workload. It refuses a workload file whose sizes.volume_gib is above 95
or whose rates.requests_per_second is above 13,900 as well, which is exit 2.
dry runs the driver on a stand-in client and creates the samples file of form 2 at the path of
--samples, which must name no entry. The tape is the output of measure-tape tape for the plan's
workload: dry refuses a tape whose header names another workload digest than the plan's last
line. The samples header's last member, debug_assertions, is true where this tool was built with
debug assertions on; measure-pair prints no line of the kind from such a file. The header's
patches is null: this tool links no native install, and measure-pair carries the mark no_install
in each line it prints from such a file. Its two other marks are of other files: owner_unstated
of a driver's file whose header states no pair for the owner, and no_digests of the hit gate's
file, whose form states no digests. The
stand-in is an in-memory store that admits every request, answers it at the next turn
of 1,000 microseconds on its own clock, names the owner 0 and reads the wall clock as 0; it keeps
every object of the run in memory. The samples header's members hold stand_in at the value 1 in
every build of the tool: measure-pair writes a header's members into each line it prints from the
file and into the record of --record. A row's last three members are order, the count of the run's
calls that the stand-in admitted ahead of it, in_flight, the count of requests the stand-in held
admitted directly behind its admission, itself among them, and engine_us, the instant of an
engine's admission, which is null: the stand-in reports none. Each phase's opening and closing
line holds, behind its stamp, counters, the six counts of the client's port at that bound, its
five allowance counts, of inbound bandwidth, outbound bandwidth, packets a second, tracked
connections and link-local traffic, and then the receiving port's count of missed frames, each
null on the stand-in, which reads no port, handle_counters, the client's own counters by name,
an empty map on the stand-in, and poll_turns, the cumulative count of turns of the thread that
turns the client's poll, read at that bound: the driver's own count of its turns on the
stand-in, which states the driver's thread as the one that turns its poll. A driver whose
client states a thread of its own runtime writes that runtime's count there, and no such member
where the runtime gives none or the client states neither thread; the member is never 0 in a
missing count's place and never a member of the header. Behind it such a driver's line states
poll_cpu_us, that thread's cumulative CPU time in microseconds as its own clock read at that
bound, and a closing line poll_longest_us, that thread's longest turn of the phase in
microseconds, each where the client's runtime gave the reading and never 0 in a missing
reading's place; the stand-in has no such thread, and its file states neither.
The read-back between the steady phase and the saturation writes
an opening and a closing line of the word read_back, with the same members and no row between
them. measure-pair lines reads a driver's file only beside its own flag
--sustained-bits-per-second, the client class's sustained rate, from which and from the
workload file it derives the cap of each throughput row, as its usage states; a driven run
reads the client's port alone and not the owner's. The driver writes the rows of a
phase when the phase closes, so
a dry run also holds, until its saturation phase closes, one row for each request of that phase: on
the stand-in that is concurrency * 1,000 * saturation_s rows. The saturation admits at most
33,554,432 requests, a working value: a run whose span is still open at that count takes the
decisions of the requests it has admitted and stops with no closing line, which is exit 1, so a
dry run closes only where concurrency * 1,000 * saturation_s is at most that count. The load
stops the run with a failed line where the fills of one body size that ended refused or failed,
times 1,000, pass the fills the tape plans for that size, a working value as well; the stand-in
fails no fill. At each 65,536 fills of the load that have ended the driver writes one line of
progress to standard error. In the steady phase each turn offers every call that waits for
admission again, so under a backlog the driver's own turn grows with the queue; lag_us, which
measure-pair states in its record, is the largest lateness of a steady GET's first offer behind
its intended send, and no measure of a turn's time, of the offers a call took or of a call's
wait for a slot. The open that creates the samples file asks for the
mode 0644: the file holds the bits of 0644 that the process's file mode mask leaves, so that no
group and no other account can write it, and dry reads no mode back from a file system that
makes up its own.
Behind a run that closed, dry syncs the data of the samples file it created, reads that file
from its start through the handle it holds, whatever entry the path of --samples names by then,
closes it and then
prints one line on standard output and nothing else there: samples_sha256, a space and the
SHA-256 of the bytes the driver wrote into the file, in 64 lowercase hexadecimal digits, the value
that measure-pair lines takes as --samples-sha256. The driver's writer counts and hashes the bytes
the file accepts, and the read, which ends one byte past that count, holds the file to them: a
file that holds other bytes at that read, more or fewer among them, is not read for its digest,
which is exit 1 with no line. The handle guards against a replaced path, and the comparison
against an edit in place ahead of the read. The line promises nothing of the file behind that
read: it is a receipt of the driver's bytes for the file a reader opens only where no other
writer holds the samples file from that read on. A run that ends otherwise prints no such line.
A workload file and a plan are read up to 1 MiB and a tape up to 4 GiB.
Exit 0 where the plan is printed, or the samples file closed and its line is printed. Exit 1
where the driver stopped ahead of the closing line or the samples file did not take every byte,
with the samples file left as the driver wrote it, where the file is not synced, read for its
digest and closed, or where the plan or the line samples_sha256 is not printed whole: a write of
it fails, or, where standard output is a regular file, the sync of that file's data behind the
write, or the close behind that. A print that fails can leave part or all of the plan or of the
line samples_sha256 on standard output, so a consumer reads the line behind exit status 0 alone.
Exit 2 for a
usage fault, an input that is
refused or unread, a samples file that is not created (an entry at the path of --samples, or a
directory of that path that takes no new file), a target other than 64-bit Linux on x86-64 or
aarch64, and a SIGXFSZ that cannot be caught, with standard output empty and no file created.
Where SIGXFSZ cannot be caught the command blocks it for the one line it writes on standard
error; where the block fails as well, that line is written under the action SIGXFSZ had at the
command's start.
The command catches SIGXFSZ, so a write that a soft file size limit stops returns its error: a
samples file, a plan or a line samples_sha256 at the limit is exit 1.";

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
/// with the SHA-256 of the file's bytes as that reader computes it. A workload above the span's
/// or the rate's ceiling is refused under the file's path, as the reader's refusals are.
pub(super) fn plan(workload: &Path, run: &OsStr) -> Result<Plan, String> {
    let named = |reason: String| format!("{workload:?}: {reason}");
    let bytes = input::file(workload, FILE_MAX_BYTES).map_err(named)?;
    let read = Workload::read(&bytes).map_err(|refusal| named(refusal.to_string()))?;
    within_ceilings(&read).map_err(named)?;
    if read.restart_span_s() > read.steady_s() {
        return Err(named(SPARE.to_owned()));
    }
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

/// Creates the samples file at `samples`, open for reading and writing, and returns the dry
/// run's line of the run on `client` into it, as [`dried_into`] gives it.
///
/// # Errors
///
/// The exit status and its reason, and no line: 2 for a samples file that is not created, and
/// the errors of [`dried_into`].
pub(super) fn dried<C: Client>(
    client: &mut C,
    tape: &Tape,
    samples: &Path,
) -> Result<String, (u8, String)> {
    // The open asks for no write bit of the group or of others, less what the umask takes.
    let created = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(samples);
    let file = created.map_err(|error| (2, format!("{samples:?}: {error}")))?;
    dried_into(client, tape, file, samples, || ())
}

/// A writer that counts and hashes the bytes `out` accepts: what the run wrote into its
/// samples file, whatever the file holds later.
struct Taken<W> {
    out: W,
    count: u64,
    hash: Sha256,
}

impl<W: Write> Write for Taken<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let taken = self.out.write(bytes)?;
        self.hash.update(&bytes[..taken]);
        self.count += taken as u64;
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Runs the driver on `client` into `file`, the samples file of the run, open for reading and
/// writing, with this build's word on debug assertions and no patch set for the header: this
/// tool links no native install. The run's writer counts and hashes the bytes `file` accepts.
/// Behind a run that closed it syncs the file's data, runs `synced`, reads the file from its
/// start through `file`, at the most one byte past that count, closes `file` and returns the
/// one line of a dry run's standard output: `samples_sha256`, a space, the SHA-256 of the
/// bytes the run wrote and a line feed. The line is given only where the bytes read are those
/// bytes, by their count and their SHA-256, so it states what the file held at that read,
/// whatever entry stands by then at `samples`, the path that a reason names, and promises
/// nothing of the file behind the read. `synced` is the command's step between the sync and
/// the read, which does nothing.
///
/// # Errors
///
/// The exit status 1 and its reason, and no line: a driver's stop, with the file left as the
/// driver wrote it, a sync, a read or a close of the file that fails, and a file that holds
/// other bytes at its read than the run wrote, more or fewer among them, which is a file not
/// read for its digest.
pub(super) fn dried_into<C: Client>(
    client: &mut C,
    tape: &Tape,
    file: File,
    samples: &Path,
    synced: impl FnOnce(),
) -> Result<String, (u8, String)> {
    let mut taken = Taken {
        out: &file,
        count: 0,
        hash: Sha256::new(),
    };
    let out = BufWriter::new(&mut taken);
    let driven = drive(client, tape, cfg!(debug_assertions), None, out);
    driven.map_err(|stop| (1, stop.to_string()))?;
    let (count, wrote) = (taken.count, hex(&taken.hash.finalize()));
    let failed = |step: &'static str| {
        move |error: io::Error| {
            (
                1,
                format!("{samples:?}: the samples file is not {step}: {error}"),
            )
        }
    };
    // The sync and the close report a write that the kernel took from the driver and the file's
    // storage then refused.
    file.sync_data().map_err(failed("synced"))?;
    synced();
    let read = digest(&file, count).map_err(failed("read for its digest"))?;
    if read != wrote {
        let other = format!("the file holds other bytes than the {count} the run wrote");
        return Err(failed("read for its digest")(io::Error::other(other)));
    }
    close(file).map_err(failed("closed"))?;
    Ok(format!("samples_sha256 {wrote}\n"))
}

/// The SHA-256 of the bytes of `file` from its start to its end, read through `file` in blocks
/// of 64 KiB, in 64 lowercase hexadecimal digits, where the file holds `count` bytes. The read
/// ends one byte past `count`, which shows a longer file.
///
/// # Errors
///
/// A seek or a read that fails, and a file of more bytes than `count` or fewer.
fn digest(mut file: &File, count: u64) -> io::Result<String> {
    file.rewind()?;
    let mut bounded = file.take(count.saturating_add(1));
    let (mut hash, mut block, mut held) = (Sha256::new(), vec![0; 1 << 16], 0u64);
    loop {
        match bounded.read(&mut block) {
            Ok(0) => break,
            Ok(read) => {
                hash.update(&block[..read]);
                held += read as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let other = match held.cmp(&count) {
        Ordering::Equal => return Ok(hex(&hash.finalize())),
        Ordering::Less => {
            format!("the file holds {held} bytes, fewer than the {count} the run wrote")
        }
        Ordering::Greater => format!("the file holds more than the {count} bytes the run wrote"),
    };
    Err(io::Error::other(other))
}

/// Writes `text` to `out`, syncs the data of `out` through `sync` where `out` is a regular
/// file by its descriptor's own kind, and closes `out` through `close`, with each result read.
/// `out` is a duplicate of standard output: the descriptor it was made from still holds the
/// open file, so the duplicate's close releases nothing and reports no write that a
/// filesystem took and then refused, which the sync does report. A text is printed whole only
/// behind a sync and a close that report no error. A pipe, a terminal and a device take no
/// sync.
pub(crate) fn printed(
    mut out: File,
    text: &str,
    sync: impl FnOnce(&File) -> io::Result<()>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<()> {
    out.write_all(text.as_bytes())?;
    if out.metadata()?.is_file() {
        sync(&out)?;
    }
    close(out)
}

/// `run` first catches SIGXFSZ for the process, as `measure-pair` does, so a write that a soft
/// file size limit stops, of the samples file or of standard output where that is a file,
/// returns an error in place of ending the run by the signal. The handler stays installed for
/// the process behind the return, a usage fault among the returns: a caller that keeps a
/// handler of its own for SIGXFSZ starts the tool in a child. Where the handler cannot be
/// installed, `run` blocks SIGXFSZ in the calling thread, writes one line on standard error and
/// returns 2 ahead of every read. With the signal blocked, that line's write returns its error
/// where standard error is a file at its soft file size limit, and the run still returns 2;
/// where the block fails as well, the line is written under the action SIGXFSZ had at the
/// tool's start.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    if let Err(error) = catch_file_size_signal() {
        let _ = block_file_size_signal();
        let _ = writeln!(err, "{NAME}: SIGXFSZ cannot be caught: {error}");
        return 2;
    }
    // The text goes to a duplicate of the descriptor: the standard library's handle takes a
    // write to a descriptor that is open for no writing as done.
    let out = || io::stdout().as_fd().try_clone_to_owned().map(File::from);
    match told(args, out, File::sync_data, close) {
        Ok(()) => 0,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            status
        }
    }
}

/// What [`run`] does behind the catch of SIGXFSZ: reads the words, makes the text of the
/// word, and prints it through [`printed`] to the file `out` gives, with `sync` and `close` as
/// that print's two steps behind its write.
///
/// # Errors
///
/// The exit status and the reason for standard error: 2 with the usage for words outside it,
/// the status of a text that is not made, and 1 for a text that is not printed whole, where
/// `out` gives no file or the write, the sync or the close fails.
pub(super) fn told(
    args: &[OsString],
    out: impl FnOnce() -> io::Result<File>,
    sync: impl FnOnce(&File) -> io::Result<()>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<(), (u8, String)> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let word = input::admit(os, arch, args, arguments);
    let word = word.map_err(|reason| (2, format!("{reason}\n{USAGE}")))?;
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
    let text = text?;
    let printed = out().and_then(|out| printed(out, &text, sync, close));
    printed.map_err(|error| (1, format!("{what} is not printed whole: {error}")))
}
