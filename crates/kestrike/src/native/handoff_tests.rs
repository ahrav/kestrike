use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{Handoff, Tally, UNFINISHED, ignore_write_signals};
use crate::net::serving::Serving;

/// The longest a case waits for another thread or for its child.
pub(crate) const DEADLINE: Duration = Duration::from_secs(60);

/// A sink that keeps what it is given, for a case to read behind the handoff's end.
#[derive(Clone, Default)]
pub(crate) struct Kept(Arc<Mutex<Vec<u8>>>);

impl Kept {
    pub(crate) fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8(bytes.clone()).expect("the lines are text")
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A sink whose every write reports that it began and then waits for the case's word: `true` takes the bytes
/// and `false` refuses them. A case that drops its end lets every later write through, and so does a word
/// that has not come at the case's deadline: a call under test that waited for the sink then returns, and the
/// case fails at its next assertion.
pub(crate) struct Gated {
    began: Sender<()>,
    word: Receiver<bool>,
    kept: Kept,
}

pub(crate) fn gated() -> (Gated, Receiver<()>, Sender<bool>, Kept) {
    let ((began, begun), (say, word)) = (mpsc::channel(), mpsc::channel());
    let kept = Kept::default();
    let sink = Gated {
        began,
        word,
        kept: kept.clone(),
    };
    (sink, begun, say, kept)
}

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let _ = self.began.send(());
        match self.word.recv_timeout(DEADLINE) {
            Ok(false) => Err(io::ErrorKind::StorageFull.into()),
            Ok(true) | Err(_) => self.kept.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A sink whose thread says where it stands and then asks the allocator for nothing: each write sets
/// `stands` and waits for a byte of the gate, or for the gate's end, ahead of passing its bytes to the
/// stream. The wait is a read of a pipe. A case that is about to refuse every allocation of its process
/// offers one line, reads `stands` set, and so knows the handoff's drain thread inside a write for as long as
/// it keeps the gate: a thread that sleeps elsewhere, as at its first wait for a line, can still allocate.
pub(crate) struct Held {
    stands: Arc<AtomicBool>,
    gate: File,
    stream: File,
}

/// A [`Held`] sink, the flag its writing thread sets, the gate's write end, whose drop lets every write
/// through, and the read end of the stream the sink writes to.
pub(crate) fn held() -> (Held, Arc<AtomicBool>, File, File) {
    let pipe = || {
        let (read, write) = io::pipe().expect("a pipe");
        (
            File::from(std::os::fd::OwnedFd::from(read)),
            File::from(std::os::fd::OwnedFd::from(write)),
        )
    };
    let ((gate, opened), (written, stream)) = (pipe(), pipe());
    let stands = Arc::new(AtomicBool::new(false));
    let sink = Held {
        stands: Arc::clone(&stands),
        gate,
        stream,
    };
    (sink, stands, opened, written)
}

impl Write for Held {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.stands.store(true, Ordering::SeqCst);
        // A read that a signal interrupts is made again: the write waits for the gate and for nothing else.
        while let Err(error) = self.gate.read(&mut [0]) {
            if error.kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
        self.stream.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn tally(taken: u64, refused: u64, written: u64, failed: u64) -> Tally {
    Tally {
        taken,
        refused,
        written,
        failed,
    }
}

/// Lines offered through the handoff and through a shared borrow of it reach the sink whole, in the order
/// they were taken, and the tally counts each as taken and as written.
#[test]
fn lines_are_taken_whole_and_written_whole_in_the_order_taken() {
    let kept = Kept::default();
    let mut handoff = Handoff::over(kept.clone(), "handoff-case-order", 4, 64).unwrap();
    assert_eq!(handoff.write(b"open one\n").unwrap(), 9);
    let (mut record, mut sink) = (&handoff, &handoff);
    assert_eq!(record.write(b"record two\n").unwrap(), 11);
    assert_eq!(sink.write(b"sink three\n").unwrap(), 11);
    assert!(sink.flush().is_ok());
    let ended = handoff.finish(DEADLINE);
    assert_eq!(ended, tally(3, 0, 3, 0));
    assert!(ended.whole());
    assert_eq!(kept.text(), "open one\nrecord two\nsink three\n");
}

/// A line that finds the queue full is refused whole, and the offer returns while the sink still holds an
/// earlier write: the call waits for no reader. The lines taken ahead of it reach the sink once it takes them.
#[test]
fn a_line_that_finds_the_queue_full_is_refused_whole_while_the_sink_holds_a_write() {
    let (sink, begun, say, kept) = gated();
    let mut handoff = Handoff::over(sink, "handoff-case-full", 2, 64).unwrap();
    handoff.write_all(b"first\n").unwrap();
    // The drain thread took the first line out of the queue and stands inside its write.
    begun.recv_timeout(DEADLINE).expect("the first write began");
    handoff.write_all(b"second\n").unwrap();
    handoff.write_all(b"third\n").unwrap();
    let refused = handoff.write(b"fourth\n").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::WouldBlock);
    // `write_all` offers a refused line no second time: the refusal is no `Interrupted`.
    let refused = handoff.write_all(b"fifth\n").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::WouldBlock);
    assert_eq!(handoff.tally(), tally(3, 2, 0, 0));
    assert_eq!(kept.text(), "", "the sink still holds its first write");
    drop(say);
    let ended = handoff.finish(DEADLINE);
    assert_eq!(ended, tally(3, 2, 3, 0));
    assert!(!ended.whole());
    assert_eq!(kept.text(), "first\nsecond\nthird\n");
}

/// An empty line and a line longer than the handoff's bound are refused whole, and nothing of either reaches
/// the sink; a line of the bound's length is taken.
#[test]
fn an_empty_line_and_a_line_past_the_bound_are_refused_whole() {
    let kept = Kept::default();
    let mut handoff = Handoff::over(kept.clone(), "handoff-case-bound", 4, 8).unwrap();
    for line in [&b""[..], b"12345678\n"] {
        let refused = handoff.write(line).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    }
    assert_eq!(handoff.write(b"1234567\n").unwrap(), 8);
    assert_eq!(handoff.finish(DEADLINE), tally(1, 2, 1, 0));
    assert_eq!(kept.text(), "1234567\n");
}

/// A line whose copy for the queue gets no memory is refused whole and counted as refused, and the handoff
/// goes on: the next line is taken and written. In a child process of the case's own, the calling thread's
/// next allocation is refused just ahead of the offer, and the refusal fired inside it.
///
/// The case rejects a copy that is asked of the allocator by a call that cannot fail, which ends the child
/// at the refusal.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_line_whose_copy_gets_no_memory_is_refused_and_counted_and_the_next_line_is_written() {
    use crate::instrument::{refusals, refuse_next};
    const ID: &str = "native::handoff::tests::a_line_whose_copy_gets_no_memory_is_refused_and_counted_and_the_next_line_is_written";
    crate::exact_child::run(ID, DEADLINE, || {
        let kept = Kept::default();
        let mut handoff = Handoff::over(kept.clone(), "handoff-case-copy", 4, 64).unwrap();
        let fired = refusals();
        refuse_next();
        let refused = handoff.write(b"no memory\n").map_err(|error| error.kind());
        assert_eq!(
            refusals(),
            fired + 1,
            "the premise: the copy met the refusal"
        );
        assert_eq!(refused, Err(io::ErrorKind::OutOfMemory));
        assert_eq!(handoff.tally(), tally(0, 1, 0, 0));
        assert_eq!(handoff.write(b"memory\n").unwrap(), 7);
        assert_eq!(handoff.finish(DEADLINE), tally(1, 1, 1, 0));
        assert_eq!(kept.text(), "memory\n");
    });
}

/// A name that holds a NUL byte, which the standard library's thread builder panics on, is refused as an
/// invalid input ahead of the thread's start.
#[test]
fn a_drain_thread_s_name_with_a_nul_byte_is_refused_as_an_invalid_input() {
    let refused = Handoff::over(Kept::default(), "handoff\0case", 4, 64).err();
    let refused = refused.expect("the name is refused");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
}

/// A line the sink refuses is counted as failed and offered to it no second time, and the line behind it is
/// written.
#[test]
fn a_line_the_sink_refuses_is_counted_failed_and_the_next_line_is_written() {
    let (sink, begun, say, kept) = gated();
    let mut handoff = Handoff::over(sink, "handoff-case-failed", 4, 64).unwrap();
    handoff.write_all(b"lost\n").unwrap();
    handoff.write_all(b"kept\n").unwrap();
    begun.recv_timeout(DEADLINE).expect("the first write began");
    say.send(false).unwrap();
    say.send(true).unwrap();
    let ended = handoff.finish(DEADLINE);
    assert_eq!(ended, tally(2, 0, 1, 1));
    assert!(!ended.whole());
    assert_eq!(kept.text(), "kept\n");
}

/// A sink that takes the first `part` bytes of its first write, refuses its second write and takes every
/// later one whole.
struct Parted {
    part: usize,
    writes: usize,
    kept: Kept,
}

impl Write for Parted {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        match self.writes {
            1 => self.kept.write(&bytes[..self.part]),
            2 => Err(io::ErrorKind::StorageFull.into()),
            _ => self.kept.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A line the sink takes a part of and then refuses is counted failed, and no later line is written behind
/// the part: the line taken behind it reaches the sink in no byte and is counted failed, so the sink holds
/// the part alone, where a drain thread that wrote on would leave the next line joined to it and count that
/// line as written. A line the sink refuses in its first byte keeps the next line written, as
/// `a_line_the_sink_refuses_is_counted_failed_and_the_next_line_is_written` holds.
#[test]
fn no_line_is_written_behind_a_line_the_sink_took_a_part_of() {
    let kept = Kept::default();
    let sink = Parted {
        part: 4,
        writes: 0,
        kept: kept.clone(),
    };
    let mut handoff = Handoff::over(sink, "handoff-case-part", 4, 64).unwrap();
    handoff.write_all(b"torn line\n").unwrap();
    handoff.write_all(b"next\n").unwrap();
    let ended = handoff.finish(DEADLINE);
    assert_eq!(ended, tally(2, 0, 0, 2));
    assert_eq!(kept.text(), "torn");
}

/// A handoff that ends while its sink holds a write returns behind its bound with the taken lines unwritten
/// and keeps the drain thread's handle; once the sink lets the write go, the thread ends and its handle is
/// joined. The case runs in a process of its own: the list of kept handles is the process's, and a handoff
/// of another case can add to it.
#[test]
fn a_handoff_that_ends_inside_a_held_write_returns_behind_its_bound_and_keeps_its_thread() {
    crate::exact_child::run(
        "native::handoff::tests::a_handoff_that_ends_inside_a_held_write_returns_behind_its_bound_and_keeps_its_thread",
        3 * DEADLINE,
        || {
            let (sink, begun, say, kept) = gated();
            let mut handoff = Handoff::over(sink, "handoff-case-held", 4, 64).unwrap();
            handoff.write_all(b"held\n").unwrap();
            handoff.write_all(b"queued\n").unwrap();
            begun.recv_timeout(DEADLINE).expect("the first write began");
            let ended = handoff.finish(Duration::from_millis(20));
            assert_eq!(ended, tally(2, 0, 0, 0));
            assert!(!ended.whole());
            assert_eq!(UNFINISHED.unfinished(), 1, "the thread's handle is kept");
            drop(say);
            let waiting = Instant::now();
            while UNFINISHED.unfinished() != 0 {
                assert!(waiting.elapsed() < DEADLINE, "the released thread ended");
                std::thread::sleep(Duration::from_millis(2));
            }
            UNFINISHED.join_finished(kept_threads::forget_payload);
            assert_eq!(kept.text(), "held\nqueued\n");
        },
    );
}

/// The child case's test ID, which a parent case starts in a process of its own.
const CHILD: &str = "native::handoff::tests::a_handoff_child";
/// The arguments a parent case starts the child case under, and the only ones it runs a scenario under.
const ALONE: [&str; 4] = ["--exact", CHILD, "--nocapture", "--test-threads=1"];
/// Names the child's scenario; a run with no scenario makes the child case return at once.
const SCENARIO: &str = "KESTRIKE_HANDOFF_SCENARIO";
/// Opens each line the child reports on its standard error.
const PREFIX: &str = "handoff: ";
/// The exit status of a child that reached its own deadline.
const LATE: i32 = 75;
/// The exit status of a child whose scenario panicked.
const PANICKED: i32 = 70;
/// The exit status of a child whose handoff refused a line otherwise than for its full queue.
const UNARMED: i32 = 65;
/// The three signals [`ignore_write_signals`] sets ignored.
const SIGNALS: [libc::c_int; 3] = [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU];

/// A line of 200 bytes with its line feed, which a pipe takes whole or not at all.
fn line() -> Vec<u8> {
    let mut line = vec![b'x'; 199];
    line.push(b'\n');
    line
}

/// A duplicate of the process's standard output that the caller owns.
fn standard_output() -> File {
    let out = io::stdout().as_fd().try_clone_to_owned();
    File::from(out.expect("standard output duplicates"))
}

fn report(ended: Tally, rest: &str) {
    let Tally {
        taken,
        refused,
        written,
        failed,
    } = ended;
    eprintln!(
        "{PREFIX}ended taken={taken} refused={refused} written={written} failed={failed}{rest}"
    );
}

/// The child of the process cases: it runs the scenario its environment names over a handoff in front of its
/// own standard output and ends the process with the scenario's status, so no line of the test harness
/// follows the scenario's writes. It runs a scenario only as the lone case of its process, under the
/// arguments a parent case starts it with: a run of the library's cases that inherited the scenario's
/// variable returns here at once. A scenario that panics ends the process with a status of its own, ahead of
/// any line the harness would write for it.
#[test]
fn a_handoff_child() {
    if !std::env::args().skip(1).eq(ALONE) {
        return;
    }
    let Ok(scenario) = std::env::var(SCENARIO) else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(DEADLINE);
        std::process::exit(LATE);
    });
    let status = std::panic::catch_unwind(|| match scenario.as_str() {
        "pipe" => piped(),
        "limit" => limited(true, true),
        "limit-default" => limited(false, true),
        "limit-plain" => limited(false, false),
        _ => 64,
    });
    std::process::exit(status.unwrap_or(PANICKED));
}

/// Fills the unread pipe behind standard output until the handoff refuses every line for its full queue,
/// reports that it is armed, sends itself its stop request and ends the handoff behind a bound of 50 ms.
fn piped() -> i32 {
    ignore_write_signals().expect("the signals' dispositions");
    let stop = Serving::try_installed().expect("the stop request's guard");
    let mut handoff = Handoff::over(standard_output(), "handoff-child", 4, 256).unwrap();
    let line = line();
    let full = |offered: &io::Result<usize>| matches!(offered, Err(refused) if refused.kind() == io::ErrorKind::WouldBlock);
    let (mut longest, mut refusing) = (Duration::ZERO, None::<Instant>);
    loop {
        let offering = Instant::now();
        let offered = handoff.write(&line);
        longest = longest.max(offering.elapsed());
        if offered.is_ok() {
            refusing = None;
            continue;
        }
        if !full(&offered) {
            return UNARMED;
        }
        // The drain thread stands inside a write the full pipe holds once the refusals last.
        let since = *refusing.get_or_insert(offering);
        if offering - since > Duration::from_millis(300) {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("{PREFIX}armed");
    // The stop request comes from the process itself, so no other process signals this one by its number.
    // SAFETY: `getpid` names the calling process, and `SIGTERM` meets the guard's handler.
    assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGTERM) }, 0);
    while !Serving::requested() {
        std::thread::sleep(Duration::from_millis(2));
    }
    let ending = Instant::now();
    let refused = full(&handoff.write(&line));
    let ended = handoff.finish(Duration::from_millis(50));
    let (longest, ending) = (longest.as_millis(), ending.elapsed().as_millis());
    drop(stop);
    report(
        ended,
        &format!(" longest_ms={longest} ending_ms={ending} last_refused={refused}"),
    );
    0
}

