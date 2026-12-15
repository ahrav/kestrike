//! `RESERVE_S` allocates part of `KESTRIKE_CELL_LIMIT_S` to supervision and finalization:
//! `OVERHEAD_S` for each step's supervisor in addition to the step's time limit, `JUDGE_S` for
//! the judge, `STOP_S` for the tool to stop a child once, and `CLOSE_S` for the record and the
//! lines.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::NAME;
use super::children::{self, Output, Patience, Step};
use super::image::Image;
use super::inputs::Inputs;
use super::record::{self, Collected, Facts, Held, Outcome};
use super::state::{self, JOB, RECEIPT, RECORD, SAMPLES, State, TARGETS, WORKLOAD};
use crate::measure::fio;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::process::{self, INTERRUPT, Interrupt, POLL};
use crate::tools::lane_supervise::{GRACE, LAUNCH, PROBE, REAP, TIMED_OUT};

const FILE_MAX_BYTES: u64 = 1 << 20;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;

/// `lane-supervise` has `PROBE_S` seconds to probe state reads before launch.
const PROBE_S: u64 = 2 * PROBE.as_secs();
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
const SAID: Duration = Duration::from_secs(1);
const SETTLE: Duration = REAP;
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
  KESTRIKE_CELL_STATE     the state directory, an absolute path that ends in the name of a
                          directory of the command's user with mode 0700 and no entry, with
                          no slash, . or .. behind that name. It stays at that path until
                          the command exits
  KESTRIKE_CELL_LIMIT_S   seconds of CLOCK_MONOTONIC the command may take, in decimal digits,
                          1 to 604800 and above 365 plus the workload's timed sections
  KESTRIKE_CELL_WORKLOAD  the workload file, an absolute path whose last name is no symbolic
                          link, of at most 1 MiB
  KESTRIKE_CELL_FIO       the fio program, an absolute path: an executable regular file. The
                          judge takes the output of fio 3.32 alone, and reads the release from
                          the output, behind fio's writes
  KESTRIKE_CELL_TOOLS     the kestrike-tools binary whose measure-judge runs, an absolute path:
                          an executable regular file of at most 1 GiB that the command's
                          user may execute and that starts as an ELF program
  KESTRIKE_CELL_TARGETS   the targets file, an absolute path whose last name is no symbolic
                          link, of at most 1 MiB, with the class candidate and no other
