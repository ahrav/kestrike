//! `RESERVE_S` allocates part of `KESTRIKE_CELL_LIMIT_S` to supervision and finalization:
//! `OVERHEAD_S` for each step's supervisor in addition to the step's time limit, `JUDGE_S` for
//! the judge, `STOP_S` for the tool to stop a child once, and `CLOSE_S` for the record and the
//! lines.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::NAME;
use super::children::{self, Output, Patience};
use super::image::Image;
use super::inputs::Inputs;
use super::record::{self, Collected, Facts, Held};
use super::state::{JOB, RECEIPT, RECORD, SAMPLES, State, TARGETS, WORKLOAD};
use crate::measure::fio;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::process::{self, INTERRUPT};
use crate::tools::lane_supervise::{GRACE, LAUNCH, REAP, TIMED_OUT};

const FILE_MAX_BYTES: u64 = 1 << 20;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;

/// `lane-supervise` has `PROBE_S` seconds to probe state reads before launch.
const PROBE_S: u64 = 20;
const OVERHEAD_S: u64 = PROBE_S + LAUNCH.as_secs() + GRACE.as_secs() + REAP.as_secs();
const JUDGE_S: u64 = 60;
const PATIENCE: Patience = Patience {
    term: Duration::from_secs(GRACE.as_secs() + REAP.as_secs() + 5),
    kill: REAP,
    drain: Duration::from_secs(2),
};
const STOP_S: u64 = PATIENCE.term.as_secs() + PATIENCE.kill.as_secs();
const CLOSE_S: u64 = 10;
pub(super) const RESERVE_S: u64 = OVERHEAD_S + JUDGE_S + OVERHEAD_S + STOP_S + CLOSE_S;
const PIPE_BUF: usize = 4096;
const POLL_MS: libc::c_int = 100;

pub(super) const USAGE: &str = "usage: measure-raw
One raw-mode measure of a cell: the steps of measure-judge fio-run, then the judgement of
measure-judge fio over the receipt that run published. The command takes no argument and reads
these variables, each UTF-8:
  KESTRIKE_CELL_RUN       the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CLASS     baseline, noise, characterization or candidate
  KESTRIKE_CELL_COMMIT    the commit the tools binary was built from, 40 lowercase hexadecimal
                          digits
  KESTRIKE_CELL_DEVICE    the device fio writes, an absolute path that gives fio one device
                          word: a block device or a regular file. Its data is lost: fio's
                          prefill writes the whole span. fio opens it by name: the caller
                          keeps that name bound to one disposable device that nothing else
                          uses until no process of the run uses it
  KESTRIKE_CELL_BYTES     the workload's span, sizes.volume_gib * 2^30, in decimal digits
  KESTRIKE_CELL_STATE     the state directory, an absolute path whose last name is a directory
                          of the command's user that its group and others cannot write, with
                          no entry. It stays at that path until the command exits
  KESTRIKE_CELL_LIMIT_S   seconds of CLOCK_MONOTONIC the command may take, in decimal digits,
                          1 to 604800 and above 365 plus the workload's timed sections
  KESTRIKE_CELL_WORKLOAD  the workload file, an absolute path, of at most 1 MiB
  KESTRIKE_CELL_FIO       the fio program, an absolute path: an executable regular file. The
                          judge takes the output of fio 3.32 alone, and reads the release from
                          the output, behind fio's writes
  KESTRIKE_CELL_TOOLS     the kestrike-tools binary whose measure-judge runs, an absolute path:
                          an executable regular file of at most 1 GiB that starts as an
                          ELF program
  KESTRIKE_CELL_TARGETS   the targets file, an absolute path, of at most 1 MiB, with the class
                          candidate and no other