/// The action of `signal` as the kernel holds it.
fn disposition(signal: libc::c_int) -> libc::sighandler_t {
    // SAFETY: all-zero bytes are a valid `sigaction` for the call to fill, and a null new action changes
    // nothing.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut action), 0);
        action.sa_sigaction
    }
}

/// Sets the soft file size limit to the size standard output's file has and writes one line at it. Every arm
/// starts from the default action of the three signals, with `SIGXFSZ` open on the scenario's thread and on
/// every thread it starts, whatever dispositions and mask the child inherited. With `ignored` the three
/// signals are then ignored and each disposition is read back; without it the process leaves no core file
/// behind a signal that ends it. With `handoff` the line goes through a handoff, which is ended and
/// reported; without it the scenario's own thread writes the line to the file.
fn limited(ignored: bool, handoff: bool) -> i32 {
    for signal in SIGNALS {
        // SAFETY: `SIG_DFL` selects the default action, and the call changes the disposition of `signal` alone.
        let set = unsafe { libc::signal(signal, libc::SIG_DFL) };
        assert_ne!(set, libc::SIG_ERR, "the default action of signal {signal}");
    }
    let open = crate::net::serving::only(libc::SIGXFSZ);
    // SAFETY: `open` is an initialized set and a null old mask is valid.
    let opened = unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut()) };
    assert_eq!(opened, 0, "`SIGXFSZ` is open on the scenario's thread");
    if ignored {
        ignore_write_signals().expect("the signals' dispositions");
        for signal in SIGNALS {
            assert_eq!(disposition(signal), libc::SIG_IGN, "signal {signal}");
        }
    } else {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `none` is a valid limit for the call to read.
        let set = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) };
        assert_eq!(set, 0, "the process writes no core file");
    }
    let out = standard_output();
    let size = out.metadata().expect("the file's size").len();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the limit the first call reads and the second sets, which lowers
    // the soft limit alone.
    let (read, set) = unsafe {
        let read = libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit);
        limit.rlim_cur = size;
        (read, libc::setrlimit(libc::RLIMIT_FSIZE, &limit))
    };
    assert_eq!((read, set), (0, 0), "the soft file size limit is set");
    if !handoff {
        // The control: the scenario's own thread writes at the limit, under the signal's default action.
        let mut out = out;
        let wrote = out.write(&line());
        eprintln!("{PREFIX}plain {wrote:?}");
        return 0;
    }
    let mut handoff = Handoff::over(out, "handoff-child", 4, 256).unwrap();
    handoff.write_all(&line()).unwrap();
    report(handoff.finish(DEADLINE), "");
    0
}

