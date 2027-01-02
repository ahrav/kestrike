//! The native libraries' log lines on an error stream that nobody reads.
//!
//! A start, a line of either library and a port's re-initialization return
//! while descriptor 2 is a full pipe, a line that is not written is counted
//! where it would have stood, and a start that cannot duplicate the error
//! stream is refused ahead of its first native step. A process that ends
//! itself right behind a refused start, or behind a finish, has given a
//! reader that drains its error stream the native lines that call
//! produced. A count of dropped lines rides with the next line through the
//! one slot a slow reader frees, or goes out by itself at the next wait
//! for the queue, also where the queue is full as that wait begins. A
//! count, and an echo's first line, start a line where the entry ahead of
//! them ended none.
//!
//! Each case but the one over a queue of its own runs its body in a fresh
//! child of the test executable:
//! descriptor 2, DPDK's ops table, the process's latch and the native log
//! streams are the process's. A case reads return values and what a reader
//! of descriptor 2 gets, and nothing else. It points descriptor 2 back at
//! the child's own error stream behind the calls it holds to their return,
//! so its assertions report there and wait on no reader.

use std::cell::Cell;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::env::{EnvConfig, EnvError, Environment};
use super::handoff::Handoff;
use super::log::{LAST_LINES, LINE_BYTES, Queue};
use super::mempool;

/// The longest a case waits for the child that runs its body. A write that
/// waits on the unread pipe never returns, so a case that meets one ends
/// here, stalled.
pub(super) const CHILD: Duration = Duration::from_secs(60);

/// The longest a reader waits for bytes it expects.
const ARRIVAL: Duration = Duration::from_secs(20);

/// How long a reader that expects no particular bytes sees none arrive before it takes the stream as drained.
const QUIET: Duration = Duration::from_millis(200);

/// DPDK's line for a registration that its full ops table refuses, as the
/// pinned `rte_mempool_ops.c` logs it.
const REFUSED: &str = "MEMPOOL: Maximum number of mempool ops structs exceeded\n";

/// The two lines SPDK logs for a transport ID whose key has no separator,
/// each behind its time stamp, source file and line.
const REFUSED_PARSE: [&str; 2] = [
    ":parse_next_key: *ERROR*: Key without ':' or '=' separator\n",
    ":spdk_nvme_transport_id_parse: *ERROR*: Failed to parse transport ID\n",
];

/// Lines one echo offers, more than any queue in front of the error stream
/// holds.
const OFFERED: usize = 5000;

/// Descriptor 2 as the write end of a pipe that only this value reads.
pub(super) struct Unread {
    read: std::io::PipeReader,
    /// The pipe's capacity in bytes.
    size: usize,
    /// The bytes the reader took so far.
    text: Vec<u8>,
    /// The error stream the child was started with.
    started: std::os::fd::OwnedFd,
}

impl Unread {
    /// Points descriptor 2 at a new pipe of the smallest capacity the kernel
    /// gives, one page, and keeps the error stream the child was started
    /// with for [`restored`](Self::restored).
    pub(super) fn standard_error() -> Self {
        use std::os::fd::AsFd;
        let started = std::io::stderr().as_fd().try_clone_to_owned();
        let started = started.expect("descriptor 2 is saved");
        let (read, write) = std::io::pipe().expect("a pipe");
        // SAFETY: plain descriptor calls on this child's own table; descriptor 2 is no `OwnedFd`'s.
        let size = unsafe {
            let size = libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 1);
            assert_eq!(libc::dup2(write.as_raw_fd(), 2), 2);
            let flags = libc::fcntl(read.as_raw_fd(), libc::F_GETFL);
            assert_eq!(
                libc::fcntl(read.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK),
                0
            );
            size
        };
        let size = usize::try_from(size).expect("premise: the pipe takes a capacity");
        Self {
            read,
            size,
            text: Vec::new(),
            started,
        }
    }

    /// Points descriptor 2 back at the error stream the child was started
    /// with. A case calls it behind the calls it holds to their return and
    /// ahead of its assertions, so a failed assertion's message reaches
    /// the child's supervisor and waits on no reader. The pipe keeps what
    /// it holds, and a destination that duplicated it goes on writing to
    /// it.
    pub(super) fn restored(&self) {
        // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
        assert_eq!(unsafe { libc::dup2(self.started.as_raw_fd(), 2) }, 2);
    }

    /// The bytes the pipe holds unread.
    pub(super) fn held(&self) -> usize {
        let mut held: libc::c_int = 0;
        // SAFETY: `held` is a live `c_int` the call writes.
        assert_eq!(
            unsafe { libc::ioctl(self.read.as_raw_fd(), libc::FIONREAD, &raw mut held) },
            0
        );
        usize::try_from(held).expect("a count of bytes")
    }

    /// Waits until the pipe holds `lines` of DPDK's refusal line and
    /// nothing else, then fills it to its last byte. From here on a write
    /// of one byte to descriptor 2 that waits for room waits for good.
    /// Returns the bytes the full pipe holds: the lines and the fill.
    pub(super) fn filled_behind(&self, lines: usize) -> usize {
        let began = Instant::now();
        while self.held() != lines * REFUSED.len() {
            if began.elapsed() >= ARRIVAL {
                self.restored();
                panic!(
                    "premise: the pipe holds {lines} refusal lines, not {} bytes",
                    self.held()
                );
            }
            std::thread::yield_now();
        }
        // SAFETY: plain descriptor calls on this child's own table; the byte is a live one.
        let fill = unsafe {
            let flags = libc::fcntl(2, libc::F_GETFL);
            assert_eq!(libc::fcntl(2, libc::F_SETFL, flags | libc::O_NONBLOCK), 0);
            let mut fill = 0;
            while libc::write(2, c"f".as_ptr().cast(), 1) == 1 {
                fill += 1;
            }
            assert_eq!(libc::fcntl(2, libc::F_SETFL, flags), 0);
            fill
        };
        if fill != self.size - lines * REFUSED.len() {
            self.restored();
            panic!("premise: the fill takes the pipe's last byte, not {fill} bytes");
        }
        self.size
    }

    /// Reads until `whole` says the bytes behind the first `skip` are all
    /// the case waits for, and returns those bytes as text.
    pub(super) fn read_behind(&mut self, skip: usize, whole: impl Fn(&str) -> bool) -> String {
        let began = Instant::now();
        let mut part = [0u8; 4096];
        loop {
            match self.read.read(&mut part) {
                Ok(len) => self.text.extend_from_slice(&part[..len]),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("the pipe's read: {error}"),
            }
            let behind = self.text.get(skip..).unwrap_or_default();
            let behind = String::from_utf8_lossy(behind);
            if whole(&behind) {
                return behind.into_owned();
            }
            if began.elapsed() >= ARRIVAL {
                self.restored();
                panic!("the reader waited {ARRIVAL:?} and holds {behind:?}");
            }
        }
    }

    /// Reads until no byte has arrived for [`QUIET`], and returns the bytes
    /// behind the first `skip` as text.
    fn read_until_quiet(&mut self, skip: usize) -> String {
        let last = Cell::new((0, Instant::now()));
        self.read_behind(skip, |text| {
            let (len, at) = last.get();
            if text.len() != len {
                last.set((text.len(), Instant::now()));
            }
            text.len() == len && at.elapsed() >= QUIET
        })
    }

    /// Starts a reader that leaves the pipe unread for `unread` and then
    /// takes what the pipe holds, once. Its thread returns the count of the
    /// bytes it took, which stand in no later read of this value.
    pub(super) fn drained_behind(&self, unread: Duration) -> std::thread::JoinHandle<usize> {
        let read = self.read.as_raw_fd();
        let size = self.size;
        std::thread::spawn(move || {
            std::thread::sleep(unread);
            let mut part = vec![0u8; size];
            // SAFETY: the buffer is this thread's own and `size` bytes long, and the case keeps the pipe's read end open until it has joined this thread.
            let took = unsafe { libc::read(read, part.as_mut_ptr().cast(), size) };
            usize::try_from(took).unwrap_or(0)
        })
    }
}