The two numbers take leading zeros.
Admission, in order; each refusal of it writes no file and exits 1. The command refuses a
KESTRIKE_CELL_LIMIT_S of 365 or less; catches SIGXFSZ, so that a write past a file size limit
is an error of that write; records SIGINT, SIGTERM and SIGHUP from here on, each unless it is
ignored at the command's start: such a signal stays ignored for the command and its children,
is not recorded and stops no child; refuses
a SIGCHLD that is ignored or set with SA_NOCLDWAIT, and a kernel that opens no process
descriptor; reads and fits the workload file; refuses a
KESTRIKE_CELL_BYTES other than the span; copies KESTRIKE_CELL_TOOLS, looked up and then opened
once as a regular file, into a sealed memory file and takes the SHA-256 of that copy; requires
the fio program and the device to stand; reads the targets file where one is given; opens the
state directory with no link followed at its last name, takes an exclusive lock on it, which a
second run meets as a refusal, and requires it empty; and refuses a limit whose seconds left,
less 365, are not above the workload's timed sections, three of durations.steady_s and two of
durations.saturation_s. A signal recorded during the admission refuses the run there.
The 365 seconds are 120 for each step's supervisor beside its limit (its probe, launch, stop
grace and reap), 60 for the judge, 55 for one stop of a child by the command and 10 for the
record and the lines.
Behind its admission the command makes the state directory its working directory and creates
there, each exclusively at mode 0400, cell-workload and, for a candidate, cell-targets: the
bytes it admitted, read back and hashed there. Both steps read those copies. It starts
measure-judge fio-run under lane-supervise --drain from the sealed copy of the tools binary,
with the seconds left less 365 as its limit, the names ./cell-workload, ./cell-job,
./cell-samples and ./cell-receipt, and the null device as standard input. fio-run writes
cell-job, the job file, and cell-samples, fio's JSON output, and publishes cell-receipt; a
stopped fio-run can leave cell-receipt.part. fio's own output goes to standard error. The
command then starts measure-judge fio the same way over the copies, cell-samples and
cell-receipt for at most 60 seconds and keeps its standard output, at most 65,536 bytes. A
process that holds that output open 2 seconds behind the judge's exit refuses the run.
A step's exit 124 is its limit; 125 to 127 and 128 plus a signal's number can be the
supervisor's own.
The command holds each child it started to a bound of its own on the limit. At that bound, and
when it records a signal, it sends the child SIGTERM through the process descriptor it opened
at the child's start, waits up to 45 seconds, sends SIGKILL through the same descriptor to a
child that still runs, and waits up to 10 seconds. lane-supervise stops its step at SIGTERM:
SIGTERM to the step's process group, up to 30 seconds, SIGKILL. The command signals those two
children alone. A process it did not start, such as one fio left outside the step's process
group, gets no signal from it and is the caller's to count. SIGKILL to the command leaves its
child to the child's own limit. A supervisor that ends behind the command's SIGKILL ends ahead
of its own stop: its step's process group then got no signal and may run on.
Behind the judge the command requires the judge's lines to be MEASURE lines in the judge's
form for the workload's kind, one for each raw target the run takes and no other: the seven
raw targets, or for a candidate those the targets file names. It reads cell-samples (at most
16 MiB) and cell-receipt (at most 1 MiB), each opened once through the held directory with no
link followed, and requires a receipt of form 1 with exactly that form's members, status 0,
the SHA-256 of the samples, of the workload read and of the fio-job text it derives, and
KESTRIKE_CELL_DEVICE as its device. It requires both copies to hold their admitted bytes,
cell-job to hold the fio-job text the workload derives, as read at that moment, no signal
recorded and the limit's last 10 seconds unreached.
It then publishes cell-record: one line of JSON and a line feed of at most 65,536 bytes,
created as cell-record.tmp at mode 0600, synced, and renamed to cell-record where no entry
stands there, with the directory synced behind the rename. The record holds form (1), run,
kind (the workload's), class, commit, tools_sha256 (of the sealed copy that ran),
workload_sha256, targets_sha256 (null without a targets file), samples_sha256 (the SHA-256 of
cell-samples), the receipt's job_sha256, arguments, device, output_sha256 and status,
fio_version (the samples' fio version), measures (the count of the judge's lines) and exit.
A run refused behind its admission publishes the record with exit 1 and measures 0. Its
samples_sha256 and fio_version are those of a cell-samples that reads, its five receipt
members those of a cell-receipt that binds those samples, and each other one is null.
Where the directory sync or the check behind the rename fails, the command moves the record it
installed to cell-record.withdrawn, removes it there where it is the file it wrote, says so,
and exits 1. Where that removal or its sync fails in turn, it says that cell-record may stand.
Behind a record of exit 0 the command writes the judge's MEASURE lines to standard output, as
the judge printed them, and waits for a standard output that takes no byte until the limit.
A signal recorded behind the record and ahead of the last line ends that wait: the command
exits 1 and cell-record states exit 0.
The command sets no timer on a write to standard error or on a write, a sync or a rename in
the state directory: the limit holds while those calls return.
Exit 0 once the lines are written whole inside the limit. Exit 1 for a refusal, with standard
output empty, and where the lines are not written whole inside the limit: standard output may
then hold part of them, and cell-record states exit 0. Exit 2 for a command line of another
form, a variable that is unset or of another form, or a target other than 64-bit Linux on
x86-64 or aarch64, with this text.
The command makes no cell-unstopped and no bind.lock.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Budget {
    pub(super) fio_s: u64,
    pub(super) fio: Duration,
    pub(super) judge: Duration,
    pub(super) close: Duration,
    pub(super) end: Duration,
}

struct Bounds {
    fio: Instant,
    judge: Instant,
    close: Instant,
    end: Instant,
}

struct Admitted {
    kind: String,
    workload: Vec<u8>,
    workload_sha256: String,
    job_sha256: String,
    targets: Option<(Vec<u8>, String)>,
    expected: Vec<&'static str>,
    image: Image,
    top: PathBuf,
    state: State,
    fio_s: u64,
    bounds: Bounds,
}

pub(super) fn timed_s(workload: &Workload) -> u64 {
    let steady = workload.steady_s().saturating_mul(3);
    steady.saturating_add(workload.saturation_s().saturating_mul(2))
}

pub(super) fn budget(limit_s: u64, spent: Duration, timed_s: u64) -> Result<Budget, String> {
    let end = Duration::from_secs(limit_s);
    let fio_s = end
        .saturating_sub(spent)
        .as_secs()
        .saturating_sub(RESERVE_S);
    if fio_s <= timed_s {
        return Err(format!(
            "KESTRIKE_CELL_LIMIT_S of {limit_s} leaves fio-run {fio_s} s, and the workload's \
             timed sections alone take {timed_s} s: fio-run gets the seconds left of the limit \
             less {RESERVE_S}"
        ));
    }
    let close = end.saturating_sub(Duration::from_secs(CLOSE_S));
    let judge = close.saturating_sub(Duration::from_secs(STOP_S));
    let fio = judge.saturating_sub(Duration::from_secs(JUDGE_S + OVERHEAD_S));
    Ok(Budget {
        fio_s,
        fio,
        judge,
        close,
        end,
    })
}

fn bounds(begun: Instant, budget: &Budget) -> Option<Bounds> {
    Some(Bounds {
        fio: begun.checked_add(budget.fio)?,
        judge: begun.checked_add(budget.judge)?,
        close: begun.checked_add(budget.close)?,
        end: begun.checked_add(budget.end)?,
    })
}

fn read(args: &[OsString]) -> Result<Inputs, String> {
    match args.is_empty() {
        true => Inputs::read(&|name| std::env::var_os(name)),
        false => Err("the command takes no argument".to_owned()),
    }
}

fn standing(inputs: &Inputs) -> Result<(), String> {
    let program = fs::metadata(inputs.fio())
        .map_err(|error| format!("KESTRIKE_CELL_FIO {:?}: {error}", inputs.fio()))?;
    if !program.is_file() || program.mode() & 0o111 == 0 {
        return Err(format!(
            "KESTRIKE_CELL_FIO {:?} is no executable regular file",
            inputs.fio()
        ));
    }
    let device = fs::metadata(inputs.device())
        .map_err(|error| format!("KESTRIKE_CELL_DEVICE {:?}: {error}", inputs.device()))?;
    match device.is_file() || device.file_type().is_block_device() {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_DEVICE {:?} names neither a block device nor a regular file",
            inputs.device()
        )),
    }
}