/// Starts the child case in `scenario` with `out` as its standard output and its standard error piped to the
/// caller.
fn spawn(scenario: &str, out: Stdio) -> Child {
    let spawning = crate::bind::fixture::spawn_quiet();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(ALONE)
        .env(SCENARIO, scenario)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(spawning);
    child
}

/// The text behind [`PREFIX`] of the child's next report that begins with `word`, read from its standard
/// error. The child ends at its own deadline, which ends the read.
fn reported(errors: &mut impl BufRead, word: &str) -> String {
    let mut line = String::new();
    loop {
        line.clear();
        let read = errors.read_line(&mut line).expect("the child's report");
        assert_ne!(read, 0, "the child ended ahead of its report `{word}`");
        if let Some((_, said)) = line.split_once(PREFIX)
            && said.starts_with(word)
        {
            return said.trim_end().to_owned();
        }
    }
}

/// The number behind `name=` in a child's report.
fn field(report: &str, name: &str) -> u64 {
    let value = report
        .split(' ')
        .find_map(|word| word.strip_prefix(name)?.strip_prefix('='));
    value
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("{name} in `{report}`"))
}

/// Reaps `child` and reads what is left of its standard error.
fn reaped(mut child: Child, mut errors: impl Read) -> ExitStatus {
    let mut rest = String::new();
    let _ = errors.read_to_string(&mut rest);
    child.wait().expect("the child is reaped")
}

