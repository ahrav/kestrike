use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{Handoff, Tally, UNFINISHED, ignore_write_signals};
use crate::net::serving::Serving;

/// The longest a case waits for another thread or for its child.
const DEADLINE: Duration = Duration::from_secs(60);

/// A sink that keeps what it is given, for a case to read behind the handoff's end.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Kept {
    fn text(&self) -> String {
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
/// and `false` refuses them. A case that drops its end lets every later write through.
struct Gated {
    began: Sender<()>,
    word: Receiver<bool>,
    kept: Kept,
}

fn gated() -> (Gated, Receiver<()>, Sender<bool>, Kept) {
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
        match self.word.recv() {
            Ok(false) => Err(io::ErrorKind::StorageFull.into()),
            Ok(true) | Err(_) => self.kept.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn tally(taken: u64, refused: u64, written: u64, failed: u64) -> Tally {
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
    for line in [&b""[..], b"123456789"] {
        let refused = handoff.write(line).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    }
    assert_eq!(handoff.write(b"1234567\n").unwrap(), 8);
    assert_eq!(handoff.finish(DEADLINE), tally(1, 2, 1, 0));
    assert_eq!(kept.text(), "1234567\n");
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

/// A handoff that ends while its sink holds a write returns behind its bound with the taken lines unwritten
/// and keeps the drain thread's handle; once the sink lets the write go, the thread ends and its handle is
/// joined.
#[test]
fn a_handoff_that_ends_inside_a_held_write_returns_behind_its_bound_and_keeps_its_thread() {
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
}

/// The child case's test ID, which a parent case starts in a process of its own.
const CHILD: &str = "native::handoff::tests::a_handoff_child";
/// Names the child's scenario; a run with no scenario makes the child case return at once.
const SCENARIO: &str = "KESTRIKE_HANDOFF_SCENARIO";
/// Opens each line the child reports on its standard error.
const PREFIX: &str = "handoff: ";
/// The exit status of a child that reached its own deadline.
const LATE: i32 = 75;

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
/// follows the scenario's writes.
#[test]
fn a_handoff_child() {
    let Ok(scenario) = std::env::var(SCENARIO) else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(DEADLINE);
        std::process::exit(LATE);
    });
    let status = match scenario.as_str() {
        "pipe" => piped(),
        "limit" => limited(true),
        "limit-default" => limited(false),
        _ => 64,
    };
    std::process::exit(status);
}

/// Fills the unread pipe behind standard output until the handoff refuses every line, reports that it is
/// armed, waits for its stop request and ends the handoff behind a bound of 50 ms.
fn piped() -> i32 {
    ignore_write_signals().expect("the signals' dispositions");
    let stop = Serving::try_installed().expect("the stop request's guard");
    let mut handoff = Handoff::over(standard_output(), "handoff-child", 4, 256).unwrap();
    let line = line();
    let (mut longest, mut refusing) = (Duration::ZERO, None::<Instant>);
    loop {
        let offering = Instant::now();
        let offered = handoff.write(&line);
        longest = longest.max(offering.elapsed());
        match offered {
            Ok(_) => refusing = None,
            // The drain thread stands inside a write the full pipe holds once the refusals last.
            Err(_) if offering - *refusing.get_or_insert(offering) > Duration::from_millis(300) => {
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    eprintln!("{PREFIX}armed");
    while !Serving::requested() {
        std::thread::sleep(Duration::from_millis(2));
    }
    let ending = Instant::now();
    let refused = handoff.write(&line).is_err();
    let ended = handoff.finish(Duration::from_millis(50));
    let (longest, ending) = (longest.as_millis(), ending.elapsed().as_millis());
    drop(stop);
    report(
        ended,
        &format!(" longest_ms={longest} ending_ms={ending} last_refused={refused}"),
    );
    0
}

/// Sets the soft file size limit to the size standard output's file has, offers one line and ends the handoff.
/// With `ignored` the three signals are ignored first; without it `SIGXFSZ` takes its default action on every
/// thread the scenario starts, whatever disposition and mask the child inherited.
fn limited(ignored: bool) -> i32 {
    if ignored {
        ignore_write_signals().expect("the signals' dispositions");
    } else {
        let open = crate::net::serving::only(libc::SIGXFSZ);
        // SAFETY: the calls set the default action of `SIGXFSZ` and take it out of the calling thread's mask,
        // `open` is an initialized set and a null old mask is valid.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_DFL);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut());
        }
    }
    let out = standard_output();
    let size = out.metadata().expect("the file's size").len();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the limit the first call reads and the second sets, which lowers
    // the soft limit alone.
    let set = unsafe {
        libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit);
        limit.rlim_cur = size;
        libc::setrlimit(libc::RLIMIT_FSIZE, &limit)
    };
    assert_eq!(set, 0, "the soft file size limit is set");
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
        .args(["--exact", CHILD, "--nocapture", "--test-threads=1"])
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
/// returns: the lines the full pipe cannot take are refused. On its stop request the process offers one more
/// line, which is refused, ends the handoff behind its bound with taken lines unwritten, and exits 0 inside
/// its deadline while the drain thread still stands in its write.
#[test]
fn a_child_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_inside_its_deadline() {
    let mut child = spawn("pipe", Stdio::piped());
    // The read end stays open and unread until the child has ended.
    let unread = child.stdout.take().expect("the pipe's read end");
    let mut errors = BufReader::new(child.stderr.take().expect("the child's standard error"));
    reported(&mut errors, "armed");
    let pid = libc::pid_t::try_from(child.id()).expect("a process id");
    // SAFETY: `pid` names this case's own child, which it has not reaped.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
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

/// A process whose standard output is a regular file at its soft file size limit, with the three signals
/// ignored, gets its line's write refused: the handoff counts the line as failed and the process exits 0.
/// The control runs the same write under the signal's default action, which ends the process by `SIGXFSZ`.
#[test]
fn a_child_whose_standard_output_is_a_file_at_its_size_limit_fails_the_write_and_goes_on() {
    let (path, file) = scratch_file("ignored");
    let mut child = spawn("limit", Stdio::from(file));
    let mut errors = BufReader::new(child.stderr.take().expect("the child's standard error"));
    let ended = reported(&mut errors, "ended");
    let status = reaped(child, errors);
    assert_eq!(status.code(), Some(0), "{ended}");
    assert_eq!(
        ended, "ended taken=1 refused=0 written=0 failed=1",
        "the write at the limit failed as a write"
    );
    std::fs::remove_file(&path).expect("the case's file is removed");

    let (path, file) = scratch_file("default");
    let mut child = spawn("limit-default", Stdio::from(file));
    let errors = child.stderr.take().expect("the child's standard error");
    let status = reaped(child, errors);
    assert_eq!(
        status.signal(),
        Some(libc::SIGXFSZ),
        "under the default action the write at the limit ends the process: {status:?}"
    );
    std::fs::remove_file(&path).expect("the case's file is removed");
}