/// A configuration the environment's checks pass.
fn valid() -> EnvConfig<'static> {
    EnvConfig {
        core: 0,
        hugepage_dir: Path::new(super::env::init_tests::POOL),
        allowed: &[],
    }
}

/// Fills DPDK's ops table and returns the code of the refused registration,
/// whose line DPDK logged once.
fn ops_table_filled() -> i32 {
    (0..64)
        .find_map(|_| mempool::register().err())
        .expect("premise: the ops table fills")
}

/// A start as far as a process with a full ops table gets: the real native
/// steps refuse it at the registration of the mempool ops, a pre-init hook,
/// behind whatever the initialization sets up ahead of that hook. Two
/// refusal lines then stand on the error stream: the fill's and the start's.
pub(super) fn refused_start() {
    let code = ops_table_filled();
    assert_eq!(
        Environment::initialize(&valid()).err(),
        Some(EnvError::PreInit(code))
    );
}

const STARTED: &str = "native::log_tests::a_start_with_a_full_error_stream_returns_its_refusal_and_its_line_follows_the_fill";

/// The start's one native line here is DPDK's refusal of the mempool ops.
/// With the error stream full the start still returns its refusal, and the
/// line reaches the stream's reader behind the fill, once the reader takes
/// it. A start that writes the line with a write that waits never returns.
/// The refusal returns behind the destination's one wait for its queue,
/// which a stream that does not drain holds to its bound: a wait with no
/// bound never returns either, and the refusal returns inside three times
/// that bound.
#[test]
fn a_start_with_a_full_error_stream_returns_its_refusal_and_its_line_follows_the_fill() {
    crate::exact_child::run(STARTED, CHILD, || {
        let mut error = Unread::standard_error();
        let code = ops_table_filled();
        let full = error.filled_behind(1);
        let began = Instant::now();
        let refused = Environment::initialize(&valid()).err();
        let took = began.elapsed();
        error.restored();
        assert_eq!(refused, Some(EnvError::PreInit(code)));
        assert!(took < 3 * LAST_LINES, "the refusal took {took:?}");
        let fill = "f".repeat(full - REFUSED.len());
        let expected = format!("{REFUSED}{fill}{REFUSED}");
        let read = error.read_behind(0, |text| text.len() >= expected.len());
        assert_eq!(read, expected);
    });
}

const UNDUPLICATED: &str = "native::log_tests::a_start_that_cannot_duplicate_the_error_stream_is_refused_ahead_of_its_first_native_step";

/// With descriptor 2 closed the start is refused with the descriptor's
/// error, and not with the full ops table's: the refusal stands ahead of
/// the registration of the mempool ops, the start's first native step.
#[test]
fn a_start_that_cannot_duplicate_the_error_stream_is_refused_ahead_of_its_first_native_step() {
    crate::exact_child::run(UNDUPLICATED, CHILD, || {
        let code = ops_table_filled();
        assert_ne!(code, libc::EBADF, "premise: the two refusals differ");
        // SAFETY: plain descriptor calls on this child's own table; descriptor 2 is restored for the case's own report.
        let refused = unsafe {
            let saved = libc::dup(2);
            assert!(saved >= 0 && libc::close(2) == 0);
            let refused = Environment::initialize(&valid()).err();
            assert_eq!(libc::dup2(saved, 2), 2);
            refused
        };
        assert_eq!(refused, Some(EnvError::PreInit(libc::EBADF)));
    });
}

const HELD: &str = "native::log_tests::an_initialization_under_a_hold_keeps_its_lines_in_the_hold_and_builds_no_destination";

/// A hold that opened the shim's stream ahead of the environment stays the
/// libraries' stream: the first pre-init hook builds no destination under
/// it. An initialization that holds the native log through its native
/// steps is refused at the registration of the mempool ops, which DPDK
/// logs outside every capture. The hold's buffer takes that line, so the
/// kept log is the line, descriptor 2 holds the fill's line alone, and no
/// destination stands behind the refusal.
///
/// The case rejects a hook that builds the destination under a hold, as a
/// build that compiles the hook's first branch out does: DPDK's stream is
/// then the destination's, and the kept log holds nothing.
#[test]
fn an_initialization_under_a_hold_keeps_its_lines_in_the_hold_and_builds_no_destination() {
    crate::exact_child::run(HELD, CHILD, || {
        let error = Unread::standard_error();
        let code = ops_table_filled();
        let mut kept = String::new();
        let refused = Environment::initialize_held(&valid(), None, &mut kept).err();
        let held = error.held();
        error.restored();
        assert_eq!(refused, Some(EnvError::PreInit(code)));
        assert_eq!(kept, REFUSED, "the hold kept the start's refusal line");
        assert_eq!(held, REFUSED.len(), "the error stream took the fill's line");
        assert!(super::log::stream().is_none(), "a destination under a hold");
    });
}