/// A process whose standard output is a pipe nobody reads fills it through its handoff, and each offer still
/// returns: the lines the full pipe cannot take are refused. On its stop request, which it sends itself once
/// it is armed, the process offers one more line, which is refused for the full queue, ends the handoff
/// behind its bound with taken lines unwritten, and exits 0 inside its deadline while the drain thread still
/// stands in its write.
#[test]
fn a_child_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_inside_its_deadline() {
    let mut child = spawn("pipe", Stdio::piped());
    // The read end stays open and unread until the child has ended.
    let unread = child.stdout.take().expect("the pipe's read end");
    let mut errors = BufReader::new(child.stderr.take().expect("the child's standard error"));
    reported(&mut errors, "armed");
    let ended = reported(&mut errors, "ended");
    let status = reaped(child, errors);
    drop(unread);
    assert_eq!(status.code(), Some(0), "{ended}");
    let (taken, written) = (field(&ended, "taken"), field(&ended, "written"));
    assert!(written < taken, "the full pipe holds a taken line: {ended}");
    assert!(field(&ended, "refused") > 0, "{ended}");
    assert_eq!(field(&ended, "failed"), 0, "{ended}");
    assert!(ended.ends_with("last_refused=true"), "{ended}");
    // No offer and no end waited for the pipe: each bound is far above a scheduling delay and far below the
    // child's deadline, which a wait for the unread pipe would reach.
    assert!(field(&ended, "longest_ms") < 5_000, "{ended}");
    assert!(field(&ended, "ending_ms") < 5_000, "{ended}");
}