fn admitted(top: &Path, inputs: &Inputs, begun: Instant) -> Result<Admitted, String> {
    if inputs.limit_s() <= RESERVE_S {
        return Err(format!(
            "KESTRIKE_CELL_LIMIT_S of {} leaves fio no second: fio-run gets the seconds left of \
             it less {RESERVE_S}",
            inputs.limit_s()
        ));
    }
    crate::stream::catch_file_size_signal()
        .map_err(|error| format!("SIGXFSZ is not caught: {error}"))?;
    process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))?;
    process::refuse_ignored_sigchld()?;
    process::pidfd(std::process::id())
        .map_err(|error| format!("the kernel opens no process descriptor: {error}"))?;
    let named = |path: &str, reason: String| format!("{path:?}: {reason}");
    let path = inputs.workload();
    let workload =
        input::file(Path::new(path), FILE_MAX_BYTES).map_err(|reason| named(path, reason))?;
    let read = Workload::read(&workload).map_err(|refusal| named(path, refusal.to_string()))?;
    let job = fio::job_file(&read).map_err(|refusal| named(path, refusal.to_string()))?;
    let span = u128::from(read.volume_gib()) << 30;
    if u128::from(inputs.bytes()) != span {
        return Err(format!(
            "KESTRIKE_CELL_BYTES is {} and the span of {path:?}, sizes.volume_gib * 2^30, is \
             {span}: fio's prefill writes the whole span",
            inputs.bytes()
        ));
    }
    let image = Image::of(Path::new(inputs.tools()))?;
    standing(inputs)?;
    let (targets, expected) = match inputs.targets() {
        Some(path) => {
            let bytes = input::file(Path::new(path), FILE_MAX_BYTES)
                .map_err(|reason| named(path, reason))?;
            let targets = Targets::read(&bytes, read.kind())
                .map_err(|refusal| named(path, refusal.to_string()))?;
            let named = |name: &&str| targets.holds(&format!("{}.{name}", read.kind()));
            let expected = fio::MEASURES.into_iter().filter(named).collect();
            let digest = sha256::hex(&bytes);
            (Some((bytes, digest)), expected)
        }
        None => (None, fio::MEASURES.to_vec()),
    };
    let top = std::path::absolute(top)
        .map_err(|error| format!("the top {top:?} gives no absolute path: {error}"))?;
    let state = State::admitted(Path::new(inputs.state()))?;
    let budget = budget(inputs.limit_s(), begun.elapsed(), timed_s(&read))?;
    let bounds = bounds(begun, &budget)
        .ok_or("the monotonic clock cannot hold KESTRIKE_CELL_LIMIT_S from the command's start")?;
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived ahead of the run"));
    }
    Ok(Admitted {
        kind: read.kind().to_owned(),
        workload_sha256: read.sha256().to_owned(),
        job_sha256: sha256::hex(job.as_bytes()),
        workload,
        targets,
        expected,
        image,
        top,
        state,
        fio_s: budget.fio_s,
        bounds,
    })
}