const COUNTED: &str = "native::log_tests::lines_past_the_queue_s_bound_are_dropped_and_their_count_stands_in_their_place";

/// Walks `text`, the numbered lines of a case's echoes with a count in the
/// place of each run of missing ones, and returns how many lines it
/// accounts for and how many of those were dropped. Every line received
/// stands at the number that the lines and the counts ahead of it sum to.
/// The cases of a burst ask for this sum, and neither for one count of
/// every dropped line nor for a count behind the last line. Where the
/// queue's thread takes the burst's first line only with the burst under
/// way, a slot frees, and a line of the burst rides in with the count of
/// the lines dropped so far; that line can be the burst's last. Under
/// this walk and the sum, a count stands last exactly where the burst's
/// last line was dropped.
fn accounted(text: &str) -> (usize, usize) {
    let (mut at, mut dropped) = (0, 0);
    for line in text.lines() {
        let count = line
            .strip_prefix("kestrike: dropped ")
            .and_then(|rest| rest.strip_suffix(" native log lines"));
        if let Some(count) = count {
            let count: usize = count.parse().expect("a count of lines");
            assert!(count > 0, "a count of no line");
            at += count;
            dropped += count;
        } else {
            assert_eq!(line, format!("line {at}"), "the line behind {at} of them");
            at += 1;
        }
    }
    (at, dropped)
}

/// Runs the wait for the queue on a thread and reads the error stream,
/// from `unread` into the wait, for as long as that thread runs: the
/// wait's return, and not a quiet stream, tells that the queue's thread
/// has written what the queue took, a count among it. The reader then
/// takes what the pipe still holds. Returns the text behind the first
/// `full` bytes and how long the wait took. A wait that ran out its bound
/// left a count standing or a line unwritten, and the queue's thread may
/// still write behind the reader's last read. The cases put the time into
/// the message of their first assertion, so a failure there shows whether
/// the wait ran out its bound. Behind the sum each case asserts that the
/// wait returned ahead of its bound, which rejects a wait that never
/// reads the queue as settled. That assertion has a limit: a host that
/// starves the queue's thread past the bound fails the case there on
/// right code.
fn read_through_the_wait(error: &mut Unread, full: usize, unread: Duration) -> (String, Duration) {
    let wait = std::thread::spawn(|| {
        let began = Instant::now();
        super::log::written();
        began.elapsed()
    });
    std::thread::sleep(unread);
    error.read_behind(full, |_| wait.is_finished());
    let took = wait.join().expect("the wait returns");
    (error.read_until_quiet(full), took)
}

/// One echo offers more lines than any queue in front of the unread error
/// stream holds, so some are not written. The echo returns, and what the
/// reader then gets accounts for every line offered: the numbered lines in
/// their order, and for each run of missing ones a line with its count in
/// their place. Every line received stands at the number that the lines and
/// the counts ahead of it sum to. Lines offered behind the burst, one at a
/// time while the reader drains, carry the last count out.
#[test]
fn lines_past_the_queue_s_bound_are_dropped_and_their_count_stands_in_their_place() {
    crate::exact_child::run(COUNTED, CHILD, || {
        let mut error = Unread::standard_error();
        refused_start();
        let full = error.filled_behind(2);
        let burst: String = (0..OFFERED).map(|line| format!("line {line}\n")).collect();
        let began = Instant::now();
        super::env::echo(&burst);
        let took = began.elapsed();
        error.restored();
        assert!(took < LAST_LINES / 2, "the echo took {took:?}");
        let mut offered = OFFERED;
        let text = loop {
            let last = format!("line {offered}\n");
            super::env::echo(&last);
            offered += 1;
            let began = Instant::now();
            let quiet = Duration::from_millis(200);
            let text = error.read_behind(full, |text| {
                text.ends_with(&last) || began.elapsed() >= quiet
            });
            if text.ends_with(&last) {
                break text;
            }
        };
        let (at, dropped) = accounted(&text);
        assert_eq!(at, offered, "every line offered is written or counted");
        assert!(dropped > 0, "premise: the burst passed the queue's bound");
    });
}

const AT_THE_WAIT: &str = "native::log_tests::a_burst_s_count_goes_out_at_the_next_wait_for_the_queue_with_no_line_behind_it";

/// The count of a burst's dropped lines needs no later line to carry it:
/// the next wait for the queue offers it by itself, also where the queue's
/// thread has written every line the queue took. One echo passes the
/// queue's bound on the unread error stream. The reader then reads until
/// the stream is quiet, a drain on which no assertion rests. Where the
/// host lets the queue's thread run, the queue is drained as the wait
/// begins; where it holds that thread past the pause, lines are left in
/// the queue and arrive through the wait. The wait is called with nothing
/// offered behind the burst, and the reader reads through it
/// ([`read_through_the_wait`]). Either way the text then accounts for
/// every line offered, its lines in order.
///
/// The case rejects two wrong forms, each at its first assertion, since
/// the text then accounts for the taken lines alone. One is a count that
/// waits for a later line to carry it, as a wait that offers none leaves
/// it; such a wait runs out its bound where it still tests for a standing
/// count, and the assertion's message shows the time. The other is a wait
/// that returns on a settled tally ahead of its offer of the count. The
/// case rejects that one where the queue is drained as the wait begins,
/// which a pause of the host can prevent, and no other case of this file
/// rejects it. A third wrong form fails at the last assertion: a wait that
/// never reads the queue as settled writes every line and the count, and
/// returns only at its bound.
#[test]
fn a_burst_s_count_goes_out_at_the_next_wait_for_the_queue_with_no_line_behind_it() {
    crate::exact_child::run(AT_THE_WAIT, CHILD, || {
        let mut error = Unread::standard_error();
        refused_start();
        let full = error.filled_behind(2);
        let burst: String = (0..OFFERED).map(|line| format!("line {line}\n")).collect();
        super::env::echo(&burst);
        error.restored();
        error.read_until_quiet(full);
        let (text, took) = read_through_the_wait(&mut error, full, Duration::ZERO);
        let (at, dropped) = accounted(&text);
        assert_eq!(
            at, OFFERED,
            "every line offered is written or counted; the wait took {took:?}"
        );
        assert!(dropped > 0, "premise: the burst passed the queue's bound");
        assert!(
            took < LAST_LINES,
            "the wait returned at its bound, in {took:?}"
        );
    });
}