/// A child case started with a scenario and under other arguments than a parent case's, as a run of the
/// library's cases that inherited the scenario's variable starts it, runs no scenario: the harness ends the
/// run itself and reports the case as passed.
#[test]
fn the_child_case_runs_no_scenario_under_other_arguments_than_a_parent_case_s() {
    let spawning = crate::bind::fixture::spawn_quiet();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD, "--test-threads=1"])
        .env(SCENARIO, "limit")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(spawning);
    let run = child.wait_with_output().expect("the child is reaped");
    let out = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{out}");
    assert!(out.contains("test result: ok. 1 passed"), "{out}");
}

/// A regular file of this case's own, which holds one line, opened for writing at its end.
fn scratch_file(row: &str) -> (std::path::PathBuf, File) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let name = format!("kestrike-handoff-{row}-{}-{stamp}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(&path)
        .expect("the case's file");
    file.write_all(b"the file's first line\n").unwrap();
    (path, file)
}

/// Runs the child case in `scenario` with a regular file of the run's own, which holds one line, as its
/// standard output, and returns the child's `ended` report, where `reports` asks for one, and its exit status.
fn at_the_limit(scenario: &str, reports: bool) -> (Option<String>, ExitStatus) {
    let (path, file) = scratch_file(scenario);
    let mut child = spawn(scenario, Stdio::from(file));
    // The child holds the file open, and no assertion behind this leaves it in the directory.
    std::fs::remove_file(&path).expect("the case's file is removed");
    let mut errors = BufReader::new(child.stderr.take().expect("the child's standard error"));
    let ended = reports.then(|| reported(&mut errors, "ended"));
    (ended, reaped(child, errors))
}

