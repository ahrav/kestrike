//! The five phases of a measured run (load, steady, saturation, restart, refill) through the one timed loop. A run is four stretches over a bench's rig with a session draw directly behind each zeroing, so every open takes a session that the store has recorded since the device was last zeroed.

use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::num::NonZeroUsize;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::binding::Journal;
use super::clocked::{Clocked, Clocks};
use super::journal::{Drain, Journaled, OPENED, Opening, Reading, Stored};
use super::measure::StepEnds;
use super::ops::{Drained, Local, Pool, STAGED_LIMIT, Written, overstaged};
use super::owner::{
    Attach, CellRig, Cut, OpenRecord, Opened, Shape, Storages, Tenure, Turn, clean_stop,
    clean_stop_journaled, idle, open, stop, warm_reads_peak, zero, zero_held,
};
use super::samples::{Samples, unwritten};
use super::seconds::Second;
use super::tape::Tape;
use super::timed::{Bounds, Ends, Mode, Row, Turns, forward, placed};
use super::tools::{POLL, readable, threaded, until};
use crate::storage::Storage;
use crate::storage::test_platform::TestPlatform;

const SECOND_US: u64 = 1_000_000;

fn compared(tape: &Tape, plan: &Plan, key: u64) -> Option<u64> {
    let row = tape.load().get(usize::try_from(key).ok()?)?;
    let class = plan.shape.classes.get(row.request.class)?;
    u64::try_from(class.staged()).ok()
}

/// `PHASES` lists the phases in execution order.
pub(crate) const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

/// The rows a second that the saturation's room in the samples' store is sized for: the phase runs to a cutoff, so its count of rows has no bound of the tape's.
pub(crate) const SATURATION_ROWS_A_SECOND: u64 = 1 << 19;

/// The most rows that `phase` of a run of `plan` hands the samples' store, which a runner reserves ahead of the phase ([`Samples::roomed`]): the load and the refill one fill of each of the tape's `load` rows; steady and the restart a get of each row of their span and a fill behind it; and the saturation [`SATURATION_ROWS_A_SECOND`] for each of its seconds. A phase that passes its count grows the store, and the record says so.
pub(crate) fn rows_most(phase: &str, plan: &Plan, load: usize) -> u64 {
    let spanned = |seconds: u64| plan.rate.saturating_mul(seconds).saturating_mul(2);
    match phase {
        "load" | "refill" => load as u64,
        "steady" => spanned(plan.steady_s),
        "restart" => spanned(plan.restart_span_s),
        "saturation" => plan.saturation_s.saturating_mul(SATURATION_ROWS_A_SECOND),
        _ => 0,
    }
}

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
    /// `Some(count)` makes `storing` use `record.filling(count)` for an existing record. `None` preserves the record.
    pub(crate) fills: Option<u32>,
    /// The workload fills its volume to the marks of the owner's plan.
    pub(crate) full: bool,
}

impl Plan {
    /// `storing` returns a clone of `shape`. When `shape.record` is `Some(record)` and `fills` is `Some(count)`, the clone's record is `Some(record.filling(count))`.
    pub(crate) fn storing(&self) -> Shape {
        let stated = |record: &super::shape::Record| match self.fills {
            Some(fills) => record.filling(fills),
            None => record.clone(),
        };
        Shape {
            record: self.shape.record.as_ref().map(stated),
            ..self.shape.clone()
        }
    }
}

