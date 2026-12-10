//! The five phases of a measured run (load, steady, saturation, restart, refill) through the one timed loop. A run is four stretches over a bench's rig with a session draw directly behind each zeroing, so every open takes a session that the store has recorded since the device was last zeroed.

use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::num::NonZeroUsize;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use super::ops::{Drained, Local, STAGED_LIMIT, overstaged};
use super::owner::{
    Attach, CellRig, Cut, EVENTS, OpenRecord, Shape, Storages, Tenure, clean_stop, idle, open,
    stop, zero,
};
use super::samples::{Samples, unwritten};
use super::tape::Tape;
use super::timed::{Bounds, Ends, Mode, Row, forward, run};
use super::tools::{POLL, readable, threaded};

const SECOND_US: u64 = 1_000_000;

fn compared(tape: &Tape, plan: &Plan, key: u64) -> Option<u64> {
    let row = tape.load().get(usize::try_from(key).ok()?)?;
    let class = plan.shape.classes.get(row.request.class)?;
    u64::try_from(class.staged()).ok()
}

/// `PHASES` lists the phases in execution order.
pub(crate) const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) shape: Shape,
    pub(crate) run: String,
    pub(crate) population: u64,
    pub(crate) rate: u64,
    pub(crate) steady_s: u64,
    pub(crate) saturation_s: u64,
    pub(crate) restart_span_s: u64,
    pub(crate) refill_cap_s: u64,
    pub(crate) limit_us: u64,
    pub(crate) samples_limit: u64,
}

/// A `cut` of `None` means no step ended the run early; a row in `samples` can still read `refused` or `error`.
pub(crate) struct Ran {
    pub(crate) samples: Samples,
    pub(crate) opens: Vec<OpenRecord>,
    /// `drained` records counts of gets reported from the draining state for each phase whose timed loop ran, in execution order.
    pub(crate) drained: Vec<(&'static str, Drained)>,
    pub(crate) cut: Option<Cut>,
}

impl Ran {
    pub(crate) fn drained_in(&self, phase: &str) -> Drained {
        let ran = self.drained.iter().find(|(name, _)| *name == phase);
        ran.map_or(Drained::default(), |&(_, drained)| drained)
    }

    pub(crate) fn drained_hit(&self) -> Option<Cut> {
        let cut = |&(phase, drained): &(&str, Drained)| hits_reported_at_done(phase, drained).err();
        self.drained.iter().find_map(cut)
    }
}

#[derive(Clone, Copy)]
struct Span {
    phase: &'static str,
    cap_us: Option<u64>,
    filling: bool,
}

impl Span {
    fn of(phase: &'static str) -> Self {
        Self {
            phase,
            cap_us: None,
            filling: false,
        }
    }
}

/// The opens that take a session of the draw behind the first zeroing: the load's and the restart's.
pub(crate) const SERVE_OPENS: usize = 2;
/// The opens that take a session of the draw behind the second zeroing: the refill's.
pub(crate) const REFILL_OPENS: usize = 1;

/// A part of the run that one rig carries from its first step to its last: a zeroing, the tenures from the load's open to the restart's stop, or the refill's tenure. No session is drawn inside a stretch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stretch {
    Zero,
    Serve,
    Refill,
}

/// A bench carries a run's stretches over its device and draws the sessions of its opens between them. An open takes its sessions from the last draw through [`CellRig::authority`].
pub(crate) trait Bench<'a> {
    /// The runner uses the admitted directory for zeroing, opens, and owner-file operations. A store-backed bench rejects `dir` if it resolves to a different directory and returns the session store's state directory on success.
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    /// Runs `stretch` of `run` over a rig of this bench through [`Runner::stretch`].
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    /// Draws the sessions that the next `opens` opens can take, in place of any session left of an earlier draw. The phases call it directly behind a zeroing that ran to its end, with no driver of the bench standing.
    fn draw(&mut self, opens: usize) -> Result<(), Cut>;
}