/// A process whose standard output is a regular file at its soft file size limit gets its line's write
/// refused: the handoff counts the line as failed and the process exits 0. It does so with the three signals
/// ignored for the process, and under their default actions as well, where the drain thread's own block of
/// them holds and a drain thread without it would end the process. The control writes the same line to the
/// same file on the scenario's own thread under the default action, which ends the process by `SIGXFSZ`: the
/// scenario raises the signal, and its default action ends the process.
#[test]
fn a_child_whose_standard_output_is_a_file_at_its_size_limit_fails_the_write_and_goes_on() {
    for scenario in ["limit", "limit-default"] {
        let (ended, status) = at_the_limit(scenario, true);
        let ended = ended.expect("the child's report");
        assert_eq!(status.code(), Some(0), "{scenario}: {ended}");
        assert_eq!(
            ended, "ended taken=1 refused=0 written=0 failed=1",
            "{scenario}: the write at the limit failed as a write"
        );
    }
    let (_, status) = at_the_limit("limit-plain", false);
    assert_eq!(
        status.signal(),
        Some(libc::SIGXFSZ),
        "under the default action the write at the limit ends the process: {status:?}"
    );
}

/// The cases of a process that ends behind its handoff's lines by its own status, while it can get no
/// memory. They stand in the builds whose allocator can refuse: a test build with debug assertions on.
#[cfg(all(debug_assertions, not(loom)))]
mod last_line {
    use std::fs::File;
    use std::io::{self, Write};
    use std::os::fd::AsFd;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use super::{DEADLINE, held};
    use crate::bind::tool_tests::refuse;
    use crate::exact_child::{ExactChild, Outcome, is_child};
    use crate::instrument::refuse_every;
    use crate::native::handoff::Handoff;
    use crate::native::hosted_tests::reaches;
    use crate::native::{LEFT, last_line, leave};