/// When `cut` is `None`, the run reached its planned end; rows in `samples` can still read `refused`, `error` or `mismatched`.
pub(crate) struct Ran {
    pub(crate) samples: Samples,
    pub(crate) opens: Vec<OpenRecord>,
    /// `peaks[at]` holds the warm-read peak for `opens[at]`.
    pub(crate) peaks: Vec<Option<u32>>,
    /// `drained` records counts of gets reported from the draining state for each phase whose timed loop ran, in execution order.
    pub(crate) drained: Vec<(&'static str, Drained)>,
    /// `written` records per-phase counts of submitted payload write commands and the members they carried, in execution order.
    pub(crate) written: Vec<(&'static str, Written)>,
    pub(crate) drive_seconds: Vec<(&'static str, Vec<Second>)>,
    /// `restart_wait_us` is the restart gate's wait in microseconds on a gated run: from the wait's opening reading, which follows the clean stop and the release of its storages, to the restart's first reading. It is `None` on an ungated run and on a run cut ahead of that first reading.
    pub(crate) restart_wait_us: Option<u64>,
    /// `busy` records, in execution order, each phase whose closing succeeded and whose span `samples.spanned` returned.
    pub(crate) busy: Vec<(&'static str, Busy)>,
    pub(crate) concurrency: u32,
    pub(crate) fills: u32,
    pub(crate) journal: Journaled,
    pub(crate) lives: Vec<serde_json::Value>,
    pub(crate) cut: Option<Cut>,
}

/// `Busy` records one phase's timed loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Busy {
    pub(crate) turns: Turns,
    /// `span_us` is the phase's `end_us - begin_us`, clamped at zero.
    pub(crate) span_us: u64,
    /// `cpu_ns` measures `CLOCK_PROCESS_CPUTIME_ID` elapsed across the timed loop. A failed reading or a decrease yields `None`.
    pub(crate) cpu_ns: Option<u64>,
    /// `owner_cpu_ns` measures `CLOCK_THREAD_CPUTIME_ID` elapsed across the same loop, on the thread that runs it.
    pub(crate) owner_cpu_ns: Option<u64>,
}

fn processor() -> [Option<u64>; 2] {
    let clocks = [
        libc::CLOCK_PROCESS_CPUTIME_ID,
        libc::CLOCK_THREAD_CPUTIME_ID,
    ];
    clocks.map(crate::storage::os::clock_ticks)
}

pub(crate) fn spent(ahead: [Option<u64>; 2], behind: [Option<u64>; 2]) -> [Option<u64>; 2] {
    std::array::from_fn(|clock| {
        let read = behind[clock].zip(ahead[clock]);
        read.and_then(|(behind, ahead)| behind.checked_sub(ahead))
    })
}

impl Ran {
    pub(crate) fn rows(&self) -> Vec<serde_json::Value> {
        let peak = |at: usize| self.peaks.get(at).copied().flatten();
        let row = |(at, open): (usize, &OpenRecord)| open.row(peak(at));
        self.opens.iter().enumerate().map(row).collect()
    }

    pub(crate) fn drained_in(&self, phase: &str) -> Drained {
        let ran = self.drained.iter().find(|(name, _)| *name == phase);
        ran.map_or(Drained::default(), |&(_, drained)| drained)
    }

    pub(crate) fn written_in(&self, phase: &str) -> Written {
        let ran = self.written.iter().find(|(name, _)| *name == phase);
        ran.map_or(Written::default(), |&(_, written)| written)
    }

    pub(crate) fn busy_in(&self, phase: &str) -> Option<Busy> {
        let ran = self.busy.iter().find(|(name, _)| *name == phase);
        ran.map(|&(_, busy)| busy)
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
    /// When [`Bench::held`] returns `None`, the runner uses the admitted directory for zeroing, opens, and owner-file operations. A store-backed bench rejects `dir` if it resolves to a different directory and returns the session store's state directory on success.
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    /// `Some` holds the path of a descriptor the bench keeps open on the admitted directory. Each zeroing then runs through [`zero_held`] on that path, and each open, with the owner-file and scope writes of its tenure, resolves its names through that path.
    fn held(&self) -> Option<PathBuf> {
        None
    }

    /// Runs `stretch` of `run` over a rig of this bench through [`Runner::stretch`].
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    /// Draws the sessions that the next `opens` opens can take, in place of any session left of an earlier draw. The phases call it directly behind a zeroing that ran to its end, with no driver of the bench standing.
    fn draw(&mut self, opens: usize) -> Result<(), Cut>;

    /// `Some` is the run of the product's owner over this bench, where the command's words name that owner.
    fn product(&mut self, _: &Plan, _: &Tape, _: Option<&mut Step>) -> Option<Ran> {
        None
    }
}

/// What a run holds across its stretches: the clock, the samples and the open records.
pub(crate) struct Runner<'r, C: FnMut() -> Option<u64>> {
    place: Place,
    plan: &'r Plan,
    tape: &'r Tape,
    slots: NonZeroUsize,
    fills: NonZeroUsize,
    gets: Option<NonZeroUsize>,
    storing: Shape,
    clock: C,
    samples: Samples,
    opens: Vec<OpenRecord>,
    peaks: Vec<Option<u32>>,
    step: Option<&'r mut Step>,
    drained: Vec<(&'static str, Drained)>,
    written: Vec<(&'static str, Written)>,
    drive_seconds: Vec<(&'static str, Vec<Second>)>,
    restart_wait_us: Option<u64>,
    busy: Vec<(&'static str, Busy)>,
    pool: Option<&'r Pool>,
    end: End,
    journals: Journals,
    clocks: Option<&'r Clocks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Refill,
    Saturation,
}

impl End {
    pub(crate) const VARIABLE: &'static str = "ENDS";
    pub(crate) const RULE: &'static str = "saturation";

    pub(crate) fn named(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self, String> {
        use super::inputs::Reader;
        match Reader(var).set(Self::VARIABLE)?.as_deref() {
            None => {
                let mut end = Self::Refill;
                super::binding::head_form! {
                    // Several owners give no samples of a restart or a refill, so no judge of samples is asked.
                    if super::counted::several_named(var)? {
                        end = Self::Saturation;
                    }
                }
                Ok(end)
            }
            Some("saturation") => Ok(Self::Saturation),
            Some(other) => Err(Reader::refused(Self::VARIABLE, other, Self::RULE)),
        }
    }
}

/// `Place::Held` names a descriptor that the bench keeps open on the admitted directory. Zeroings and opens resolve names through that descriptor.
enum Place {
    Named(PathBuf),
    Held(PathBuf),
}

impl Place {
    fn path(&self) -> &Path {
        match self {
            Self::Named(path) | Self::Held(path) => path,
        }
    }
}

fn reading(clock: &mut (impl FnMut() -> Option<u64> + ?Sized), limit_us: u64) -> Result<u64, Cut> {
    match clock() {
        None => Err(Cut::new("clock")),
        Some(at) if at >= limit_us => Err(Cut::new("limit")),
        Some(at) => Ok(at),
    }
}

/// The unit announces each phase by writing a [`PHASES`] entry and a line feed to `ready`. The starter writes the same line to `go` to release the unit. The `Step` worker reads `go`, writes `ready` and closes `go`; [`Closer`] closes `ready`. A peer stalled during a copy can hold the kernel pipe lock, which blocks `O_NONBLOCK` reads and writes and the last close of an end.
///
/// The worker processes one request at a time from a two-slot queue. `Say` writes the phase line, `Look` sends one read result, and `End` stops the worker. Before each request, the worker checks `ended` and discards queued work if the shutdown has begun. On exit, the worker closes `go` before it closes the reply channel. [`threaded`] starts the worker with an independent copy of the creating thread's CPU mask.
///
/// A look request sets `look` to [`Look::Owed`]; receiving the reply restores [`Look::Idle`]. After a timeout, each turn waits up to `POLL` for the outstanding reply. Only [`Look::Idle`] permits a look request. A step made over pipe ends is idle only while the one-slot reply channel is empty, so that channel has room for the answer; a step made by the test constructor `Step::answered` starts idle with its reply in the slot. The worker makes each pipe call outside every channel call.
///
/// [`Step::end`] shuts the gate down. Drop calls it on a gate that is still open.
///
/// The worker checks `ended` before each request, so a request that passes the check can continue after the shutdown begins.
pub(crate) struct Step {
    asks: SyncSender<Ask>,
    looks: Receiver<Option<usize>>,
    look: Look,
    ended: Arc<AtomicBool>,
    closer: Option<Closer>,
}

/// The worker holds this lock across each write to `ready` and frees it before it reads `go`.
type Ready = Arc<Mutex<Option<PipeWriter>>>;

/// Dropping `close` asks the `Closer` thread to close `ready`. The [`Ready`] lock orders the close after any write in progress. `closed` disconnects after the close returns.
struct Closer {
    close: mpsc::Sender<()>,
    closed: Receiver<()>,
}

impl Closer {
    fn of(ready: &Ready) -> io::Result<Self> {
        let (close, asked) = mpsc::channel::<()>();
        let (closing, closed) = mpsc::channel::<()>();
        let held = ready.clone();
        threaded(Box::new(move || {
            let _ = asked.recv();
            let ready = held.lock().unwrap_or_else(PoisonError::into_inner).take();
            drop(ready);
            drop(closing);
        }))?;
        Ok(Self { close, closed })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Idle,
    Owed,
}

enum Ask {
    Say(Vec<u8>),
    Look(usize),
    End,
}

/// The turn that requests a look waits up to `WATCH` for its reply. After a timeout, later turns wait up to `POLL` each for the same reply. [`released`] further caps each wait at the greater of [`FLOOR`] and the time remaining until the limit.
pub(crate) const WATCH: Duration = Duration::from_secs(1);

/// [`Step::end`] reports `STEP_HELD` when its [`WATCH`] deadline expires before both pipes close.
pub(crate) const STEP_HELD: &str = "step-held";

/// When less than `FLOOR` remains before the limit, [`released`] caps the reply timeout at `FLOOR`. That timeout can extend past the limit and covers the `POLL` interval of an empty-pipe look.
pub(crate) const FLOOR: Duration = Duration::from_millis(20);

/// For each wait, `say` writes the wait's line to `ready` and keeps it where the write succeeds, and `look` matches the kept line across reads from `go`.
pub(crate) trait Peer: Send + 'static {
    fn say(&mut self, line: Vec<u8>);

    /// `look` compares bytes from `go` with the saved line starting at `heard`. `Some(n)` reports matching bytes consumed. An empty buffer with `Ok(false)` from `readable`, or a read returning `Interrupted` or `WouldBlock`, yields `Some(0)`. A missing saved line, an offset past the line, a mismatch, EOF, a readiness error, or any other read error yields `None`.
    fn look(&mut self, heard: usize) -> Option<usize>;
}

/// `line` holds the latest `say`'s line where its write succeeded, and `None` where that write failed or no `say` ran. For a FIFO `go` awaiting its first writer, [`readable`] returns `Ok(false)`; there, with a saved line, `heard` at or before its end and an empty `go` buffer, `look` returns `Some(0)`.
struct Pipes {
    go: Arc<PipeReader>,
    unmatched: Vec<u8>,
    ready: Ready,
    line: Option<Vec<u8>>,
    readable: Readable,
}

pub(crate) type Readable = Box<dyn Fn(&PipeReader) -> io::Result<bool> + Send>;

impl Peer for Pipes {
    fn say(&mut self, line: Vec<u8>) {
        let mut ready = self.ready.lock().unwrap_or_else(PoisonError::into_inner);
        let said = (ready.as_mut()).is_some_and(|ready| ready.write_all(&line).is_ok());
        self.line = said.then_some(line);
    }

    fn look(&mut self, heard: usize) -> Option<usize> {
        let left = self.line.as_ref()?.get(heard..)?;
        if self.unmatched.is_empty() {
            if !(self.readable)(&self.go).ok()? {
                return Some(0);
            }
            let read = pipe_bytes(&self.go)
                .and_then(|room| read_whole(&self.go, room, &mut self.unmatched));
            match read {
                Ok(0) => return None,
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => return Some(0),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Some(0),
                Err(_) => return None,
            }
        }
        let got = self.unmatched.len().min(left.len());
        (self.unmatched[..got] == left[..got]).then_some(got)?;
        self.unmatched.drain(..got);
        Some(got)
    }
}

#[cfg(test)]
pub(crate) type Looked = Box<dyn FnMut(Option<usize>) + Send>;

#[cfg(test)]
struct Observed {
    peer: Pipes,
    looked: Looked,
}

#[cfg(test)]
impl Peer for Observed {
    fn say(&mut self, line: Vec<u8>) {
        self.peer.say(line);
    }

    fn look(&mut self, heard: usize) -> Option<usize> {
        let seen = self.peer.look(heard);
        (self.looked)(seen);
        seen
    }
}

/// `pipe_bytes` returns the nominal capacity of `go` in bytes: the pipe's slot count times the kernel page size.
fn pipe_bytes(go: &PipeReader) -> io::Result<usize> {
    // SAFETY: `F_GETPIPE_SZ` takes only the descriptor and command arguments, and `go` holds the descriptor open.
    let size = unsafe { libc::fcntl(go.as_raw_fd(), libc::F_GETPIPE_SZ) };
    usize::try_from(size).map_err(|_| io::Error::last_os_error())
}

pub(crate) const ROOM_MOST: usize = 1 << 20;

/// `read_whole` reuses the allocation of `read` for a single read from `go`. The kernel returns any stream bytes preceding the first packet, then the packet, and discards any packet bytes that exceed the remaining buffer space. The extra byte beyond `room`, the capacity reported by [`pipe_bytes`], lets `read_whole` detect a read that exceeds that capacity.
pub(crate) fn read_whole(
    mut go: &PipeReader,
    room: usize,
    read: &mut Vec<u8>,
) -> io::Result<usize> {
    read.clear();
    if room > ROOM_MOST {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let size = room + 1;
    read.try_reserve_exact(size)?;
    read.resize(size, 0);
    let got = match go.read(read) {
        Ok(got) if got > room => Err(io::ErrorKind::InvalidData.into()),
        got => got,
    };
    read.truncate(got.as_ref().map_or(0, |got| *got));
    got
}

impl Step {
    /// `new` enables `O_NONBLOCK` on both pipes and preserves their other status flags; the command's input check, [`stepping`](super::measure::stepping), holds `go` and `ready` to ends of two pipes ahead of it. Each [`PHASES`] line fits within `PIPE_BUF`, so a single write to `ready` sends the whole line or fails.
    pub(crate) fn new(ends: StepEnds) -> io::Result<Self> {
        Self::with_readable(ends, Box::new(readable))
    }

    /// When `go`'s buffer is empty, the worker reads from the underlying `PipeReader` only if the supplied `readable` returns `Ok(true)`.
    #[cfg(test)]
    pub(crate) fn polled(ends: StepEnds, readable: Readable) -> io::Result<Self> {
        Self::with_readable(ends, readable)
    }

    #[cfg(test)]
    pub(crate) fn answered(reply: Option<usize>) -> (Self, impl Sized) {
        let (asks, asked) = mpsc::sync_channel(2);
        let (answers, looks) = mpsc::sync_channel(1);
        // The new reply channel has one free slot and a live receiver, so this send succeeds.
        answers.try_send(reply).expect("a free reply slot");
        let step = Self {
            asks,
            looks,
            look: Look::Idle,
            ended: Arc::new(AtomicBool::new(false)),
            closer: None,
        };
        (step, asked)
    }

    /// When `go`'s buffer is empty, the worker calls `readable` on the underlying `PipeReader` and reads from it only if `readable` returns `Ok(true)`.
    fn with_readable(ends: StepEnds, readable: Readable) -> io::Result<Self> {
        Self::over(ends, readable, |pipes| pipes)
    }

    #[cfg(test)]
    pub(crate) fn observed(ends: StepEnds, looked: Looked) -> io::Result<Self> {
        Self::over(ends, Box::new(readable), |peer| Observed { peer, looked })
    }

    fn over<P: Peer>(
        ends: StepEnds,
        readable: Readable,
        peer: impl FnOnce(Pipes) -> P,
    ) -> io::Result<Self> {
        let (go, ready) = ends.ends();
        let fds = [go.as_raw_fd(), ready.as_raw_fd()];
        let (go, ready) = (Arc::new(go), Arc::new(Mutex::new(Some(ready))));
        let unblocked = |fd| {
            // SAFETY: `go` and `ready` hold `fd` open across both calls, and `fcntl` with these commands reads and sets the descriptor's status flags and touches no memory of this process.
            let set = unsafe {
                match libc::fcntl(fd, libc::F_GETFL) {
                    flags if flags < 0 => flags,
                    flags => libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK),
                }
            };
            match set {
                set if set < 0 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        };
        let set = fds.into_iter().try_for_each(unblocked);
        let made = set.and_then(|()| Closer::of(&ready)).and_then(|closer| {
            let mut step = Self::apart(peer(Pipes {
                go: go.clone(),
                unmatched: Vec::new(),
                ready: ready.clone(),
                line: None,
                readable,
            }))?;
            step.closer = Some(closer);
            Ok(step)
        });
        if made.is_err() {
            std::mem::forget((go, ready));
        }
        made
    }

    pub(crate) fn apart(mut peer: impl Peer) -> io::Result<Self> {
        let (asks, asked) = mpsc::sync_channel(2);
        let (answers, looks) = mpsc::sync_channel(1);
        let ended = Arc::new(AtomicBool::new(false));
        let dropped = ended.clone();
        threaded(Box::new(move || {
            for ask in asked {
                if dropped.load(Ordering::Acquire) {
                    break;
                }
                match ask {
                    Ask::Say(line) => peer.say(line),
                    Ask::Look(heard) => {
                        if answers.send(peer.look(heard)).is_err() {
                            break;
                        }
                    }
                    Ask::End => break,
                }
            }
            // `Step::end` reads the reply channel's disconnect as the end of the worker's pipe calls, so `peer` drops first.
            drop(peer);
            drop(answers);
        }))?;
        Ok(Self {
            asks,
            looks,
            look: Look::Idle,
            ended,
            closer: None,
        })
    }

    /// `end` signals the worker to stop and drops [`Closer`]'s `close`. One monotonic [`WATCH`] deadline bounds the wait for both pipes to close. Later calls return `Ok` immediately.
    pub(crate) fn end(&mut self) -> Result<(), Cut> {
        let until = Instant::now() + WATCH;
        if self.ended.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let _ = self.asks.try_send(Ask::End);
        let closed = self.closer.take().map(|closer| {
            drop(closer.close);
            closer.closed
        });
        let ended = gone(&self.looks, until) && closed.is_none_or(|closed| gone(&closed, until));
        ended.then_some(()).ok_or_else(|| Cut::new(STEP_HELD))
    }

    fn ask(&mut self, ask: Ask) -> Result<(), Cut> {
        self.asks.try_send(ask).map_err(|_| Cut::new("step"))
    }

    fn looked(&mut self, heard: usize, cap: Duration) -> Result<Option<usize>, Cut> {
        let most = match self.look {
            Look::Idle => {
                self.ask(Ask::Look(heard))?;
                self.look = Look::Owed;
                WATCH
            }
            Look::Owed => POLL,
        };
        match self.looks.recv_timeout(most.min(cap)) {
            Ok(look) => {
                self.look = Look::Idle;
                look.map(Some).ok_or_else(|| Cut::new("step"))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(Cut::new("step")),
        }
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

/// `gone` discards messages from `from` until its senders disconnect or `until` passes. It returns `true` on disconnect.
fn gone<T>(from: &Receiver<T>, until: Instant) -> bool {
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if matches!(from.recv_timeout(left), Err(RecvTimeoutError::Disconnected)) {
            return true;
        }
    }
    false
}

pub(crate) fn ended_behind(why: String, step: Option<&mut Step>) -> String {
    let ended = step.map_or(Ok(()), Step::end);
    Cut::new(why).behind(ended).what
}

/// The worker writes `word\n` to `ready` and matches that line across reads from `go`, retaining trailing bytes for the next phase. `released` returns `step` if a look is pending at entry. It calls `reading` before requesting the write and after each `looked` call. A missing clock value yields `clock`; a value at or above `limit_us` yields `limit`. Each new look has a [`WATCH`] reply timeout. After a timeout, `released` waits for the same reply in `POLL` intervals. Each wait also uses the greater of [`FLOOR`] and the remaining time as an upper bound. After a partial match, zero progress, or a timeout, `released` calls `turn` once before `reading`. `Interrupted` and `WouldBlock` reads are zero progress. A complete match yields `Ok` of the reading taken before the write, the wait's opening reading; other read errors, write errors, `readable` errors, EOF, and mismatches yield `step`. An error from the following `reading` takes precedence over either result.
///
/// When less than [`FLOOR`] remains, `released` can request a reply timeout longer than the remaining time. Repeated zero-progress replies, as on a named pipe that no writer has opened, yield `limit` when `clock` reaches `limit_us`. The starter may read `word\n` from `ready` even after `released` returns an error.
pub(crate) fn released(
    step: &mut Step,
    word: &str,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    turn: &mut dyn FnMut(),
) -> Result<u64, Cut> {
    let line = format!("{word}\n").into_bytes();
    let whole = line.len();
    if step.look == Look::Owed {
        return Err(Cut::new("step"));
    }
    let opened_us = reading(clock, limit_us)?;
    let mut at = opened_us;
    step.ask(Ask::Say(line))?;
    let mut heard = 0;
    let ended = loop {
        match step.looked(heard, until(Some(at), limit_us).max(FLOOR)) {
            Ok(Some(got)) if heard + got == whole => break Ok(opened_us),
            Ok(Some(got)) => heard += got,
            Ok(None) => {}
            Err(cut) => break Err(cut),
        }
        turn();
        at = reading(clock, limit_us)?;
    };
    reading(clock, limit_us).and(ended)
}

struct Gate<'g, C> {
    clock: &'g mut C,
    limit_us: u64,
    samples: &'g mut Samples,
    commanded: Option<(&'static str, u64)>,
    command: Option<Result<u64, Cut>>,
    warm_s: Option<u64>,
}

const UNOBSERVED: &str = "open: no attach reading";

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

    /// With `warm_s` unset, `turn` returns `Turn::Patience` before reading the clock. With `warm_s` set, `turn` computes a deadline `warm_s` seconds after the `command` reading. A missing or failed `command` or deadline overflow yields `Turn::Cut` before the clock read. Otherwise, `turn` calls [`reading`] once and propagates any cut as `Turn::Cut`. A successful reading below the deadline yields `Turn::Taken`; at or past the deadline, `turn` returns `Turn::Over`.
    fn turn(&mut self) -> Turn {
        let Some(span_s) = self.warm_s else {
            return Turn::Patience;
        };
        let until = match &self.command {
            Some(Ok(command_us)) => after(*command_us, span_s),
            Some(Err(cut)) => Err(cut.clone()),
            None => Err(Cut::new(UNOBSERVED)),
        };
        let within = until.and_then(|until| Ok(reading(self.clock, self.limit_us)? < until));
        match within {
            Ok(true) => Turn::Taken,
            Ok(false) => Turn::Over,
            Err(cut) => Turn::Cut(cut),
        }
    }
}

#[cfg(test)]
pub(crate) fn gate_turn(
    clock: &mut impl FnMut() -> Option<u64>,
    limit_us: u64,
    command: Option<Result<u64, Cut>>,
    warm_s: Option<u64>,
) -> Turn {
    let mut gate = Gate {
        clock,
        limit_us,
        samples: &mut Samples::bounded(0),
        commanded: None,
        command,
        warm_s,
    };
    gate.turn()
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

/// The journal that the present tenure of a run holds, and the journal's readings of each tenure as the record states them.
#[derive(Default)]
pub(crate) struct Journals {
    pub(crate) open: Option<Journal>,
    pub(crate) stated: Journaled,
}

impl Journals {
    pub(crate) fn begun<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        (plan, clock): (&Plan, &mut impl FnMut() -> Option<u64>),
        stored: Option<&Stored>,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        self.open = None;
        let layout = plan.shape.admitted();
        let payload = layout
            .as_ref()
            .ok()
            .map(|layout| layout.units * crate::storage::IO_UNIT as u64);
        super::seconds::payload_from(payload);
        if !plan.shape.journaled() {
            return Ok(tenure);
        }
        let layout = match layout.map_err(|refused| Cut::new(format!("shape {refused}"))) {
            Ok(layout) => layout,
            Err(cut) => return Err(halt(rig, tenure, cut)),
        };
        let share = tenure.volume().storage().recovery.io;
        let (volume, _) = tenure.parts();
        let mut admit = admitting(clock, plan.limit_us);
        let opened = Journal::begun(rig, volume, (layout, stored), &mut admit);
        let (mut tenure, journal) = live(rig, tenure, opened)?;
        journal.lends(tenure.parts().0);
        let (pass_unit_ns, pass_run_units) = journal.pace();
        self.stated.opening = Some(Opening {
            region: journal.region(),
            share_bytes: share.bytes,
            share_interval: share.interval,
            pass_unit_ns,
            pass_run_units,
        });
        self.open = Some(journal);
        self.read(OPENED, tenure.volume().storage());
        Ok(tenure)
    }

    /// Writes out the blocks that a phase left unwritten, so the next phase counts its own blocks.
    pub(crate) fn drained<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        (plan, clock): (&Plan, &mut impl FnMut() -> Option<u64>),
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let Some(journal) = self.open.as_mut() else {
            return Ok(tenure);
        };
        let begun = reading(clock, plan.limit_us);
        let (volume, _) = tenure.parts();
        let drained = begun.and_then(|begin_us| {
            let mut admit = admitting(clock, plan.limit_us);
            journal.drained(rig, volume, &mut admit).map(|()| begin_us)
        });
        let read = Reading {
            blocks: journal.blocks(volume.storage()),
            counts: journal.counts(),
        };
        let spanned = drained
            .and_then(|begin_us| Ok(reading(clock, plan.limit_us)?.saturating_sub(begin_us)));
        if let Some(&(phase, _)) = self.stated.phases.last() {
            let us = spanned.as_ref().ok().copied();
            let drain = Drain { us, reading: read };
            self.stated.drains.push((phase, drain));
        }
        live(rig, tenure, spanned).map(|(tenure, _)| tenure)
    }

    /// States the journal's reading behind `phase`, where the tenure holds one.
    pub(crate) fn read(&mut self, phase: &'static str, storage: &Storage<TestPlatform>) {
        if let Some(journal) = &self.open {
            let reading = Reading {
                blocks: journal.blocks(storage),
                counts: journal.counts(),
            };
            self.stated.phases.push((phase, reading));
        }
    }

    /// Stops the tenure cleanly and returns what its journal leaves the next tenure.
    pub(crate) fn stopped<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: Tenure<'_, 'a, R::Disk>,
        (plan, clock): (&Plan, &mut impl FnMut() -> Option<u64>),
    ) -> Result<Option<Stored>, Cut> {
        let mut admit = admitting(clock, plan.limit_us);
        match self.open.take() {
            Some(mut journal) => {
                clean_stop_journaled(rig, tenure, &mut journal, &mut admit)?;
                Ok(Some(journal.stored()))
            }
            None => clean_stop(rig, tenure, &mut admit).map(|_| None),
        }
    }
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    /// `waited` returns `None` at once on the ungated path. On the gated path it holds the run at `word` until the starter releases it, reading the clock each turn, and returns the wait's opening reading.
    fn waited(&mut self, word: &str, turn: &mut dyn FnMut()) -> Result<Option<u64>, Cut> {
        let Some(step) = self.step.as_deref_mut() else {
            return Ok(None);
        };
        released(step, word, (&mut self.clock, self.plan.limit_us), turn).map(Some)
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
        let (volume, _) = tenure.parts();
        let mut out = Vec::with_capacity(super::binding::events(volume));
        let waited = self.waited(word, &mut || idle(rig, volume, &mut out));
        live(rig, tenure, waited).map(|(tenure, _)| tenure)
    }

    fn open<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        commanded: Option<(&'static str, u64)>,
        warm_s: Option<u64>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        if let Some((phase, _)) = commanded {
            let rows = rows_most(phase, self.plan, self.tape.load().len());
            self.samples.roomed(rows);
        }
        let mut gate = Gate {
            clock: &mut self.clock,
            limit_us: self.plan.limit_us,
            samples: &mut self.samples,
            commanded,
            command: None,
            warm_s,
        };
        let shape = &self.storing;
        let (record, tenure) = open(rig, self.place.path(), shape, storages, &mut gate);
        let command = gate.command;
        let refused = match &record.reason {
            Some(reason) => format!("open refused {} {reason}", record.reason_code),
            None => format!("open {} {}", record.open.word(), record.reason_code),
        };
        let cut = record.cut.clone();
        let unproven = record.unproven;
        let stopped = (record.stop.as_deref()).map_or(Ok(()), |stop| Err(Cut::new(stop)));
        if let Some(clocks) = self.clocks {
            let records = tenure
                .as_ref()
                .map(|_| rig.records().map(|records| &*records));
            clocks.noted(records.map(super::binding::label));
        }
        self.peaks.push(warm_reads_peak(&record, tenure.as_ref()));
        self.opens.push(record);
        match (tenure, command) {
            (Some(tenure), Some(Ok(command_us))) => Ok((tenure, command_us)),
            (Some(tenure), Some(Err(cut))) => Err(halt(rig, tenure, cut)),
            (Some(tenure), None) => Err(halt(rig, tenure, Cut::new(UNOBSERVED))),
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
        let rows = rows_most(phase, self.plan, self.tape.load().len());
        self.samples.roomed(rows);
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
        let arena = rig.arena();
        let Some(mut ops) = Local::new(rig, &mut tenure, seed, &shape.classes) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        ops.holds_version = true;
        ops.pool = self.pool;
        let recovery = shape.cpus.map(|cpus| cpus.recovery());
        if let Err(why) = ops.lay(arena, recovery) {
            drop(ops);
            return Err(halt(rig, tenure, Cut::new(why)));
        }
        ops.timed = span.phase == "saturation";
        ops.journal = self.journals.open.as_mut();
        ops.again = mode == Mode::Closed;
        let limit_us = self.plan.limit_us;
        let (cut_us, cut) = match span.cap_us {
            Some(cap_us) if cap_us < limit_us => (cap_us, "refill-cap"),
            _ => (limit_us, "limit"),
        };
        let bounds = Bounds {
            concurrency: match span.phase {
                "load" | "refill" => self.fills,
                _ => self.slots,
            },
            cut_us,
            cut,
            phase: span.phase,
            filling: span.filling,
            ends: Ends::AtPoll,
        };
        let apart = self.gets.map(|gets| [gets, self.fills]);
        let (samples, tape, plan) = (&mut self.samples, self.tape, self.plan);
        super::seconds::begin();
        let ahead = processor();
        let ran = placed(
            &mut ops,
            &mut self.clock,
            (rows, &shape.classes),
            mode,
            (bounds, apart),
            &mut |sample| samples.take(sample),
        );
        let seconds = super::seconds::end();
        let [cpu_ns, owner_cpu_ns] = spent(ahead, processor());
        let drained = ops.drained();
        let written = ops.written();
        let counted = ops.pool.map(|_| ops.compared());
        let pending = ops.pending();
        let waited = ops.waited();
        drop(ops);
        if let Some(arrival) = self.pool.and_then(|pool| pool.arrival.as_ref()) {
            arrival.waited(waited);
            arrival.closed(span.phase);
        }
        self.drained.push((span.phase, drained));
        self.written.push((span.phase, written));
        self.drive_seconds.push((span.phase, seconds));
        self.journals.read(span.phase, tenure.volume().storage());
        let ended = match ran {
            Ok((end_us, turns)) => {
                let closed = match (span.phase, counted) {
                    ("saturation", Some(counted)) => samples.end_counted(end_us, counted),
                    ("saturation", None) => {
                        samples.end_compared(end_us, &|key| compared(tape, plan, key))
                    }
                    _ => samples.end(end_us),
                };
                if let (Ok(()), Some(spanned)) = (&closed, samples.spanned(span.phase)) {
                    let busy = Busy {
                        turns,
                        span_us: spanned.end_us.saturating_sub(spanned.begin_us),
                        cpu_ns,
                        owner_cpu_ns,
                    };
                    self.busy.push((span.phase, busy));
                }
                if let Some(clocks) = self.clocks {
                    clocks.read(tenure.volume(), closed.is_ok());
                }
                closed.and_then(|()| hits_reported_at_done(span.phase, drained))
            }
            // A cut tries to write the phase's staged rows and leaves the phase open either way, so the samples
            // text ends with that phase's opening line followed by any rows already written.
            Err(cut) => {
                if let Some(clocks) = self.clocks {
                    clocks.read(tenure.volume(), false);
                }
                let cut = match pending {
                    Some(key) => Cut {
                        what: format!("{}; {}: fill of key {key} pending", cut.what, span.phase),
                        ..cut
                    },
                    None => cut,
                };
                Err(unwritten(cut, samples.rows()))
            }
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
        let slots = match self.gets {
            Some(_) => self.fills.get(),
            None => self.slots.max(self.fills).get(),
        };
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
        let prefix = self.storing.prefix();
        prefix.map_err(|refused| Cut::new(format!("shape {refused}")))?;
        Ok(())
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        let limit_us = self.plan.limit_us;
        let mut admit = admitting(&mut self.clock, limit_us);
        match &self.place {
            Place::Held(held) => zero_held(rig, held, &self.storing, &mut admit),
            Place::Named(dir) => zero(rig, dir, &self.storing, &mut admit),
        }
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
        let (tenure, _) = self.open(rig, &storages, None, None)?;
        let tenure = (self.journals).begun(rig, tenure, (plan, &mut self.clock), None)?;
        let (tenure, _) = self.begin(rig, tenure, "load")?;
        let tenure = self.timed(rig, tenure, tape.load(), Mode::Closed, whole)?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;

        let tenure = self.stepped(rig, tenure, "steady")?;
        let (tenure, begin_us) = self.begin(rig, tenure, "steady")?;
        let rows = &tape.open()[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(rig, tenure, rows, open, Span::of("steady"))?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;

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
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        let stored = (self.journals).stopped(rig, tenure, (plan, &mut self.clock))?;
        drop(storages);
        if self.end == End::Saturation {
            return Ok(());
        }

        let stopped_us = self.waited("restart", &mut || {})?;
        let begin_us = self.now()?;
        self.restart_wait_us = match stopped_us {
            Some(at) => Some(begin_us.checked_sub(at).ok_or_else(|| Cut::new("clock"))?),
            None => None,
        };
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::behind(stored.clone());
        let restart = Some(("restart", begin_us));
        // The warm-load gate measures `plan.restart_span_s` from `command_us`. A successful clock reading at or past that deadline yields `Turn::Over`.
        let span_s = Some(plan.restart_span_s);
        let (tenure, command_us) = self.open(rig, &storages, restart, span_s)?;
        let warm = self
            .opens
            .last()
            .is_some_and(|open| open.open == Opened::Warm);
        let tenure = (self.journals).begun(
            rig,
            tenure,
            (plan, &mut self.clock),
            stored.as_ref().filter(|_| warm),
        )?;
        let (tenure, until) = live(rig, tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(rig, tenure, tape.open(), replay, Span::of("restart"))?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        self.journals.open = None;
        stop(rig, tenure)
    }

    fn refilled<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        self.waited("refill", &mut || {})?;
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, refill, None)?;
        let tenure = (self.journals).begun(rig, tenure, (plan, &mut self.clock), None)?;
        let (tenure, cap) = live(rig, tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            filling: self.journals.open.is_some(),
            ..Span::of("refill")
        };
        let tenure = self.timed(rig, tenure, tape.load(), Mode::Closed, span)?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        self.journals.open = None;
        stop(rig, tenure)?;
        self.now().map(|_| ())
    }

    /// Runs `stretch` over `rig`. A bench calls it from [`Bench::over`].
    pub(crate) fn stretch<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        let Some(clocks) = self.clocks else {
            return self.carried(rig, stretch);
        };
        self.carried(&mut Clocked::over(rig, clocks), stretch)
    }

    fn carried<'a, R: CellRig<'a>>(&mut self, rig: &mut R, stretch: Stretch) -> Result<(), Cut> {
        match stretch {
            Stretch::Zero => self.zeroed(rig),
            Stretch::Serve => self.served(rig),
            Stretch::Refill => self.refilled(rig),
        }
    }

    fn readers(&self, opens: usize) -> Result<(), Cut> {
        self.clocks.map_or(Ok(()), |clocks| clocks.draw(opens))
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
    let admitted = bench.admits(run.place.path())?;
    run.place = match bench.held() {
        Some(held) => Place::Held(held),
        None => Place::Named(admitted),
    };
    bench.over(run, Stretch::Zero)?;
    bench.draw(SERVE_OPENS)?;
    run.readers(match run.end {
        End::Refill => SERVE_OPENS,
        End::Saturation => 1,
    })?;
    bench.over(run, Stretch::Serve)?;
    if run.end == End::Saturation {
        return Ok(());
    }
    bench.over(run, Stretch::Zero)?;
    bench.draw(REFILL_OPENS)?;
    run.readers(REFILL_OPENS)?;
    bench.over(run, Stretch::Refill)
}

/// `five_phases` checks `tape` against `plan`, then runs load, steady, saturation, restart and refill in order over `bench`, with a zeroing and a session draw ahead of the load and ahead of the refill. `Ran.cut` names the step that ended the run early, and `Ran.opens` holds every open record in order, refusals included.
#[cfg(test)]
pub(crate) fn five_phases<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    gated(bench, dir, plan, tape, clock, None)
}

/// `gated` is [`five_phases`] with a gate: where `step` is given, the run waits through [`released`] at each word of [`PHASES`]. The load's wait stands behind the first zeroing and its draw, ahead of the open; the steady's and the saturation's ahead of their opening readings with the tenure open; the restart's behind the clean stop ahead of its first reading; the refill's behind the second zeroing and its draw, ahead of its first reading. Behind the last stretch or the cut, `gated` calls [`Step::end`] and adds its error to `Ran.cut`.
#[cfg(test)]
pub(crate) fn gated<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
    step: Option<&mut Step>,
) -> Ran {
    gated_pooled(
        bench,
        dir,
        plan,
        tape,
        clock,
        step,
        (None, End::Refill, None),
    )
}

pub(crate) fn gated_pooled<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
    mut step: Option<&mut Step>,
    (pool, end, clocks): (Option<&Pool>, End, Option<&Clocks>),
) -> Ran {
    if let Some(ran) = bench.product(plan, tape, step.as_deref_mut()) {
        return ran;
    }
    let samples = Samples::bounded(plan.samples_limit);
    let opens = Vec::new();
    let Some(slots) = NonZeroUsize::new(plan.shape.concurrency as usize) else {
        return Ran {
            samples,
            opens,
            peaks: Vec::new(),
            drained: Vec::new(),
            written: Vec::new(),
            drive_seconds: Vec::new(),
            restart_wait_us: None,
            busy: Vec::new(),
            concurrency: plan.shape.concurrency,
            fills: plan.fills.unwrap_or(plan.shape.concurrency),
            journal: Journaled::default(),
            lives: Vec::new(),
            cut: Some(Cut::new("concurrency").behind(step.map_or(Ok(()), Step::end))),
        };
    };
    let mut runner = Runner {
        place: Place::Named(dir.to_owned()),
        plan,
        tape,
        slots,
        fills: (plan
            .fills
            .and_then(|fills| NonZeroUsize::new(fills as usize)))
        .unwrap_or(slots),
        gets: (plan.shape.values().gets).and_then(|gets| NonZeroUsize::new(gets as usize)),
        storing: plan.storing(),
        clock: forward(clock),
        samples,
        opens,
        peaks: Vec::new(),
        step,
        drained: Vec::new(),
        written: Vec::new(),
        drive_seconds: Vec::new(),
        restart_wait_us: None,
        busy: Vec::new(),
        pool,
        end,
        journals: Journals::default(),
        clocks,
    };
    let cut = (runner.samples.header(tape.header(), &plan.run))
        .and_then(|()| ordered(bench, &mut runner))
        .err();
    let ended = runner.step.as_deref_mut().map_or(Ok(()), Step::end);
    let cut = match cut {
        Some(cut) => Some(cut.behind(ended)),
        None => ended.err(),
    };
    Ran {
        samples: runner.samples,
        opens: runner.opens,
        peaks: runner.peaks,
        drained: runner.drained,
        written: runner.written,
        drive_seconds: runner.drive_seconds,
        restart_wait_us: runner.restart_wait_us,
        busy: runner.busy,
        concurrency: plan.shape.concurrency,
        fills: plan.fills.unwrap_or(plan.shape.concurrency),
        journal: runner.journals.stated,
        lives: Vec::new(),
        cut,
    }
}