const FULL_AT_THE_WAIT: &str = "native::log_tests::a_count_the_full_queue_refuses_as_the_wait_begins_goes_out_once_the_reader_frees_a_slot";

/// The wait for the queue offers a standing count until the queue takes
/// it. One echo passes the queue's bound on the unread error stream, and
/// the wait begins with the queue still full, so its first offer of the
/// count is refused. The reader starts [`UNREAD`] into the wait and reads
/// through it ([`read_through_the_wait`]). A reader that stops at a pause
/// of the stream while the wait runs leaves the queue's thread on a full
/// pipe and the count unwritten. The text then accounts for every line
/// offered, its lines in order.
///
/// The case rejects a wait that offers the count once, as it begins: the
/// reader then gets the taken lines and no count, and the first assertion
/// fails, since the text accounts for the taken lines alone. Such a wait
/// runs out its bound where it still tests for a standing count, and the
/// assertion's message shows the time. A wait that never reads the queue
/// as settled fails at the last assertion: it writes every line and the
/// count, and returns only at its bound.
#[test]
fn a_count_the_full_queue_refuses_as_the_wait_begins_goes_out_once_the_reader_frees_a_slot() {
    crate::exact_child::run(FULL_AT_THE_WAIT, CHILD, || {
        let mut error = Unread::standard_error();
        refused_start();
        let full = error.filled_behind(2);
        let burst: String = (0..OFFERED).map(|line| format!("line {line}\n")).collect();
        super::env::echo(&burst);
        error.restored();
        let (text, took) = read_through_the_wait(&mut error, full, UNREAD);
        let (at, dropped) = accounted(&text);
        assert_eq!(
            at, OFFERED,
            "every line offered is written or counted; the wait took {took:?}"
        );
        assert!(dropped > 0, "premise: the burst passed the queue's bound");
        assert!(
            took < LAST_LINES,
            "the wait returned at its bound, in {took:?}"
        );
    });
}

/// A sink that reports each line it is given and holds the line's write
/// until the case admits it: a reader that takes one line at a time.
struct Gated {
    given: mpsc::Sender<String>,
    admitted: mpsc::Receiver<()>,
}