    const ID: &str = "native::handoff::tests::last_line::an_end_with_no_memory_leaves_with_its_status_whether_or_not_its_last_line_is_taken";

    /// The name the parent gives its child's row under.
    const ROW: &str = "KESTRIKE_LAST_LINE_ROW";

    /// The longest line of the cases' handoff, and the room of the line the child makes.
    const LINE: usize = 4096;

    /// How long each of the child's two waits lasts at the most.
    const BOUND: Duration = Duration::from_millis(300);

    const EARLIER: &str = "the run's earlier line\n";
    const HEAD: &str = "a run: ";
    const WHY: &str = "a stop stayed unproven";

    /// The status the child leaves with where its offer and its two waits answered as its row expects, and
    /// the ones it leaves with where the offer, the first wait or the second answered otherwise.
    const CHOSEN: u8 = 13;
    const OFFER: u8 = 21;
    const FIRST: u8 = 22;
    const SECOND: u8 = 23;

    /// What a wait answered: whether the handoff was drained, or the system's error number.
    fn waited(answer: io::Result<bool>) -> Result<bool, Option<i32>> {
        answer.map_err(|error| error.raw_os_error())
    }

    /// Ends the child as a run ends that leaves in the place of a park, by the functions such a run calls:
    /// a handle and a room taken from the handoff ahead, and then, while the test allocator refuses every
    /// allocation of the process, the wait for the handoff, the line made in the room, its offer as it
    /// stands, the second wait, and the leave. The child leaves with [`CHOSEN`] where the offer and the
    /// waits answered as `row` expects.
    ///
    /// - `taken`: the handoff stands in front of the child's standard error and has written an earlier line.
    /// - `no-wait`: the handoff's thread stands inside the write of the earlier line, and the host's system
    ///   call policy turns each wait of the ending thread down.
    /// - `full`: the handoff holds no slot, and its thread stands inside the write of the earlier line.
    /// - `ended`: the handoff has ended behind the earlier line.
    fn ended(row: &str) -> ! {
        let error = io::stderr().as_fd().try_clone_to_owned();
        let error = File::from(error.expect("premise: standard error is duplicated"));
        let (sink, stands, _gate, _stream) = held();
        let handoff = match row {
            "taken" | "ended" => Handoff::over(error, "last-line", 4, LINE),
            "no-wait" => Handoff::over(sink, "last-line", 4, LINE),
            _ => Handoff::over(sink, "last-line", 0, LINE),
        };
        let handoff = handoff.expect("premise: the handoff starts");
        let last = handoff.drained();
        let mut room = last.room();
        assert!(room.capacity() >= LINE, "premise: the room is had");
        // The handoff's thread has waited for a line once: its next wait asks the allocator for nothing.
        let offered = reaches(|| (&handoff).write(EARLIER.as_bytes()).is_ok());
        assert!(offered, "premise: the earlier line is taken");
        let handoff = match row {
            "taken" => {
                assert_eq!(last.within(DEADLINE).ok(), Some(true), "premise: written");
                Some(handoff)
            }
            "ended" => {
                let _ = handoff.finish(DEADLINE);
                None
            }
            _ => {
                let stands = reaches(|| stands.load(Ordering::SeqCst));
                assert!(stands, "premise: the handoff's thread stands in a write");
                Some(handoff)
            }
        };
        if row == "no-wait" {
            for call in [
                libc::SYS_ppoll,
                libc::SYS_nanosleep,
                libc::SYS_clock_nanosleep,
            ] {
                refuse(call, libc::EPERM);
            }
        }
        refuse_every(true);
        let first = waited(last.within(BOUND));
        room.resize(LINE, 0);
        let line = last_line(&mut room, "", HEAD, &[WHY], &["; ", LEFT])
            .1
            .len();
        room.truncate(line);
        let offered = last.offer_made(room).map_err(|error| error.kind());
        let second = waited(last.within(BOUND));
        let turned_down: Result<bool, Option<i32>> = Err(Some(libc::EPERM));
        let expected = match row {
            "taken" => (Ok(true), Ok(line), Ok(true)),
            "no-wait" => (turned_down, Ok(line), turned_down),
            "full" => (Ok(false), Err(io::ErrorKind::WouldBlock), Ok(false)),
            _ => (Ok(true), Err(io::ErrorKind::BrokenPipe), Ok(true)),
        };
        let status = match (first, offered, second) {
            answered if answered == expected => CHOSEN,
            (first, ..) if first != expected.0 => FIRST,
            (_, offered, _) if offered != expected.1 => OFFER,
            _ => SECOND,
        };
        // The handoff lives to the process's end, as a run's does: its drop would wait for nothing here.
        std::mem::forget(handoff);
        leave(status)
    }