The two numbers take leading zeros.
Admission, in order; each refusal of it writes no file and exits 1. The command refuses a
KESTRIKE_CELL_LIMIT_S of 365 or less; catches SIGXFSZ, so that a write past a file size limit
is an error of that write; records SIGINT, SIGTERM and SIGHUP from here on, SIGINT and SIGHUP
each unless it is ignored at the command's start: such a signal stays ignored for the command
and its children, is not recorded and stops no child; refuses a SIGCHLD that is ignored or set
with SA_NOCLDWAIT, a SIGTERM that is ignored, which a supervisor would inherit and so take no
stop from the command, and a kernel that opens no process descriptor; makes itself a child
subreaper (PR_SET_CHILD_SUBREAPER), so that a process of the run whose parent exits becomes a
child of the command, reaps each child it holds at its start that has ended and refuses a start
at which one still runs; reads and fits the workload file; refuses a KESTRIKE_CELL_BYTES other
than the span; refuses a limit whose seconds left, less 365, are not above the workload's timed
sections, three of durations.steady_s and two of durations.saturation_s; requires the fio
program and the device to stand; reads the targets file where one is given; opens the state
directory with no link followed at its last name, takes an exclusive lock on it, which a second
run meets as a refusal, and requires it empty; looks up and then opens KESTRIKE_CELL_TOOLS once
as a regular file, asks the kernel whether the command's user may execute the opened file
(faccessat2 with X_OK on that descriptor), copies it into a sealed memory file and takes the
SHA-256 of that copy; and holds the limit to the timed sections once more with the seconds then
left. A signal recorded during the admission refuses the run there.
The 365 seconds are 120 for each step's supervisor beside its limit (its probe, launch, stop
grace and reap), 60 for the judge, 55 for one stop of a child by the command and 10 for the
record, the lines and the command's last diagnostic.
Behind its admission the command creates in the state directory, each exclusively at mode 0400,
cell-workload and, for a candidate, cell-targets: the bytes it admitted, read back and hashed
there. A copy that fails behind its creation is removed again where it is the file the command
made. Both steps read those copies. The command's own working directory stays as it was: it
gives each step's supervisor the state directory as that child's working directory, under the
name of the descriptor it holds (/proc/self/fd/<n>), which the kernel resolves at the child's
start and no word of a step holds. It starts measure-judge fio-run under lane-supervise --drain
from the sealed copy of the tools binary, with the seconds left at that start less 365 as its
limit, the names ./cell-workload, ./cell-job, ./cell-samples and ./cell-receipt, and the null
device as standard input. It refuses that start where those seconds are not above the
workload's timed sections. fio-run writes cell-job, the job file, and cell-samples, fio's JSON
output, and publishes cell-receipt; a stopped fio-run can leave cell-receipt.part. fio's own
output goes to standard error. The command then starts measure-judge fio the same way over the
copies, cell-samples and cell-receipt for at most 60 seconds, and fewer where fewer are left to
its bound, and keeps its standard output, at most 65,536 bytes. A process that holds that
output open 2 seconds behind the judge's exit refuses the run. No step starts behind a recorded
signal.
A step's exit 124 is its limit; 125 to 127 and 128 plus a signal's number can be the
supervisor's own.
The command holds each child it started to a bound of its own on the limit. At that bound, and
when it records a signal, it sends the child SIGTERM through the process descriptor it opened
at the child's start, waits up to 45 seconds, sends SIGKILL through the same descriptor to a
child that still runs, and waits up to 10 seconds. lane-supervise stops its step at SIGTERM:
SIGTERM to the step's process group, up to 30 seconds, SIGKILL. The command signals those two
children alone. Where the process descriptor of a child does not open at its start, the command
stops that child by the process id its start returned, with SIGTERM, SIGKILL and the same
waits, reaps it and refuses the run. SIGKILL to the command leaves its child to the child's own
limit. A supervisor that ends behind the command's SIGKILL ends ahead of its own stop: its
step's process group then got no signal and may run on.
Behind its steps, whatever their outcome, the command waits for every child it has: a
supervisor it could not stop, and each process of the run that the kernel handed to it, such as
one fio left outside the step's process group. It reaps each as it ends and sends none a
signal, for it holds no descriptor of theirs. The wait ends once waitpid for any child reads
ECHILD, and at the latest at the limit's last 10 seconds or 10 seconds behind the command's
first reading there of a recorded signal. A process that still runs at that end refuses the
run: the diagnostic names the count the command reaped and says that a process of the run
outlived the bound, the record states exit 1 and the command exits 1. So an exit 0 means that
no process of the run lives. The kernel hands the command a process whose parent has exited; a
process the run started through another service, such as a service manager, is outside that
wait.
Behind that wait the command requires the judge's lines to be MEASURE lines in the judge's form
for the workload's kind, one for each raw target the run takes and no other: the seven raw
targets, or for a candidate those the targets file names. It reads cell-samples (at most 16
MiB) and cell-receipt (at most 1 MiB): it opens each through the held directory as a path
(O_PATH) with no link followed, requires a regular file through that descriptor and opens that
file through it for the read. It requires a receipt of form 1 with exactly that form's members,
status 0, the SHA-256 of the samples, of the workload read and of the fio-job text it derives,
KESTRIKE_CELL_DEVICE as its device, and as its arguments the six words of fio's command for
this run: the fio program, the device's word, the span, the JSON format, ./cell-samples and
./cell-job. Samples that state a global file name state the device's word. It syncs each file
it reads there. It requires both copies to hold their admitted bytes, cell-job to hold the
fio-job text the workload derives, as read at that moment, no signal recorded and the limit's
last 10 seconds unreached.
It then publishes cell-record: one line of JSON and a line feed of at most 65,536 bytes,
created as cell-record.tmp at mode 0600, synced, and renamed to cell-record where no entry
stands there, with the directory synced behind the rename. The record holds form (1), run, kind
(the workload's), class, commit, tools_sha256 (of the sealed copy that ran), workload_sha256,
targets_sha256 (null without a targets file), samples_sha256 (the SHA-256 of cell-samples), the
receipt's job_sha256, arguments, device, output_sha256 and status, fio_version (the samples'
fio version), measures (the count of the judge's lines) and exit.
A run refused behind its admission publishes the record with exit 1 and measures 0. Its
samples_sha256 and fio_version are those of a cell-samples that reads, its five receipt members
those of a cell-receipt that binds those samples, and each other one is null. Where those
members put the record above 65,536 bytes, fio_version is null, and then the five receipt
members as well.
Where the directory sync or the check behind the rename fails, the command moves the record it
installed to cell-record.withdrawn, removes it there where it is the file it wrote, says so,
and exits 1. Where that removal or its sync fails in turn, it says that cell-record may stand.
Behind a record of exit 0 the command writes the judge's MEASURE lines to standard output, as
the judge printed them, and waits for a standard output that takes no byte until the limit's
last second. A signal recorded behind the record refuses the lines where the command reads it
ahead of that write, during that wait or once the write has returned: the command exits 1 and
cell-record states exit 0.
The command makes each write to standard error, the two copies, the reads of the run's files,
the record's publication and the write of the lines on a thread of its own and waits for that
thread to a bound: 1 second for a diagnostic, which the command goes on without; the bound of
fio-run for the copies; the limit's last 10 seconds for the reads behind the wait; and the
limit's last second for a refused run's reads, for the publication and for the lines. A call
that has not returned at its bound stays behind on its thread and ends with the command. The
run is then refused, a refused run whose reads stay behind states each member they would give
as null, and a publication left behind can still install cell-record, as its diagnostic says.
Exit 0 once the lines are written whole ahead of the limit's last second with no signal
recorded and no process of the run alive. Exit 1 for a refusal, with standard output empty,
and where the lines are not written whole inside the limit or a signal is recorded by the
write's return: standard output may then hold none of the lines, part of them or all of them,
and cell-record states exit 0. Exit 2 for a command line of another form or a variable that is
unset or of another form, with this text, and on a target other than 64-bit Linux on x86-64 or
aarch64, where the command is not built, with one line.
The command makes no cell-unstopped and no bind.lock.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Budget {
    pub(super) fio_s: u64,
    pub(super) fio: Duration,
    pub(super) judge: Duration,
    pub(super) close: Duration,
    pub(super) last: Duration,
    pub(super) end: Duration,
}

struct Bounds {
    fio: Instant,
    judge: Instant,
    close: Instant,
    last: Instant,
    end: Instant,
}

struct Admitted {
    kind: String,
    read: Workload,
    workload: Vec<u8>,
    workload_sha256: String,
    job_sha256: String,
    targets: Option<(Vec<u8>, String)>,
    expected: Vec<&'static str>,
    image: Image,
    top: PathBuf,
    state: State,
    timed_s: u64,
    bounds: Bounds,
}

type Closed = (String, Collected);
type Unclosed = (String, Option<Box<Collected>>);

#[derive(Debug)]
enum Unfinished {
    Unstarted(io::Error),
    Late,
    Stopped,
    Lost,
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
        last: end.saturating_sub(SAID),
        end,
    })
}