impl std::io::Write for Gated {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(line).into_owned();
        if self.given.send(text).is_ok() && self.admitted.recv().is_ok() {
            Ok(line.len())
        } else {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A slow reader frees one slot of the queue at a time, and a line offered
/// into that slot gets through with the count of the lines dropped ahead of
/// it: the two are one entry. Over a queue of one slot whose writer the
/// case holds at each line: the writer holds `a`, the slot holds `b`, and
/// `c` and `d` are refused, `d` together with the count of `c`, which
/// rises to two. The reader takes `a`, so the writer holds `b` and the slot
/// stands free; `e` goes into it and the writer's next write is the count
/// of two with `e` behind it. `f`, offered into the slot that write freed,
/// follows by itself.
///
/// The case rejects a queue that offers the count as an entry of its own
/// ahead of the line: the count takes each freed slot, the line behind it
/// is refused and counted, and no line gets through such a reader.
#[test]
fn a_count_rides_with_the_next_line_through_the_one_slot_a_slow_reader_frees() {
    let (given, lines) = mpsc::channel();
    let (admit, admitted) = mpsc::channel();
    let sink = Gated { given, admitted };
    let writer = Handoff::over(sink, "kestrike-log-case", 1, LINE_BYTES);
    let queue = Queue::over(writer.expect("the queue's thread starts"));
    let held = || {
        lines
            .recv_timeout(ARRIVAL)
            .expect("the writer holds a line")
    };
    let taken = || admit.send(()).expect("the writer lives");
    queue.offer(b"a\n");
    assert_eq!(held(), "a\n");
    for line in [b"b\n", b"c\n", b"d\n"] {
        queue.offer(line);
    }
    taken();
    assert_eq!(held(), "b\n");
    queue.offer(b"e\n");
    taken();
    assert_eq!(held(), "kestrike: dropped 2 native log lines\ne\n");
    queue.offer(b"f\n");
    taken();
    assert_eq!(held(), "f\n");
    taken();
}

/// A count starts a line. A line reaches a queue of one slot in two parts:
/// the writer holds `a`, the slot takes the first part, which ends no
/// line, and the last part, which holds the line feed, is refused and
/// counted. The reader takes `a`, so the slot stands free, and `e` goes
/// into it with the count ahead of it. The writer's next write behind the
/// first part is a line feed, then the count on a line of its own, then
/// `e`.
///
/// The case rejects a queue that keeps nothing of how the last entry it
/// took ended: its count stands on the first part's line, where a reader
/// that looks for the count at a line's start does not find it.
#[test]
fn a_count_behind_the_first_part_of_a_line_starts_a_line_of_its_own() {
    let (given, lines) = mpsc::channel();
    let (admit, admitted) = mpsc::channel();
    let sink = Gated { given, admitted };
    let writer = Handoff::over(sink, "kestrike-log-case", 1, LINE_BYTES);
    let queue = Queue::over(writer.expect("the queue's thread starts"));
    let held = || {
        lines
            .recv_timeout(ARRIVAL)
            .expect("the writer holds a line")
    };
    let taken = || admit.send(()).expect("the writer lives");
    queue.offer(b"a\n");
    assert_eq!(held(), "a\n");
    queue.offer(b"first part,");
    queue.offer(b" last part\n");
    taken();
    assert_eq!(held(), "first part,");
    queue.offer(b"e\n");
    taken();
    assert_eq!(held(), "\nkestrike: dropped 1 native log lines\ne\n");
    taken();
}

const BEHIND_A_PART: &str = "native::log_tests::an_echo_behind_an_unfinished_line_on_the_destination_s_stream_starts_a_line";

/// An echo's first line starts a line on the destination's stream as it
/// does on the shim's. Another writer leaves `partial` on the stream with
/// no line feed, and the echo of one line follows. The reader gets the two
/// on two lines.
///
/// The case rejects an echo that asks the stream for pending output alone:
/// the destination's stream buffers nothing, so it never has any, and the
/// echo's line is joined to the other writer's.
#[test]
fn an_echo_behind_an_unfinished_line_on_the_destination_s_stream_starts_a_line() {
    crate::exact_child::run(BEHIND_A_PART, CHILD, || {
        let mut error = Unread::standard_error();
        refused_start();
        let stream = super::log::stream().expect("premise: the start built the destination");
        // SAFETY: the destination's stream stays open, and the text is NUL-terminated.
        unsafe { libc::fputs(c"partial".as_ptr(), stream.cast()) };
        super::env::echo("first\n");
        error.restored();
        let text = error.read_behind(2 * REFUSED.len(), |text| text.ends_with("first\n"));
        assert_eq!(text, "partial\nfirst\n");
    });
}

const SPDK: &str =
    "native::log_tests::an_spdk_line_with_a_full_error_stream_returns_and_follows_the_fill";

/// SPDK logs two error lines for a transport ID whose key has no separator.
/// With the error stream full the call returns, and the reader gets both
/// lines behind the fill, in SPDK's order.
#[test]
fn an_spdk_line_with_a_full_error_stream_returns_and_follows_the_fill() {
    crate::exact_child::run(SPDK, CHILD, || {
        let mut error = Unread::standard_error();
        refused_start();
        let full = error.filled_behind(2);
        let mut id = sys::spdk_nvme_transport_id::default();
        // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
        let parsed = unsafe { sys::spdk_nvme_transport_id_parse(&raw mut id, c"traddr".as_ptr()) };
        error.restored();
        assert_ne!(parsed, 0, "premise: SPDK refuses the transport ID");
        let text = error.read_behind(full, |text| text.ends_with(REFUSED_PARSE[1]));
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        assert_eq!(lines.len(), 2, "{text:?}");
        for (line, said) in lines.iter().zip(REFUSED_PARSE) {
            assert!(line.starts_with('[') && line.ends_with(said), "{text:?}");
        }
    });
}

const TAIL: &str = "native::log_tests::a_refused_start_s_line_reaches_a_draining_error_stream_ahead_of_the_process_s_exit";

/// The variable that names, for the child of [`TAIL`], the pipe that is its
/// start's error stream.
const TAIL_STREAM: &str = "KESTRIKE_TEST_ERROR_STREAM";

/// How long a case's reader leaves a full error stream unread behind the
/// point the case names, the child's report that its start is next in
/// [`TAIL`]: longer than a refused start that waits for nothing takes to
/// return, and well inside the start's wait for its queue.
pub(super) const UNREAD: Duration = Duration::from_millis(100);

/// The child's report that the step a case names is next.
const NEXT: &str = "the case's step is next";

/// Points descriptor 2 of a child at the pipe that its parent named.
fn on_the_parent_s_pipe() {
    let named = std::env::var_os(TAIL_STREAM).expect("premise: the parent names the pipe");
    let stream = std::fs::OpenOptions::new().write(true).open(named);
    let stream = stream.expect("premise: the pipe opens");
    // SAFETY: a plain descriptor call on this child's own table; descriptor 2 is no `OwnedFd`'s.
    assert_eq!(unsafe { libc::dup2(stream.as_raw_fd(), 2) }, 2);
}

/// What a child left on the pipe that is its error stream, and how it ended.
struct Tail {
    /// The bytes that the parent put into the pipe ahead of the child.
    fill: String,
    text: String,
    status: Option<i32>,
    /// The lines on the stream that the child was started with.
    stderr: Vec<String>,
}

/// Runs the child of `case` over a pipe that the parent fills whole ahead of it where `full` holds. The parent leaves the
/// pipe unread for [`UNREAD`] behind the child's report of [`NEXT`] and then reads it to its end.
fn drained(case: &str, full: bool) -> Tail {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::exact_child::{ExactChild, Outcome};
    let base = crate::bind::fixture::temp_base();
    let root = crate::scratch::own_dir(&base, "native-log", 0o700);
    let named = root.join("error-stream");
    let name = std::ffi::CString::new(named.as_os_str().as_encoded_bytes());
    let name = name.expect("a path with no NUL byte");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let open = |options: &mut OpenOptions| {
        let opened = options.custom_flags(libc::O_NONBLOCK).open(&named);
        opened.expect("the pipe opens")
    };
    let mut read = open(OpenOptions::new().read(true));
    let mut write = open(OpenOptions::new().write(true));
    // SAFETY: a plain descriptor call on the case's own pipe.
    let size = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
    let size = usize::try_from(size).expect("premise: the pipe takes a capacity");
    let fill = "f".repeat(if full { size } else { 0 });
    if full {
        let filled = write.write(fill.as_bytes()).ok();
        assert_eq!(filled, Some(size), "premise: the fill takes the pipe whole");
        assert!(write.write(b"f").is_err(), "premise: the pipe is full");
    }
    let stream = [(TAIL_STREAM, named.as_os_str())];
    let mut child = ExactChild::spawn(case, &stream).expect("the child starts");
    let next = child.next_report(Instant::now() + CHILD);
    drop(write);
    std::thread::sleep(UNREAD);
    let began = Instant::now();
    let (mut text, mut part) = (Vec::new(), [0u8; 4096]);
    // The pipe reads as ended once the child, its last writer, is gone.
    loop {
        match read.read(&mut part) {
            Ok(0) => break,
            Ok(len) => text.extend_from_slice(&part[..len]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("the pipe's read: {error}"),
        }
        assert!(began.elapsed() < CHILD, "the pipe's writers live on");
    }
    let outcome = child.finish(Instant::now() + CHILD);
    let removed = std::fs::remove_dir_all(&root);
    let Outcome::Failed { status, stderr, .. } = outcome else {
        panic!("the child ended otherwise than by its own exit: {outcome:?}");
    };
    assert_eq!(next.as_deref(), Some(NEXT));
    removed.expect("the case's directory is removed");
    Tail {
        fill,
        text: String::from_utf8_lossy(&text).into_owned(),
        status: status.code(),
        stderr,
    }
}

/// A start that is refused says why in the native lines it produced last,
/// and a process that exits right behind the refusal has a reader that
/// still drains its error stream. The child's error stream at its start is
/// a full pipe, which its reader begins to drain [`UNREAD`] behind the
/// child's report that the start is next. The child ends itself at once
/// behind the refused start, with no exit handler run, and the reader gets
/// the start's refusal line behind the fill. A start that returns its
/// refusal with no wait for the queue has ended its process by then, with
/// the line unwritten. The fill's line, which DPDK logs ahead of any
/// start, stands on the stream the child was started with.
#[test]
fn a_refused_start_s_line_reaches_a_draining_error_stream_ahead_of_the_process_s_exit() {
    use crate::exact_child::{is_child, report};
    if is_child(TAIL) {
        let code = ops_table_filled();
        on_the_parent_s_pipe();
        report(NEXT);
        let refused = Environment::initialize(&valid()).err();
        let status = i32::from(refused != Some(EnvError::PreInit(code)));
        // SAFETY: ends the process at once; no exit handler runs.
        unsafe { libc::_exit(status) };
    }
    let tail = drained(TAIL, true);
    assert_eq!(tail.status, Some(0), "the child's own exit");
    assert_eq!(tail.stderr, [REFUSED.trim_end()], "the fill's line");
    assert_eq!(tail.text, format!("{}{REFUSED}", tail.fill));
}

const FINISHED: &str = "native::log_tests::a_finish_s_native_line_reaches_a_draining_error_stream_ahead_of_the_process_s_exit";

/// A stop ends in the environment's finish, and a process that exits
/// right behind it has a reader that still drains its error stream. The
/// child finishes a detached environment under a watchdog that does not
/// expire. Its environment finalizer has DPDK log one more line, as the
/// native cleanup logs its own there, so the disarm alone stands between
/// that line and the finish's return, and the child ends itself at once
/// behind the return. The reader gets all three refusal lines.
#[test]
fn a_finish_s_native_line_reaches_a_draining_error_stream_ahead_of_the_process_s_exit() {
    use std::sync::Arc;

    use super::env::Finalizer;
    use crate::exact_child::{ExactChild, Outcome, is_child};
    use crate::native::registration_tests::Recorder;
    use crate::native::watchdog_tests::scripted;
    if is_child(FINISHED) {
        refused_start();
        let (watchdog, _deadline) = scripted(Arc::new(Recorder::new()));
        let finished = Environment::detached().finish_with(&watchdog, |finalizer| {
            if finalizer == Finalizer::Environment {
                assert!(mempool::register().is_err(), "premise: DPDK logs a line");
            }
        });
        assert!(finished.is_ok(), "premise: the finish ran to its end");
        // SAFETY: ends the process at once; no exit handler runs.
        unsafe { libc::_exit(0) };
    }
    let child = ExactChild::spawn(FINISHED, &[]).expect("the child starts");
    let outcome = child.finish(Instant::now() + CHILD);
    let Outcome::Failed { status, stderr, .. } = outcome else {
        panic!("the child ended otherwise than by its own exit: {outcome:?}");
    };
    assert_eq!(status.code(), Some(0), "the child's own exit");
    let line = REFUSED.trim_end();
    assert_eq!(stderr, [line, line, line]);
}

const LEAVES: &str =
    "native::log_tests::a_process_that_leaves_gives_a_draining_error_stream_its_last_native_line";

/// A process that leaves a device in reach ends with no exit handler run, and the native libraries' lines have a queue
/// of their own that no other line of the process waits for. The child fills its error stream, logs its last native
/// line, which the queue then holds, and leaves. Rejects an end that waits for nothing, which loses that line.
#[test]
fn a_process_that_leaves_gives_a_draining_error_stream_its_last_native_line() {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::exact_child::{is_child, report};
    if is_child(LEAVES) {
        on_the_parent_s_pipe();
        refused_start();
        let named = std::env::var_os(TAIL_STREAM).expect("premise: the parent names the pipe");
        let mut filling = std::fs::OpenOptions::new();
        filling.write(true).custom_flags(libc::O_NONBLOCK);
        let mut filling = filling.open(named).expect("premise: the pipe opens");
        while filling.write(b"f").is_ok() {}
        assert!(mempool::register().is_err(), "premise: DPDK logs a line");
        report(NEXT);
        super::leave(13);
    }
    let tail = drained(LEAVES, false);
    assert_eq!(tail.status, Some(13), "the child's own exit");
    assert!(tail.stderr.is_empty(), "{:?}", tail.stderr);
    let last = format!("f{REFUSED}");
    assert!(
        tail.text.ends_with(&last),
        "{:?}",
        tail.text.trim_end_matches('f')
    );
}

/// Writes `line` to the destination's stream as a native library does, through the C library, whose write
/// reaches the stream's hook on the calling thread. It asks the allocator for nothing itself.
#[cfg(all(debug_assertions, not(loom)))]
fn logged(line: &str) {
    let stream = super::log::stream().map(|stream| stream.cast::<libc::FILE>());
    let stream = stream.expect("premise: the destination stands");
    // SAFETY: the destination's stream stays open for the process, and `line` is `line.len()` readable bytes.
    let taken = unsafe { libc::fwrite(line.as_ptr().cast(), 1, line.len(), stream) };
    assert_eq!(taken, line.len(), "premise: the stream takes every write");
}

/// Whether the thread of this process that is named `name` stands inside a `write`: the system call that
/// the kernel shows it in.
#[cfg(all(debug_assertions, not(loom)))]
fn in_a_write(name: &str) -> bool {
    let stands = |task: std::fs::DirEntry| {
        let read = |file| std::fs::read_to_string(task.path().join(file)).unwrap_or_default();
        let call = read("syscall");
        let call = call
            .split_whitespace()
            .next()
            .and_then(|call| call.parse().ok());
        read("comm").trim_end() == name && call == Some(libc::SYS_write)
    };
    let mut tasks = std::fs::read_dir("/proc/self/task").expect("premise: the tasks are listed");
    tasks.any(|task| task.is_ok_and(stands))
}

/// Whether every thread of the process but the calling one sleeps: its state in `/proc/self/task/<id>/stat`
/// reads `S`. A sleeping thread is not shown ready by this: it can sleep ahead of an allocation. A child that
/// is about to refuse every allocation holds the harness's own thread to it, which waits for the case from
/// before the case began and which the case cannot ask; the threads a case knows say where they stand.
#[cfg(all(debug_assertions, not(loom)))]
pub(super) fn the_other_threads_sleep() -> bool {
    let own = std::fs::read_link("/proc/thread-self").expect("premise: the thread's own entry");
    let own = own.file_name().map(std::ffi::OsStr::to_owned);
    let sleeps = |task: std::fs::DirEntry| {
        let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else {
            return true;
        };
        let state = stat.rsplit_once(") ").map(|(_, state)| state);
        state.is_some_and(|state| state.starts_with('S'))
    };
    let mut tasks = std::fs::read_dir("/proc/self/task").expect("premise: the tasks are listed");
    tasks.all(|task| task.is_ok_and(|task| Some(task.file_name()) == own || sleeps(task)))
}

/// Sets up the process's destination over an error stream that takes no byte and holds the destination's
/// own thread inside the write of a first line, `line 0`: from here that thread does nothing until the
/// stream's reader takes what the pipe holds. A case that is about to refuse every allocation of its process
/// so knows where the thread stands; one that only sleeps, as at its first wait for a line, can still
/// allocate. Every other thread sleeps as the call returns. Returns the stream and the count of bytes that
/// fill it.
#[cfg(all(debug_assertions, not(loom)))]
pub(super) fn held_destination() -> (Unread, usize) {
    let error = Unread::standard_error();
    let installed = super::log::install();
    // The stream is read ahead of the fill: a premise that fails behind it would write its message to a
    // descriptor that takes no byte.
    let stream = super::log::stream().is_some();
    if installed.is_err() || !stream {
        error.restored();
    }
    assert_eq!(installed, Ok(()), "premise: the destination is set up");
    assert!(stream, "premise: the destination's stream stands");
    let full = error.filled_behind(0);
    logged("line 0\n");
    let stands =
        super::hosted_tests::reaches(|| in_a_write("kestrike-log") && the_other_threads_sleep());
    if !stands {
        error.restored();
    }
    assert!(
        stands,
        "premise: the destination's thread stands in a write"
    );
    (error, full)
}

/// A native line whose copy for the queue gets no memory is dropped, and its count stands in its place
/// ahead of the next line. The line reaches the real hook of the installed destination, on the thread that
/// logs it, while the test allocator refuses every allocation of the process.
///
/// The case rejects a hook that copies a line through a call that cannot fail: the refusal ends the child
/// there.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_line_that_gets_no_memory_is_dropped_and_its_count_stands_in_its_place() {
    const ID: &str = "native::log_tests::a_line_that_gets_no_memory_is_dropped_and_its_count_stands_in_its_place";
    crate::exact_child::run(ID, CHILD, || {
        let (mut error, full) = held_destination();
        crate::instrument::refuse_every(true);
        logged("line 1\n");
        crate::instrument::refuse_every(false);
        error.restored();
        super::env::echo("line 2\n");
        let text = error.read_behind(full, |text| text.ends_with("line 2\n"));
        assert_eq!(
            text,
            "line 0\nkestrike: dropped 1 native log lines\nline 2\n"
        );
    });
}

/// A native line behind a dropped one, which gets no memory itself, is dropped with it: the count that
/// stands is written into the hook's own frame and rises by one, to the exact count of the two lines, and
/// goes out ahead of the next line. The queue holds no line as the two arrive, so each finds a free slot
/// and is lost for want of memory alone. Both reach the real hook of the installed destination while the
/// test allocator refuses every allocation of the process.
///
/// The case rejects a count that is formatted through the allocator, and an entry of count and line that is
/// grown through it: the refusal ends the child there. It rejects a hook that makes its copy by a call that
/// cannot fail behind a look for a free slot, which a full queue would hide, and a count that loses or
/// doubles a line.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_line_behind_dropped_ones_that_gets_no_memory_is_counted_with_them() {
    const ID: &str =
        "native::log_tests::a_line_behind_dropped_ones_that_gets_no_memory_is_counted_with_them";
    crate::exact_child::run(ID, CHILD, || {
        let (mut error, full) = held_destination();
        crate::instrument::refuse_every(true);
        logged("line 1\n");
        logged("line 2\n");
        crate::instrument::refuse_every(false);
        error.restored();
        super::env::echo("line 3\n");
        let text = error.read_behind(full, |text| text.ends_with("line 3\n"));
        assert_eq!(
            text,
            "line 0\nkestrike: dropped 2 native log lines\nline 3\n"
        );
    });
}

/// A native line behind a burst past the queue's bound, which gets no memory itself, is dropped with the
/// burst's lines: every line offered is written or counted. The burst leaves a count standing and the
/// queue full, with memory to be had; the next line then reaches the real hook of the installed
/// destination while the test allocator refuses every allocation of the process.
///
/// The case rejects a count that is formatted through the allocator behind a full queue, and an account
/// that loses a line between the burst and the refusal. The line would be lost here with memory to be had
/// as well: the case of the free slot holds the loss for want of memory alone.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_line_behind_a_burst_past_the_queue_s_bound_that_gets_no_memory_is_counted_with_it() {
    const ID: &str = "native::log_tests::a_line_behind_a_burst_past_the_queue_s_bound_that_gets_no_memory_is_counted_with_it";
    crate::exact_child::run(ID, CHILD, || {
        let (mut error, full) = held_destination();
        let burst: String = (1..=OFFERED).map(|line| format!("line {line}\n")).collect();
        super::env::echo(&burst);
        let refused = format!("line {}\n", OFFERED + 1);
        crate::instrument::refuse_every(true);
        logged(&refused);
        crate::instrument::refuse_every(false);
        error.restored();
        let mut offered = OFFERED + 2;
        let text = loop {
            let last = format!("line {offered}\n");
            super::env::echo(&last);
            offered += 1;
            let began = Instant::now();
            let quiet = Duration::from_millis(200);
            let text = error.read_behind(full, |text| {
                text.ends_with(&last) || began.elapsed() >= quiet
            });
            if text.ends_with(&last) {
                break text;
            }
        };
        let (at, dropped) = accounted(&text);
        assert_eq!(at, offered, "every line offered is written or counted");
        assert!(dropped > 0, "premise: the burst passed the queue's bound");
    });
}