/// What a run holds across its stretches: the clock, the samples and the open records.
pub(crate) struct Runner<'r, C: FnMut() -> Option<u64>> {
    dir: PathBuf,
    plan: &'r Plan,
    tape: &'r Tape,
    slots: NonZeroUsize,
    clock: C,
    samples: Samples,
    opens: Vec<OpenRecord>,
    step: Option<&'r mut Step>,
    drained: Vec<(&'static str, Drained)>,
}

fn reading(clock: &mut (impl FnMut() -> Option<u64> + ?Sized), limit_us: u64) -> Result<u64, Cut> {
    match clock() {
        None => Err(Cut::new("clock")),
        Some(at) if at >= limit_us => Err(Cut::new("limit")),
        Some(at) => Ok(at),
    }
}

/// The unit announces each phase by writing a [`WORDS`] entry and a line feed to `ready`. The starter writes the same line to `go` to release the unit. Two workers of the `Step` own the pipe ends and make all pipe I/O, the writer's `ready` and the reader's `go`: a peer stalled during a copy can hold a pipe's lock in the kernel and block even `O_NONBLOCK` reads and writes of that pipe, and it then holds the one worker of that pipe. Each read of `go` asks for the bytes the kernel counts in the pipe, so a packet of a packet-mode pipe arrives whole, behind stream bytes too.
///
/// The writer takes each wait's line from a two-slot queue, writes it and tells the reader whether the write succeeded. The reader takes a wait's line and then its looks from a two-slot queue; a look first waits for the outcome of its wait's write, which a failed write turns into `None`, and then sends one read result with a send that does not block. Before each request and each pipe call, a worker checks `ended` and starts no further pipe call once drop has begun. On exit, a worker closes its pipe end before it closes its channel to the owner.
///
/// Requesting a look sets `owed`; receiving its reply clears `owed`. After a timeout, each later turn waits up to `POLL` for the same reply.
///
/// Drop sets `ended`, queues `End` to each worker whose queue has room, and returns when both workers have closed their channels or after one [`WATCH`] in total. A worker that a stalled peer holds in the kernel keeps its own pipe end past the drop, and the other worker closes its end inside that bound.
pub(crate) struct Step {
    says: SyncSender<Say>,
    asks: SyncSender<Ask>,
    looks: Receiver<Option<usize>>,
    quiet: Receiver<()>,
    owed: bool,
    wait: u64,
    ended: Arc<AtomicBool>,
}

enum Say {
    Line(u64, Vec<u8>),
    End,
}

enum Ask {
    Line(u64, Vec<u8>),
    Look(usize),
    End,
}

/// The turn that requests a look waits up to `WATCH` for its reply. After a timeout, later turns wait up to `POLL` each for the same reply. [`released`] further caps each wait at the greater of [`FLOOR`] and the time remaining until the limit.
const WATCH: Duration = Duration::from_secs(1);

/// When less than `FLOOR` remains before the limit, [`released`] caps the reply timeout at `FLOOR`. That timeout can extend past the limit and covers the `POLL` interval of an empty-pipe look.
const FLOOR: Duration = Duration::from_millis(20);

/// The most bytes one read of `go` takes. A `go` that holds more ends the wait with `step`: the starter writes one word of at most 11 bytes for each phase.
pub(crate) const GO_BYTES: usize = 1 << 16;