impl Admitted {
    fn facts<'f>(&'f self, inputs: &'f Inputs) -> Facts<'f> {
        Facts {
            inputs,
            kind: &self.kind,
            tools_sha256: self.image.sha256(),
            workload_sha256: &self.workload_sha256,
            targets_sha256: self.targets.as_ref().map(|(_, digest)| digest.as_str()),
        }
    }

    fn collected(&self, inputs: &Inputs) -> (Collected, Result<(), String>) {
        let held = Held {
            workload_sha256: &self.workload_sha256,
            job_sha256: &self.job_sha256,
            device: inputs.device(),
        };
        let samples = self.state.read(SAMPLES, OUTPUT_MAX_BYTES);
        let receipt = self.state.read(RECEIPT, FILE_MAX_BYTES);
        Collected::of(
            samples.as_deref().map_err(String::clone),
            receipt.as_deref().map_err(String::clone),
            &held,
        )
    }

    fn copied(&self, name: &str, bytes: &[u8], digest: &str) -> Result<(), String> {
        match self.state.copy(name, bytes)? == digest {
            true => Ok(()),
            false => Err(format!(
                "{name} holds another digest than the file admitted"
            )),
        }
    }

    fn unchanged(&self, name: &str, digest: &str) -> Result<(), String> {
        match sha256::hex(&self.state.read(name, FILE_MAX_BYTES)?) == digest {
            true => Ok(()),
            false => Err(format!(
                "{name} holds other bytes behind the run than the run admitted"
            )),
        }
    }

    fn stepped(
        &self,
        name: &str,
        seconds: u64,
        bound: Instant,
        words: &[&OsStr],
        output: Output,
    ) -> Result<Vec<u8>, String> {
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!(
                "signal {signal} arrived ahead of the start of {name}"
            ));
        }
        if Instant::now() >= bound {
            return Err(format!(
                "{name} is not started: the bound the command holds it to has passed"
            ));
        }
        let started = children::started(&self.image, &self.top, name, seconds, words, output)?;
        match children::ended(started, bound, &INTERRUPT, &PATIENCE)? {
            (0, kept) => Ok(kept),
            (TIMED_OUT, _) => Err(format!("{name} passed its {seconds} s and was stopped")),
            (code, _) => Err(format!("{name} ended with exit {code}")),
        }
    }
}