/// A count that goes alone, with no line behind it, stands while its own entry gets no memory and goes out
/// once it gets some, with the count it had: the wait for the queue offers it at each look while the test
/// allocator refuses every allocation of the process, and again with the refusal lifted. The first wait's
/// offers are read where that wait returns, by the refusals its thread met.
///
/// The case rejects a count whose entry is made by a call that cannot fail, which ends the child at the
/// wait's first look, a count that a refused offer raises or clears, and a wait that offers no count while
/// memory is short.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_count_that_goes_alone_stands_while_it_gets_no_memory_and_goes_out_exact() {
    const ID: &str = "native::log_tests::a_count_that_goes_alone_stands_while_it_gets_no_memory_and_goes_out_exact";
    crate::exact_child::run(ID, CHILD, || {
        let (mut error, full) = held_destination();
        crate::instrument::refuse_every(true);
        logged("line 1\n");
        let refused = crate::instrument::refusals();
        super::log::written();
        let offered = crate::instrument::refusals() - refused;
        crate::instrument::refuse_every(false);
        error.restored();
        assert!(
            offered > 0,
            "the first wait offered the count, and its entry got no memory"
        );
        // The count is offered again, with memory to be had, and its line waits for the stream's reader.
        super::log::written();
        let count = "kestrike: dropped 1 native log lines\n";
        let text = error.read_behind(full, |text| text.ends_with(count));
        assert_eq!(text, format!("line 0\n{count}"));
    });
}