fn bounds(begun: Instant, budget: &Budget) -> Option<Bounds> {
    Some(Bounds {
        fio: begun.checked_add(budget.fio)?,
        judge: begun.checked_add(budget.judge)?,
        close: begun.checked_add(budget.close)?,
        last: begun.checked_add(budget.last)?,
        end: begun.checked_add(budget.end)?,
    })
}

/// `left` is the time remaining until the supervisor's deadline.
pub(super) fn allowed(left: Duration, cap: u64) -> u64 {
    left.as_secs().saturating_sub(OVERHEAD_S).min(cap)
}

fn within<T: Send + 'static>(
    cutoff: Instant,
    stop: &dyn Fn() -> bool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Unfinished> {
    let worker = thread::Builder::new()
        .spawn(work)
        .map_err(Unfinished::Unstarted)?;
    let left = cutoff.saturating_duration_since(Instant::now());
    let finished = || Ok(worker.is_finished().then_some(()));
    match process::polled(left, POLL, stop, finished) {
        Ok(Some(())) => worker.join().map_err(|_| Unfinished::Lost),
        Ok(None) if stop() => Err(Unfinished::Stopped),
        Ok(None) => Err(Unfinished::Late),
        Err(error) => Err(Unfinished::Unstarted(error)),
    }
}