/// `pending` returns the kernel's count of the bytes `go` holds.
fn pending(go: &PipeReader) -> io::Result<usize> {
    let mut held: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` through its pointer, `held` is one, and `go` holds its descriptor open across the call.
    if unsafe { libc::ioctl(go.as_raw_fd(), libc::FIONREAD, &raw mut held) } != 0 {
        return Err(io::Error::last_os_error());
    }
    usize::try_from(held).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// `hung_up` reports a `go` whose every writer has closed and that holds no byte.
fn hung_up(go: &PipeReader) -> io::Result<bool> {
    let mut polled = libc::pollfd {
        fd: go.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `polled` is one valid, writable `pollfd` for the call, and `go` holds its descriptor open across it.
    if unsafe { libc::poll(&mut polled, 1, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(polled.revents & libc::POLLHUP != 0 && polled.revents & libc::POLLIN == 0)
}

pub(crate) const WORDS: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

/// The half of the gate that owns `ready`. `say` writes a wait's line and returns whether the whole line was written.
pub(crate) trait Mouth: Send + 'static {
    fn say(&mut self, line: &[u8]) -> bool;
}

/// The half of the gate that owns `go`.
pub(crate) trait Ear: Send + 'static {
    /// `look` compares the bytes held from `go` with `line` starting at `heard`, and reads `go` first where it holds none. `Some(n)` reports matching bytes consumed. If no byte is held and the pipe is not ready or holds none beside an open writer, or if a read returns `Interrupted` or `WouldBlock`, `look` returns `Some(0)`. A mismatch, EOF, offset past the line, a `go` that holds more than [`GO_BYTES`], a drop that has begun, or a readiness, count or other read error yields `None`.
    fn look(&mut self, line: &[u8], heard: usize) -> Option<usize>;
}

struct Ready {
    ready: PipeWriter,
    ended: Arc<AtomicBool>,
}

impl Mouth for Ready {
    fn say(&mut self, line: &[u8]) -> bool {
        !self.ended.load(Ordering::Acquire) && self.ready.write_all(line).is_ok()
    }
}

struct Go {
    go: PipeReader,
    /// The bytes read from `go` that no wait has matched yet.
    held: Vec<u8>,
    readable: Readable,
    ended: Arc<AtomicBool>,
}

pub(crate) type Readable = Box<dyn Fn(&PipeReader) -> io::Result<bool> + Send>;

impl Ear for Go {
    fn look(&mut self, line: &[u8], heard: usize) -> Option<usize> {
        let left = line.get(heard..)?;
        if self.held.is_empty() && !self.taken()? {
            return Some(0);
        }
        let got = self.held.len().min(left.len());
        (self.held[..got] == left[..got]).then_some(())?;
        self.held.drain(..got);
        Some(got)
    }
}

impl Go {
    /// `live` is `None` once drop has begun, which ends a look ahead of its next pipe call.
    fn live(&self) -> Option<()> {
        (!self.ended.load(Ordering::Acquire)).then_some(())
    }

    /// `taken` moves the bytes that `go` holds into `held` with one read of the kernel's count of them, which no packet's end can pass. It returns `Some(false)` where the pipe is not ready, holds no byte beside an open writer, or a read returns `Interrupted` or `WouldBlock`, and `None` at the end of `go`, at a count above [`GO_BYTES`], at a drop that has begun, and at a readiness, count, reservation or read error.
    fn taken(&mut self) -> Option<bool> {
        self.live()?;
        if !(self.readable)(&self.go).ok()? {
            return Some(false);
        }
        self.live()?;
        let count = pending(&self.go).ok()?;
        if count == 0 {
            return (!hung_up(&self.go).ok()?).then_some(false);
        }
        if count > GO_BYTES || self.held.try_reserve_exact(count).is_err() {
            return None;
        }
        self.live()?;
        self.held.resize(count, 0);
        let read = self.go.read(&mut self.held);
        self.held.truncate(*read.as_ref().unwrap_or(&0));
        match read {
            Ok(0) => None,
            Ok(_) => Some(true),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => Some(false),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Some(false),
            Err(_) => None,
        }
    }
}

fn placed(end: &impl AsRawFd) -> io::Result<(libc::dev_t, libc::ino_t)> {
    let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `found` is writable for one `stat` record, and `end` holds its descriptor open across the call.
    if unsafe { libc::fstat(end.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a zero result means the kernel filled the whole record.
    let found = unsafe { found.assume_init() };
    Ok((found.st_dev, found.st_ino))
}

impl Step {
    /// `new` returns `InvalidInput` when `go` and `ready` are ends of one pipe and leaves their status flags unchanged. Otherwise it enables `O_NONBLOCK` on both pipes and preserves their other status flags. Each `WORDS` line fits within `PIPE_BUF`, so a single write to `ready` sends the whole line or fails. If `readable` reports `go` ready but the read returns `WouldBlock`, `released` calls `turn`.
    pub(crate) fn new(go: PipeReader, ready: PipeWriter) -> io::Result<Self> {
        Self::polled(go, ready, Box::new(readable))
    }

    /// When `go`'s buffer is empty, the worker calls `readable` on the underlying `PipeReader` and reads from it only if `readable` returns `Ok(true)`.
    pub(crate) fn polled(
        go: PipeReader,
        ready: PipeWriter,
        readable: Readable,
    ) -> io::Result<Self> {
        if placed(&go)? == placed(&ready)? {
            let one = "go and ready are ends of one pipe";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, one));
        }
        for fd in [go.as_raw_fd(), ready.as_raw_fd()] {
            // SAFETY: `go` and `ready` hold `fd` open across both calls, and `fcntl` with these commands reads and sets the descriptor's status flags and touches no memory of this process.
            let set = unsafe {
                match libc::fcntl(fd, libc::F_GETFL) {
                    flags if flags < 0 => flags,
                    flags => libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK),
                }
            };
            if set < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let ended = Arc::new(AtomicBool::new(false));
        let mouth = Ready {
            ready,
            ended: ended.clone(),
        };
        let ear = Go {
            go,
            held: Vec::new(),
            readable,
            ended: ended.clone(),
        };
        Self::halved(mouth, ear, ended)
    }

    /// `apart` starts a `Step` over `mouth` and `ear`, each on a worker of its own.
    pub(crate) fn apart(mouth: impl Mouth, ear: impl Ear) -> io::Result<Self> {
        Self::halved(mouth, ear, Arc::new(AtomicBool::new(false)))
    }

    fn halved(
        mut mouth: impl Mouth,
        mut ear: impl Ear,
        ended: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        let (says, said) = mpsc::sync_channel(2);
        let (asks, asked) = mpsc::sync_channel(2);
        let (answers, looks) = mpsc::sync_channel(1);
        let (outcomes, written) = mpsc::channel::<(u64, bool)>();
        let (quieted, quiet) = mpsc::sync_channel::<()>(0);
        let dropped = ended.clone();
        threaded(Box::new(move || {
            for say in said {
                if dropped.load(Ordering::Acquire) {
                    break;
                }
                let Say::Line(wait, line) = say else {
                    break;
                };
                if outcomes.send((wait, mouth.say(&line))).is_err() {
                    break;
                }
            }
            drop(mouth);
            drop(quieted);
        }))?;
        let dropped = ended.clone();
        threaded(Box::new(move || {
            let (mut wait, mut line, mut said) = (0, Vec::new(), None);
            for ask in asked {
                if dropped.load(Ordering::Acquire) {
                    break;
                }
                let heard = match ask {
                    Ask::Line(next, text) => {
                        (wait, line, said) = (next, text, None);
                        continue;
                    }
                    Ask::Look(heard) => heard,
                    Ask::End => break,
                };
                while said.is_none() && !dropped.load(Ordering::Acquire) {
                    match written.recv_timeout(POLL) {
                        Ok((of, outcome)) if of == wait => said = Some(outcome),
                        Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => said = Some(false),
                    }
                }
                let look = match said {
                    Some(true) => ear.look(&line, heard),
                    Some(false) => None,
                    None => break,
                };
                if answers.try_send(look).is_err() {
                    break;
                }
            }
            drop(ear);
            drop(answers);
        }))?;
        Ok(Self {
            says,
            asks,
            looks,
            quiet,
            owed: false,
            wait: 0,
            ended,
        })
    }

    /// `say` hands the line of a new wait to the reader and then to the writer, which writes it.
    fn say(&mut self, line: Vec<u8>) -> Result<(), Cut> {
        self.wait += 1;
        self.ask(Ask::Line(self.wait, line.clone()))?;
        let said = self.says.try_send(Say::Line(self.wait, line));
        said.map_err(|_| Cut::new("step"))
    }

    fn ask(&mut self, ask: Ask) -> Result<(), Cut> {
        self.asks.try_send(ask).map_err(|_| Cut::new("step"))
    }

    fn looked(&mut self, heard: usize, most: Duration) -> Result<Option<usize>, Cut> {
        if !self.owed {
            self.ask(Ask::Look(heard))?;
            self.owed = true;
        }
        match self.looks.recv_timeout(most) {
            Ok(look) => {
                self.owed = false;
                look.map(Some).ok_or_else(|| Cut::new("step"))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(Cut::new("step")),
        }
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        let _ = self.says.try_send(Say::End);
        let _ = self.asks.try_send(Ask::End);
        let until = Instant::now() + WATCH;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if self.looks.recv_timeout(left).is_err() {
                break;
            }
        }
        if let Some(left) = until.checked_duration_since(Instant::now()) {
            let _ = self.quiet.recv_timeout(left);
        }
    }
}

/// The worker announces the phase by writing `word\n` to `ready` and matches the same line across reads from `go`. It retains bytes after the line for the next phase. The first reading precedes the write request. `reading` yields `clock` when the clock returns `None` and `limit` when the reading reaches or exceeds `limit_us`. The turn that requests a look waits up to [`WATCH`] for its reply; after a timeout, each later turn waits up to `POLL` for the same reply. The greater of [`FLOOR`] and the time remaining at the turn's reading further bounds each wait. `turn` runs between attempts. `Interrupted` and `WouldBlock` reads trigger another attempt. Other read errors, write errors, `readable` errors, EOF, and mismatched bytes yield `step` when the `reading` that follows the failed look succeeds; otherwise that `reading`'s `clock` or `limit` is returned. A complete line yields `Ok(())` under the same condition. Starting a wait while an earlier look is pending also yields `step`.
pub(crate) fn released(
    step: &mut Step,
    word: &str,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    turn: &mut dyn FnMut(),
) -> Result<(), Cut> {
    let line = format!("{word}\n").into_bytes();
    let whole = line.len();
    if step.owed {
        return Err(Cut::new("step"));
    }
    let mut at = reading(clock, limit_us)?;
    step.say(line)?;
    let (mut heard, mut most) = (0, WATCH);
    loop {
        let left = Duration::from_micros(limit_us.saturating_sub(at));
        match step.looked(heard, most.min(left.max(FLOOR))) {
            Ok(Some(got)) => (heard, most) = (heard + got, WATCH),
            Ok(None) => most = POLL,
            Err(cut) => return reading(clock, limit_us).and(Err(cut)),
        }
        if heard == whole {
            return reading(clock, limit_us).map(|_| ());
        }
        turn();
        at = reading(clock, limit_us)?;
    }
}

struct Gate<'g, C> {
    clock: &'g mut C,
    limit_us: u64,
    samples: &'g mut Samples,
    commanded: Option<(&'static str, u64)>,
    command: Option<Result<u64, Cut>>,
}

impl<C: FnMut() -> Option<u64>> Attach for Gate<'_, C> {
    fn admit(&mut self) -> Result<(), Cut> {
        match &self.command {
            Some(Err(cut)) => Err(cut.clone()),
            _ => reading(self.clock, self.limit_us).map(|_| ()),
        }
    }

    fn observe(&mut self) {
        if self.command.is_some() {
            return;
        }
        let read = reading(self.clock, self.limit_us).and_then(|at| {
            if let Some((phase, begin_us)) = self.commanded {
                self.samples.begin(phase, begin_us, Some(at))?;
            }
            Ok(at)
        });
        self.command = Some(read);
    }
}

fn admitting<'c>(
    clock: &'c mut impl FnMut() -> Option<u64>,
    limit_us: u64,
) -> impl FnMut() -> Result<(), Cut> + 'c {
    move || reading(clock, limit_us).map(|_| ())
}

fn halt<'a, R: CellRig<'a>>(rig: &mut R, tenure: Tenure<'_, 'a, R::Disk>, cut: Cut) -> Cut {
    cut.behind(stop(rig, tenure))
}

fn live<'s, 'a, R: CellRig<'a>, T>(
    rig: &mut R,
    tenure: Tenure<'s, 'a, R::Disk>,
    read: Result<T, Cut>,
) -> Result<(Tenure<'s, 'a, R::Disk>, T), Cut> {
    match read {
        Ok(read) => Ok((tenure, read)),
        Err(cut) => Err(halt(rig, tenure, cut)),
    }
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    /// `waited` returns at once on the ungated path. On the gated path it holds the run at `word` until the starter releases it, reading the clock each turn.
    fn waited(&mut self, word: &str, turn: &mut dyn FnMut()) -> Result<(), Cut> {
        let Some(step) = self.step.as_deref_mut() else {
            return Ok(());
        };
        released(step, word, (&mut self.clock, self.plan.limit_us), turn)
    }

    /// `stepped` waits at `word` with `tenure` open and steps the rig between looks; a cut stops the tenure.
    fn stepped<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        word: &str,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        if self.step.is_none() {
            return Ok(tenure);
        }
        let mut out = Vec::with_capacity(EVENTS);
        let (volume, _) = tenure.parts();
        let waited = self.waited(word, &mut || idle(rig, volume, &mut out));
        live(rig, tenure, waited).map(|(tenure, ())| tenure)
    }

    fn open<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        commanded: Option<(&'static str, u64)>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let mut gate = Gate {
            clock: &mut self.clock,
            limit_us: self.plan.limit_us,
            samples: &mut self.samples,
            commanded,
            command: None,
        };
        let (shape, dir) = (&self.plan.shape, &self.dir);
        let (record, tenure) = open(rig, dir, shape, storages, &mut gate);
        let command = gate.command;
        let refused = match &record.reason {
            Some(reason) => format!("open refused {} {reason}", record.reason_code),
            None => format!("open {} {}", record.open.word(), record.reason_code),
        };
        let cut = record.cut.clone();
        let unproven = record.unproven;
        let stopped = (record.stop.as_deref()).map_or(Ok(()), |stop| Err(Cut::new(stop)));
        self.opens.push(record);
        match (tenure, command) {
            (Some(tenure), Some(Ok(command_us))) => Ok((tenure, command_us)),
            (Some(tenure), Some(Err(cut))) => Err(halt(rig, tenure, cut)),
            (Some(tenure), None) => Err(halt(rig, tenure, Cut::new("open: no attach reading"))),
            (None, command) => {
                let observed = command.and_then(|read| read.err());
                let mut cut = cut.or(observed).unwrap_or_else(|| Cut::new(refused));
                cut.unproven |= unproven;
                Err(cut.behind(stopped))
            }
        }
    }

    fn begin<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: Tenure<'s, 'a, R::Disk>,
        phase: &'static str,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let begun = self.now().and_then(|begin_us| {
            self.samples.begin(phase, begin_us, None)?;
            Ok(begin_us)
        });
        live(rig, tenure, begun)
    }

    fn timed<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        rows: &[Row],
        mode: Mode,
        span: Span,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let shape = &self.plan.shape;
        let seed = self.tape.header().seed;
        let Some(mut ops) = Local::new(rig, &mut tenure, seed, &shape.classes) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        let limit_us = self.plan.limit_us;
        let (cut_us, cut) = match span.cap_us {
            Some(cap_us) if cap_us < limit_us => (cap_us, "refill-cap"),
            _ => (limit_us, "limit"),
        };
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us,
            cut,
            phase: span.phase,
            filling: span.filling,
            ends: Ends::AtPoll,
        };
        let (samples, tape, plan) = (&mut self.samples, self.tape, self.plan);
        let ran = run(
            &mut ops,
            &mut self.clock,
            (rows, &shape.classes),
            mode,
            bounds,
            &mut |sample| samples.take(sample),
        );
        let drained = ops.drained();
        drop(ops);
        self.drained.push((span.phase, drained));
        let ended = match ran {
            Ok(end_us) => {
                let closed = match span.phase {
                    "saturation" => samples.end_compared(end_us, &|key| compared(tape, plan, key)),
                    _ => samples.end(end_us),
                };
                closed.and_then(|()| hits_reported_at_done(span.phase, drained))
            }
            Err(cut) => Err(unwritten(cut, samples.rows())),
        };
        live(rig, tenure, ended).map(|(tenure, ())| tenure)
    }

    fn fits(&self) -> bool {
        let (tape, plan) = (self.tape, self.plan);
        let spans = plan.steady_s.max(plan.restart_span_s);
        let (load, open, saturation) = (tape.load(), tape.open(), tape.saturation());
        let classed = (load.iter().chain(open).chain(saturation))
            .all(|row| row.request.class < plan.shape.classes.len());
        let loaded = |row: &Row| {
            let load = usize::try_from(row.request.key)
                .ok()
                .and_then(|key| load.get(key));
            load.is_some_and(|load| load.request.class == row.request.class)
        };
        let mut misses = 0u64;
        let keyed = open.iter().all(|row| {
            if row.request.key < plan.population {
                return loaded(row);
            }
            let next = plan.population.checked_add(misses) == Some(row.request.key);
            misses += 1;
            next
        });
        plan.population > 0
            && tape.rate() == plan.rate
            && plan.rate.checked_mul(spans) == Some(open.len() as u64)
            && load.len() as u64 == plan.population
            && classed
            && keyed
            && saturation.iter().all(loaded)
    }

    fn fitted(&self) -> Result<(), Cut> {
        let slots = self.slots.get();
        let records = (self.plan.shape.classes.iter()).map(|class| class.staged());
        if let Some(largest) = overstaged(slots, records) {
            return Err(Cut::new(format!(
                "staged: {slots} fills of {largest} bytes pass {STAGED_LIMIT}"
            )));
        }
        if let Some(class) = self
            .plan
            .shape
            .classes
            .iter()
            .position(|class| class.body == 0)
        {
            return Err(Cut::new(format!("class {class}: a body of 0 bytes")));
        }
        let plan = self.plan;
        let spans = [
            ("saturation_s", plan.saturation_s),
            ("restart_span_s", plan.restart_span_s),
            ("refill_cap_s", plan.refill_cap_s),
        ];
        let past = |&&(_, seconds): &&(&str, u64)| seconds.checked_mul(SECOND_US).is_none();
        if let Some((name, _)) = spans.iter().find(past) {
            return Err(Cut::new(format!("{name}: a span past the clock")));
        }
        if !self.fits() {
            return Err(Cut::new("tape"));
        }
        let prefix = self.plan.shape.prefix();
        prefix.map_err(|refused| Cut::new(format!("shape {refused}")))?;
        Ok(())
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        let limit_us = self.plan.limit_us;
        let mut admit = admitting(&mut self.clock, limit_us);
        zero(rig, &self.dir, &self.plan.shape, &mut admit)
    }

    fn served<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let steady = (plan.rate * plan.steady_s) as usize;
        let whole = Span {
            filling: true,
            ..Span::of("load")
        };
        self.waited("load", &mut || {})?;
        self.now()?;
        let storages = Storages::default();
        let (tenure, _) = self.open(rig, &storages, None)?;
        let (tenure, _) = self.begin(rig, tenure, "load")?;
        let tenure = self.timed(rig, tenure, tape.load(), Mode::Closed, whole)?;

        let tenure = self.stepped(rig, tenure, "steady")?;
        let (tenure, begin_us) = self.begin(rig, tenure, "steady")?;
        let rows = &tape.open()[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(rig, tenure, rows, open, Span::of("steady"))?;

        let tenure = self.stepped(rig, tenure, "saturation")?;
        let (tenure, begin_us) = self.begin(rig, tenure, "saturation")?;
        let (tenure, until_us) = live(rig, tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Cycle { until_us };
        let tenure = self.timed(
            rig,
            tenure,
            tape.saturation(),
            cycle,
            Span::of("saturation"),
        )?;
        clean_stop(rig, tenure, &mut admitting(&mut self.clock, plan.limit_us))?;
        drop(storages);

        self.waited("restart", &mut || {})?;
        let begin_us = self.now()?;
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::default();
        let restart = Some(("restart", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, restart)?;
        let (tenure, until) = live(rig, tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(rig, tenure, tape.open(), replay, Span::of("restart"))?;
        stop(rig, tenure)
    }

    fn refilled<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        self.waited("refill", &mut || {})?;
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, refill)?;
        let (tenure, cap) = live(rig, tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            ..Span::of("refill")
        };
        let tenure = self.timed(rig, tenure, tape.load(), Mode::Closed, span)?;
        stop(rig, tenure)?;
        self.now().map(|_| ())
    }

    /// Runs `stretch` over `rig`. A bench calls it from [`Bench::over`].
    pub(crate) fn stretch<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        match stretch {
            Stretch::Zero => self.zeroed(rig),
            Stretch::Serve => self.served(rig),
            Stretch::Refill => self.refilled(rig),
        }
    }
}

fn after(from: u64, seconds: u64) -> Result<u64, Cut> {
    (seconds.checked_mul(SECOND_US))
        .and_then(|span| from.checked_add(span))
        .ok_or_else(|| Cut::new("a span past the clock"))
}

fn hits_reported_at_done(phase: &str, drained: Drained) -> Result<(), Cut> {
    match drained.hit {
        0 => Ok(()),
        hits => Err(Cut::new(format!(
            "{phase}: {hits} of its hits reported from the draining state"
        ))),
    }
}

/// The order of a run: each draw stands directly behind a zeroing that ran to its end, and every open that takes one of its sessions runs ahead of the next zeroing. The second zeroing removes the store that the serve's sessions came from, behind the serve's last open, and the refill draws from a fresh store.
fn ordered<'a, B: Bench<'a>, C: FnMut() -> Option<u64>>(
    bench: &mut B,
    run: &mut Runner<'_, C>,
) -> Result<(), Cut> {
    run.fitted()?;
    run.dir = bench.admits(&run.dir)?;
    bench.over(run, Stretch::Zero)?;
    bench.draw(SERVE_OPENS)?;
    bench.over(run, Stretch::Serve)?;
    bench.over(run, Stretch::Zero)?;
    bench.draw(REFILL_OPENS)?;
    bench.over(run, Stretch::Refill)
}

/// `five_phases` checks `tape` against `plan`, then runs load, steady, saturation, restart and refill in order over `bench`, with a zeroing and a session draw ahead of the load and ahead of the refill. `Ran.cut` names the step that ended the run early, and `Ran.opens` holds every open record in order, refusals included.
pub(crate) fn five_phases<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    gated(bench, dir, plan, tape, clock, None)
}

/// `gated` is [`five_phases`] with a gate: where `step` is given, the run waits through [`released`] at each word of [`WORDS`]. The load's wait stands behind the first zeroing and its draw, ahead of the open; the steady's and the saturation's ahead of their opening readings with the tenure open; the restart's behind the clean stop ahead of its first reading; the refill's behind the second zeroing and its draw, ahead of its first reading.
pub(crate) fn gated<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
    step: Option<&mut Step>,
) -> Ran {
    let samples = Samples::bounded(plan.samples_limit);
    let opens = Vec::new();
    let Some(slots) = NonZeroUsize::new(plan.shape.concurrency as usize) else {
        return Ran {
            samples,
            opens,
            drained: Vec::new(),
            cut: Some(Cut::new("concurrency")),
        };
    };
    let mut runner = Runner {
        dir: dir.to_owned(),
        plan,
        tape,
        slots,
        clock: forward(clock),
        samples,
        opens,
        step,
        drained: Vec::new(),
    };
    let cut = (runner.samples.header(tape.header(), &plan.run))
        .and_then(|()| ordered(bench, &mut runner))
        .err();
    Ran {
        samples: runner.samples,
        opens: runner.opens,
        drained: runner.drained,
        cut,
    }
}