/// A count of dropped lines goes out where another thread holds the stream's lock as the last wait begins
/// and frees it inside the wait's bound. A line's copy was refused with room in the queue, so the count
/// stands; the holder keeps the lock for a quarter of the bound; the wait finds the lock held, tries again
/// at its later looks, and the queue takes the count.
///
/// The case rejects a last wait that tries the lock once and gives the count up where it finds it held.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_count_goes_out_where_the_stream_s_lock_is_freed_inside_the_last_wait_s_bound() {
    const ID: &str = "native::log_tests::a_count_goes_out_where_the_stream_s_lock_is_freed_inside_the_last_wait_s_bound";
    crate::exact_child::run(ID, CHILD, || {
        let (mut error, full) = held_destination();
        let stream = super::log::stream().map(|stream| stream as usize);
        crate::instrument::refuse_every(true);
        let refused = crate::instrument::refusals();
        logged("line 1\n");
        let dropped = crate::instrument::refusals() - refused;
        crate::instrument::refuse_every(false);
        let (holds, held) = mpsc::channel();
        let holder = std::thread::spawn(move || {
            let stream = stream.expect("premise: the destination stands") as *mut libc::FILE;
            // SAFETY: the destination's stream stays open for the process.
            let locked = unsafe { super::env::Locked::new(stream) };
            let _ = holds.send(());
            std::thread::sleep(LAST_LINES / 4);
            drop(locked);
        });
        let held = held.recv_timeout(CHILD).is_ok();
        if !(held && dropped == 1) {
            error.restored();
        }
        assert_eq!(dropped, 1, "premise: the line's copy got no memory");
        assert!(held, "premise: the holder has the stream's lock");
        super::log::written();
        error.restored();
        holder.join().expect("the holder's thread");
        let count = "kestrike: dropped 1 native log lines\n";
        let text = error.read_behind(full, |text| text.ends_with(count));
        assert_eq!(text, format!("line 0\n{count}"));
    });
}