fn measured(inputs: &Inputs, admitted: &Admitted) -> Result<(String, Vec<u8>), String> {
    admitted.state.enter()?;
    admitted.copied(WORKLOAD, &admitted.workload, &admitted.workload_sha256)?;
    if let Some((bytes, digest)) = &admitted.targets {
        admitted.copied(TARGETS, bytes, digest)?;
    }
    let at = |name: &str| format!("./{name}");
    let (workload, targets) = (at(WORKLOAD), at(TARGETS));
    let (job, samples, receipt) = (at(JOB), at(SAMPLES), at(RECEIPT));
    let run = [
        "fio-run",
        "--workload",
        &workload,
        "--device",
        inputs.device(),
        "--fio",
        inputs.fio(),
        "--job",
        &job,
        "--output",
        &samples,
        "--receipt",
        &receipt,
    ]
    .map(OsStr::new);
    let bounds = &admitted.bounds;
    admitted.stepped("fio-run", admitted.fio_s, bounds.fio, &run, Output::Passed)?;
    let mut judge = vec![
        "fio",
        "--workload",
        &workload,
        "--output",
        &samples,
        "--receipt",
        &receipt,
    ];
    if admitted.targets.is_some() {
        judge.extend(["--targets", &targets]);
    }
    let judge: Vec<&OsStr> = judge.into_iter().map(OsStr::new).collect();
    let lines = admitted.stepped("the judge", JUDGE_S, bounds.judge, &judge, Output::Kept)?;
    let measures = record::lines(&lines, &admitted.kind, &admitted.expected)?;
    admitted.unchanged(WORKLOAD, &admitted.workload_sha256)?;
    if let Some((_, digest)) = &admitted.targets {
        admitted.unchanged(TARGETS, digest)?;
    }
    admitted.unchanged(JOB, &admitted.job_sha256)?;
    let (collected, bound) = admitted.collected(inputs);
    bound?;
    let text = record::text(&admitted.facts(inputs), &collected, measures, 0)?;
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived ahead of the record"));
    }
    if Instant::now() >= bounds.close {
        return Err(format!(
            "the command reached the last {CLOSE_S} s of KESTRIKE_CELL_LIMIT_S ahead of its \
             record"
        ));
    }
    Ok((text, lines))
}

fn refusal(inputs: &Inputs, admitted: &Admitted) -> Result<String, String> {
    let facts = admitted.facts(inputs);
    let (collected, _) = admitted.collected(inputs);
    record::text(&facts, &collected, 0, 1)
        .or_else(|_| record::text(&facts, &Collected::default(), 0, 1))
}

fn writable(out: &File, end: Instant) -> io::Result<()> {
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "standard output takes no byte ahead of KESTRIKE_CELL_LIMIT_S",
            ));
        }
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                format!("signal {signal} arrived ahead of the last line"),
            ));
        }
        let wait = libc::c_int::try_from(left.as_millis())
            .unwrap_or(libc::c_int::MAX)
            .min(POLL_MS);
        let mut asked = libc::pollfd {
            fd: out.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `asked` is one `pollfd` that outlives the call, and the count passed is 1.
        match unsafe { libc::poll(&mut asked, 1, wait) } {
            0 => {}
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            -1 => return Err(io::Error::last_os_error()),
            _ => return Ok(()),
        }
    }
}

fn printed(lines: &[u8], end: Instant) -> io::Result<()> {
    let mut out = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    for chunk in lines.chunks(PIPE_BUF) {
        writable(&out, end)?;
        out.write_all(chunk)?;
    }
    match Instant::now() > end {
        true => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the last line was written behind KESTRIKE_CELL_LIMIT_S",
        )),
        false => Ok(()),
    }
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let begun = Instant::now();
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let inputs = match input::admit(os, arch, args, read) {
        Ok(inputs) => inputs,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let admitted = match admitted(top, &inputs, begun) {
        Ok(admitted) => admitted,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    let (text, lines) = match measured(&inputs, &admitted) {
        Ok((text, lines)) => (Ok(text), Some(lines)),
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            (refusal(&inputs, &admitted), None)
        }
    };
    let published = text.and_then(|text| admitted.state.publish(RECORD, text.as_bytes()));
    if let Err(reason) = published {
        let _ = writeln!(err, "{NAME}: {RECORD} is not published: {reason}");
        return 1;
    }
    let Some(lines) = lines else {
        return 1;
    };
    match printed(&lines, admitted.bounds.end) {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(
                err,
                "{NAME}: the lines are not written whole inside the limit: {error}; {RECORD} \
                 states exit 0"
            );
            1
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