    /// A process that ends behind its handoff's lines leaves with the status it chose while it can get no
    /// memory, whether or not its last line is taken. The line is made in a room that the process took
    /// from the handoff ahead and is offered as it stands, and each wait for the handoff hands its answer
    /// back. Where the handoff takes the line, the line follows the earlier one on the stream. Where the
    /// host turns each wait down, where the queue is full and where the handoff has ended, the process still
    /// leaves with its status, and the last line can be lost.
    ///
    /// The case rejects an end that makes or copies its line through the allocator, which the refusal ends
    /// by a signal in the place of the status; a wait that panics on the answer of its system call, which
    /// ends the same way; and a wait that goes on past its bound behind a queue that does not drain.
    #[test]
    fn an_end_with_no_memory_leaves_with_its_status_whether_or_not_its_last_line_is_taken() {
        if is_child(ID) {
            let row = std::env::var(ROW).expect("premise: the parent names the row");
            ended(&row);
        }
        let last = format!("{HEAD}{WHY}; {LEFT}");
        let earlier = EARLIER.trim_end();
        let (both, one) = ([earlier, last.as_str()], [earlier]);
        let rows: [(&str, Option<&[&str]>); 4] = [
            ("taken", Some(&both)),
            ("no-wait", None),
            ("full", None),
            ("ended", Some(&one)),
        ];
        for (row, lines) in rows {
            let named = [(ROW, std::ffi::OsStr::new(row))];
            let child = ExactChild::spawn(ID, &named).expect("the child starts");
            let outcome = child.finish(Instant::now() + DEADLINE);
            let Outcome::Failed { status, stderr, .. } = &outcome else {
                panic!("{row}: the child ended otherwise than by its own exit: {outcome:?}");
            };
            assert_eq!(status.code(), Some(CHOSEN.into()), "{row}: {outcome:?}");
            if let Some(lines) = lines {
                assert_eq!(
                    stderr.as_slice(),
                    lines,
                    "{row}: what the child's error stream took"
                );
            }
        }
    }
}