/// A process leaves with its status, inside the bound of its last wait, while another thread holds the
/// lock of the native libraries' stream inside a write that does not return, and while it can get no
/// memory. A line's copy was refused with room in the queue, so a count stands as the wait begins. The wait
/// tries the lock at each look, never has it, and returns at its bound with the count unwritten.
///
/// The case rejects a last wait that waits for the stream's lock: the child then never leaves, and the
/// case ends at its own bound.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_process_leaves_inside_its_bound_while_a_write_that_does_not_return_holds_the_stream_s_lock() {
    use std::io::Write;

    use crate::exact_child::{ExactChild, Outcome, is_child};
    const ID: &str = "native::log_tests::a_process_leaves_inside_its_bound_while_a_write_that_does_not_return_holds_the_stream_s_lock";
    /// The case's own bound on its child, some times the last wait's.
    const BOUND: Duration = Duration::from_secs(20);
    if is_child(ID) {
        let (error, _) = held_destination();
        let stream = super::log::stream().map(|stream| stream as usize);
        // The holder's write goes to a pipe of the case's own that takes not one byte more.
        let (_unread, mut full) = std::io::pipe().expect("premise: a pipe");
        let fd = full.as_raw_fd();
        // SAFETY: `fd` is the open descriptor of `full`, and each call reads or sets its status flags alone.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        // SAFETY: as above.
        unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        while full.write(&[b'.'; 4096]).is_ok() || full.write(b".").is_ok() {}
        // SAFETY: as above.
        unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
        let holder = std::thread::Builder::new().name("lock-holder".to_owned());
        let holder = holder.spawn(move || {
            std::thread::park();
            let stream = stream.expect("premise: the destination stands") as *mut libc::FILE;
            // SAFETY: the destination's stream stays open for the process.
            let _locked = unsafe { super::env::Locked::new(stream) };
            let _ = full.write(b".");
        });
        let holder = holder.expect("premise: the holder starts");
        crate::instrument::refuse_every(true);
        let refused = crate::instrument::refusals();
        logged("line 1\n");
        let dropped = crate::instrument::refusals() - refused;
        crate::instrument::refuse_every(false);
        holder.thread().unpark();
        let stands = super::hosted_tests::reaches(|| in_a_write("lock-holder"));
        if !(stands && dropped == 1) {
            error.restored();
        }
        assert_eq!(dropped, 1, "premise: the line's copy got no memory");
        assert!(
            stands,
            "premise: the holder stands in a write under the lock"
        );
        crate::instrument::refuse_every(true);
        super::leave(13);
    }
    let child = ExactChild::spawn(ID, &[]).expect("the child starts");
    let outcome = child.finish(Instant::now() + BOUND);
    let Outcome::Failed { status, .. } = &outcome else {
        panic!("the child ended otherwise than by its own exit: {outcome:?}");
    };
    assert_eq!(status.code(), Some(13), "{outcome:?}");
}