fn unfinished(what: &str, cause: Unfinished) -> String {
    match cause {
        Unfinished::Unstarted(error) => format!("{what}: no thread runs it: {error}"),
        Unfinished::Late => format!(
            "{what} did not return by the bound the command holds it to, and the command left \
             the call running"
        ),
        Unfinished::Stopped => format!("{what} did not return ahead of a recorded signal"),
        Unfinished::Lost => format!("{what}: its thread ended with no answer"),
    }
}

fn written(out: &mut File, bytes: &[u8]) -> io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        match out.write(rest) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => rest = rest.get(count..).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let mut asked = libc::pollfd {
                    fd: out.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: `asked` is one `pollfd` that outlives the call, and the count passed
                // is 1.
                unsafe { libc::poll(&mut asked, 1, POLL_MS) };
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn said_to(err: io::Result<OwnedFd>, line: String, end: Option<Instant>) {
    let now = Instant::now();
    let cutoff = now.checked_add(SAID).unwrap_or(now);
    let cutoff = end.map_or(cutoff, |end| end.min(cutoff));
    if let Ok(owned) = err {
        let mut err = File::from(owned);
        let _ = within(cutoff, &|| false, move || {
            written(&mut err, line.as_bytes())
        });
    }
}

fn said(line: String, end: Option<Instant>) {
    said_to(io::stderr().as_fd().try_clone_to_owned(), line, end);
}

fn printed(
    out: io::Result<OwnedFd>,
    lines: Vec<u8>,
    last: Instant,
    interrupt: &Interrupt,
) -> Result<(), String> {
    let mut out = File::from(out.map_err(|error| error.to_string())?);
    unsignalled(last, interrupt, move || written(&mut out, &lines))
}

fn unsignalled(
    last: Instant,
    interrupt: &Interrupt,
    write: impl FnOnce() -> io::Result<()> + Send + 'static,
) -> Result<(), String> {
    let arrived = || Some(format!("signal {} arrived", interrupt.recorded()?));
    if let Some(reason) = arrived() {
        return Err(reason);
    }
    let stop = || interrupt.recorded().is_some();
    let written = within(last, &stop, write);
    if let Some(reason) = arrived() {
        return Err(reason);
    }
    match written {
        Ok(Ok(())) if Instant::now() > last => Err(format!(
            "the last line was written in the last {} s of KESTRIKE_CELL_LIMIT_S",
            SAID.as_secs()
        )),
        Ok(written) => written.map_err(|error| error.to_string()),
        Err(Unfinished::Late) => Err(format!(
            "standard output takes no byte ahead of the last {} s of KESTRIKE_CELL_LIMIT_S",
            SAID.as_secs()
        )),
        Err(cause) => Err(unfinished("the write of the lines", cause)),
    }
}

fn at(name: &str) -> String {
    format!("./{name}")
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
    let ignored = children::ignored(libc::SIGTERM)
        .map_err(|error| format!("SIGTERM's disposition cannot be read: {error}"))?;
    if ignored {
        return Err(
            "SIGTERM is ignored at the command's start, so a supervisor would take no stop \
             from the command"
                .to_owned(),
        );
    }
    process::pidfd(std::process::id())
        .map_err(|error| format!("the kernel opens no process descriptor: {error}"))?;
    children::adopting()
        .map_err(|error| format!("the command is made no child subreaper: {error}"))?;
    let childless = children::childless()
        .map_err(|error| format!("the command's children cannot be read: {error}"))?;
    if !childless {
        return Err(
            "the command holds a child that runs at its start: it waits for every child of \
             its own, so it starts with none"
                .to_owned(),
        );
    }
    let named = |path: &str, reason: String| format!("{path:?}: {reason}");
    let path = inputs.workload();
    let workload =
        state::file(Path::new(path), FILE_MAX_BYTES).map_err(|reason| named(path, reason))?;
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
    let timed = timed_s(&read);
    budget(inputs.limit_s(), begun.elapsed(), timed)?;
    standing(inputs)?;
    let (targets, expected) = match inputs.targets() {
        Some(path) => {
            let bytes = state::file(Path::new(path), FILE_MAX_BYTES)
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
    let image = Image::of(Path::new(inputs.tools()))?;
    let budget = budget(inputs.limit_s(), begun.elapsed(), timed)?;
    let bounds = bounds(begun, &budget)
        .ok_or("the monotonic clock cannot hold KESTRIKE_CELL_LIMIT_S from the command's start")?;
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived ahead of the run"));
    }
    Ok(Admitted {
        kind: read.kind().to_owned(),
        workload_sha256: read.sha256().to_owned(),
        job_sha256: sha256::hex(job.as_bytes()),
        timed_s: timed,
        read,
        workload,
        targets,
        expected,
        image,
        top,
        state,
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
        let (output, job) = (at(SAMPLES), at(JOB));
        let held = Held {
            workload: &self.read,
            job_sha256: &self.job_sha256,
            device: inputs.device(),
            fio: inputs.fio(),
            output: &output,
            job: &job,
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

    fn copies(&self) -> Result<(), String> {
        self.copied(WORKLOAD, &self.workload, &self.workload_sha256)?;
        match &self.targets {
            Some((bytes, digest)) => self.copied(TARGETS, bytes, digest),
            None => Ok(()),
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

    fn kept(&self, lines: &[u8]) -> Result<usize, String> {
        let measures = record::lines(lines, &self.kind, &self.expected)?;
        self.unchanged(WORKLOAD, &self.workload_sha256)?;
        if let Some((_, digest)) = &self.targets {
            self.unchanged(TARGETS, digest)?;
        }
        self.unchanged(JOB, &self.job_sha256)?;
        Ok(measures)
    }

    fn closing(&self, inputs: &Inputs, lines: &[u8]) -> Result<Closed, Unclosed> {
        let measures = self.kept(lines).map_err(|reason| (reason, None))?;
        let (collected, bound) = self.collected(inputs);
        let text = bound.and_then(|()| {
            record::text(&self.facts(inputs), &collected, Outcome::Judged(measures))
        });
        match text {
            Ok(text) => Ok((text, collected)),
            Err(reason) => Err((reason, Some(Box::new(collected)))),
        }
    }

    fn refusal(&self, inputs: &Inputs) -> Result<String, String> {
        let (collected, _) = self.collected(inputs);
        record::refusal(&self.facts(inputs), &collected)
    }

    fn stepped(
        &self,
        name: &str,
        (cap, floor): (u64, u64),
        bound: Instant,
        words: &[&OsStr],
        output: Output,
    ) -> Result<Vec<u8>, String> {
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!(
                "signal {signal} arrived ahead of the start of {name}"
            ));
        }
        let seconds = allowed(bound.saturating_duration_since(Instant::now()), cap);
        if seconds == 0 {
            return Err(format!(
                "{name} is not started: no second of the limit is left for it at its start"
            ));
        }
        if seconds <= floor {
            return Err(format!(
                "{name} is not started: {seconds} s of the limit are left for it at its start, \
                 and the workload's timed sections alone take {floor} s"
            ));
        }
        let step = Step {
            name,
            seconds,
            words,
            output,
        };
        let home = self.state.home();
        let started = children::started(&self.image, &self.top, &home, &step, &PATIENCE)?;
        match children::ended(started, bound, &INTERRUPT, &PATIENCE)? {
            (0, kept) => Ok(kept),
            (TIMED_OUT, _) => Err(format!("{name} passed its {seconds} s and was stopped")),
            (code, _) => Err(format!("{name} ended with exit {code}")),
        }
    }
}

struct Run {
    inputs: Arc<Inputs>,
    admitted: Arc<Admitted>,
}

impl Run {
    fn say(&self, reason: &str) {
        said(
            format!("{NAME}: {reason}\n"),
            Some(self.admitted.bounds.end),
        );
    }

    fn held<T: Send + 'static>(
        &self,
        what: &str,
        cutoff: Instant,
        work: impl FnOnce(&Admitted, &Inputs) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (admitted, inputs) = (Arc::clone(&self.admitted), Arc::clone(&self.inputs));
        within(cutoff, &|| false, move || work(&admitted, &inputs))
            .map_err(|cause| unfinished(what, cause))?
    }

    fn stepped(&self) -> Result<Vec<u8>, String> {
        let (admitted, inputs) = (&self.admitted, &self.inputs);
        let bounds = &admitted.bounds;
        let copies = "the write of the admitted copies";
        self.held(copies, bounds.fio, |admitted, _| admitted.copies())?;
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
        let fio = (u64::MAX, admitted.timed_s);
        admitted.stepped("fio-run", fio, bounds.fio, &run, Output::Passed)?;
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
        admitted.stepped(
            "the judge",
            (JUDGE_S, 0),
            bounds.judge,
            &judge,
            Output::Kept,
        )
    }

    fn closed(&self, lines: &[u8]) -> Result<String, Option<Box<Collected>>> {
        let bounds = &self.admitted.bounds;
        let failed = |reason: String, collected: Option<Box<Collected>>| {
            self.say(&reason);
            collected
        };
        let late = || {
            format!(
                "the command reached the last {CLOSE_S} s of KESTRIKE_CELL_LIMIT_S ahead of its \
                 record"
            )
        };
        if Instant::now() >= bounds.close {
            return Err(failed(late(), None));
        }
        let kept = lines.to_vec();
        let read = "the read of the run's files";
        let closing = self.held(read, bounds.close, move |admitted, inputs| {
            Ok(admitted.closing(inputs, &kept))
        });
        let (text, collected) = match closing {
            Ok(Ok(closed)) => closed,
            Ok(Err((reason, collected))) => return Err(failed(reason, collected)),
            Err(reason) => return Err(failed(reason, None)),
        };
        if let Some(signal) = INTERRUPT.recorded() {
            let reason = format!("signal {signal} arrived ahead of the record");
            return Err(failed(reason, Some(Box::new(collected))));
        }
        match Instant::now() >= bounds.close {
            true => Err(failed(late(), Some(Box::new(collected)))),
            false => Ok(text),
        }
    }

    fn refusal(&self, collected: Option<Box<Collected>>) -> Result<String, String> {
        let facts = self.admitted.facts(&self.inputs);
        if let Some(collected) = collected {
            return record::refusal(&facts, &collected);
        }
        let read = "the read of the refused run's files";
        let collected = self.held(read, self.admitted.bounds.last, |admitted, inputs| {
            admitted.refusal(inputs)
        });
        collected.or_else(|reason| {
            self.say(&reason);
            record::refusal(&facts, &Collected::default())
        })
    }

    fn published(&self, text: String) -> Result<(), String> {
        let admitted = Arc::clone(&self.admitted);
        let publish = move || admitted.state.publish(RECORD, text.as_bytes());
        match within(self.admitted.bounds.last, &|| false, publish) {
            Ok(published) => published,
            Err(Unfinished::Unstarted(error)) => Err(format!("no thread writes it: {error}")),
            Err(cause) => Err(format!(
                "{}, so {RECORD} may stand",
                unfinished("its publication", cause)
            )),
        }
    }

    fn printed(&self, lines: Vec<u8>) -> Result<(), String> {
        let out = io::stdout().as_fd().try_clone_to_owned();
        printed(out, lines, self.admitted.bounds.last, &INTERRUPT)
    }

    fn finished(&self) -> u8 {
        let bounds = &self.admitted.bounds;
        let lines = self.stepped().map_err(|reason| self.say(&reason));
        let alone = match children::alone(bounds.close, &INTERRUPT, SETTLE) {
            Ok(0) => true,
            Ok(count) => {
                self.say(&format!(
                    "the command waited for the processes the run left behind its steps, \
                     {count} in number, and none of them runs"
                ));
                true
            }
            Err(reason) => {
                self.say(&reason);
                false
            }
        };
        let judged = match lines {
            Ok(lines) if alone => self.closed(&lines).map(|text| (text, lines)),
            _ => Err(None),
        };
        let (text, lines) = match judged {
            Ok((text, lines)) => (Ok(text), Some(lines)),
            Err(collected) => (self.refusal(collected), None),
        };
        if let Err(reason) = text.and_then(|text| self.published(text)) {
            self.say(&format!("{RECORD} is not published: {reason}"));
            return 1;
        }
        let Some(lines) = lines else {
            return 1;
        };
        match self.printed(lines) {
            Ok(()) => 0,
            Err(reason) => {
                self.say(&format!(
                    "the lines are not written whole inside the limit with no signal recorded: \
                     {reason}; {RECORD} states exit 0"
                ));
                1
            }
        }
    }
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let begun = Instant::now();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let inputs = match input::admit(os, arch, args, read) {
        Ok(inputs) => Arc::new(inputs),
        Err(reason) => {
            said(format!("{NAME}: {reason}\n{USAGE}\n"), None);
            return 2;
        }
    };
    match admitted(top, &inputs, begun) {
        Ok(admitted) => {
            let admitted = Arc::new(admitted);
            Run { inputs, admitted }.finished()
        }
        Err(reason) => {
            said(format!("{NAME}: {reason}\n"), None);
            1
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
