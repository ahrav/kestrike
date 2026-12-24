use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::acceptance_tests::{lingering, until};
use super::output::{AHEAD, Attempt, Descriptor, Output, Sink, Threaded, WRITERS, delivered, said};
use crate::storage::device::isolated;

const BOUND: Duration = Duration::from_millis(100);
const SLACK: Duration = Duration::from_secs(5);
const SETTLED: Duration = Duration::from_secs(60);
const FILL: u8 = b'.';
const LATE: &str = "the write did not end within 100ms";

fn child(name: &str, body: fn()) {
    isolated(&format!("soak::output_tests::{name}"), body);
}

fn past(instant: Instant) {
    while Instant::now() <= instant {
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn pipe() -> (std::fs::File, std::fs::File) {
    let (reader, writer) = std::io::pipe().unwrap();
    let reader = std::fs::File::from(OwnedFd::from(reader));
    (reader, std::fs::File::from(OwnedFd::from(writer)))
}

fn polled(end: &std::fs::File, events: libc::c_short, within: Duration) -> libc::c_short {
    let mut end = libc::pollfd {
        fd: end.as_raw_fd(),
        events,
        revents: 0,
    };
    let wait = i32::try_from(within.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: `end` is one initialized `pollfd` that names an open descriptor, and `poll` reads and writes that
    // one entry.
    let reported = unsafe { libc::poll(&raw mut end, 1, wait) };
    assert!(reported >= 0, "{}", std::io::Error::last_os_error());
    end.revents
}

fn filled(short: usize) -> (std::fs::File, std::fs::File, usize) {
    let (reader, mut writer) = pipe();
    // SAFETY: `writer` is an open pipe descriptor, and `F_GETPIPE_SZ` takes no third argument.
    let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let capacity = usize::try_from(capacity).expect("the pipe states its capacity");
    let fill = capacity.checked_sub(short).expect("the pipe holds more");
    assert_eq!(writer.write(&vec![FILL; fill]).unwrap(), fill);
    assert_eq!(
        polled(&writer, libc::POLLOUT, Duration::ZERO),
        0,
        "the premise: the pipe reports no room for a write"
    );
    (reader, writer, fill)
}

fn hung_up(reader: &std::fs::File) -> bool {
    polled(reader, 0, SETTLED) & libc::POLLHUP != 0
}

fn unwaited() -> bool {
    let (_reader, writer) = pipe();
    let byte = [FILL];
    let vector = libc::iovec {
        iov_base: byte.as_ptr().cast_mut().cast(),
        iov_len: byte.len(),
    };
    // SAFETY: `vector` names the one readable byte of `byte`, and `pwritev2` reads that one `iovec` and that byte
    // during the call.
    let taken = unsafe {
        libc::pwritev2(
            writer.as_raw_fd(),
            &raw const vector,
            1,
            -1,
            libc::RWF_NOWAIT,
        )
    };
    let refused = std::io::Error::last_os_error();
    match (taken, refused.raw_os_error()) {
        (1, _) => true,
        (-1, Some(libc::EOPNOTSUPP | libc::ENOSYS)) => false,
        other => {
            panic!("an empty pipe answered a write of one byte that does not wait with {other:?}")
        }
    }
}

fn drained(mut reader: std::fs::File) -> Vec<u8> {
    assert!(hung_up(&reader), "a write end of the pipe stayed open");
    let mut left = Vec::new();
    reader.read_to_end(&mut left).unwrap();
    left
}

fn timed_out(printed: std::io::Result<()>) {
    assert_eq!(
        printed.map_err(|error| (error.kind(), error.to_string())),
        Err((std::io::ErrorKind::TimedOut, LATE.to_owned()))
    );
}

#[test]
fn a_line_that_fits_the_last_page_of_a_pipe_lands_while_the_pipe_reports_no_room() {
    if !unwaited() {
        return eprintln!(
            "not run: a pipe of this kernel refuses a write with `RWF_NOWAIT`, which a pipe takes from Linux 6.4"
        );
    }
    let line = "kestrike-soak: line";
    let (reader, writer, fill) = filled(512);
    assert_eq!(
        said(writer.as_fd(), &line, SLACK).map_err(|error| error.to_string()),
        Ok(())
    );
    drop(writer);
    let left = drained(reader);
    assert_eq!(left.len(), fill + line.len() + 1);
    assert!(left[..fill].iter().all(|byte| *byte == FILL));
    assert_eq!(left[fill..], *format!("{line}\n").as_bytes());
}

#[test]
fn a_report_for_a_pipe_at_its_capacity_ends_the_thread_at_the_bound_with_its_reader_stopped() {
    let (reader, writer, fill) = filled(0);
    let mut out = Threaded::new(Descriptor::new(writer), BOUND).unwrap();
    let printing = Instant::now();
    timed_out(out.print("record\n".to_owned()));
    assert!(printing.elapsed() >= BOUND, "{:?}", printing.elapsed());
    assert!(
        hung_up(&reader),
        "the thread closed its duplicate while the pipe stayed full and unread"
    );
    assert_eq!(
        drained(reader),
        vec![FILL; fill],
        "the pipe ends behind its fill"
    );
    drop(out);
}

#[test]
fn a_line_for_a_pipe_at_its_capacity_is_dropped_at_its_bound_and_a_live_reader_takes_it_whole() {
    let line = "kestrike-soak: line";
    let (reader, writer, fill) = filled(0);
    let saying = Instant::now();
    let stalled = said(writer.as_fd(), &line, BOUND);
    assert_eq!(
        stalled.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::TimedOut)
    );
    assert!(
        saying.elapsed() >= BOUND && saying.elapsed() < SETTLED,
        "{:?}",
        saying.elapsed()
    );
    drop(writer);
    assert!(
        hung_up(&reader),
        "the line's thread closed its duplicate while the pipe stayed full and unread"
    );
    assert_eq!(
        drained(reader),
        vec![FILL; fill],
        "the pipe ends behind its fill"
    );
    let (reader, writer) = pipe();
    assert_eq!(
        said(writer.as_fd(), &line, SETTLED).map_err(|error| error.to_string()),
        Ok(())
    );
    drop(writer);
    assert_eq!(drained(reader), format!("{line}\n").as_bytes());
}

#[test]
fn the_read_end_of_a_pipe_as_the_output_returns_the_write_s_refusal_inside_the_bound() {
    let (reader, writer) = pipe();
    let mut out = Threaded::new(Descriptor::new(reader), SETTLED).unwrap();
    let printing = Instant::now();
    let printed = out.print("record\n".to_owned());
    assert_eq!(
        printed.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EBADF))
    );
    assert!(printing.elapsed() < SLACK, "{:?}", printing.elapsed());
    drop(writer);
}

enum Step {
    Refuse(std::io::ErrorKind),
    Zero,
    TakePast(Instant),
    FailPast(Instant),
}

#[derive(Default)]
struct Scripted {
    steps: VecDeque<Step>,
    parts: Vec<usize>,
    taken: Vec<u8>,
    readied: AtomicUsize,
    unready: bool,
}

impl Scripted {
    fn stepping(steps: impl IntoIterator<Item = Step>) -> Self {
        Self {
            steps: steps.into_iter().collect(),
            ..Self::default()
        }
    }
}

impl Write for Scripted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.parts.push(bytes.len());
        match self.steps.pop_front() {
            Some(Step::Refuse(kind)) => return Err(kind.into()),
            Some(Step::Zero) => return Ok(0),
            Some(Step::TakePast(instant)) => past(instant),
            Some(Step::FailPast(instant)) => {
                past(instant);
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            None => {}
        }
        self.taken.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Output for Scripted {
    fn ready(&self, _: Instant) -> std::io::Result<bool> {
        self.readied.fetch_add(1, Ordering::SeqCst);
        Ok(!self.unready)
    }
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Scripted>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Output for Shared {
    fn ready(&self, until: Instant) -> std::io::Result<bool> {
        self.0.lock().unwrap().ready(until)
    }
}

#[test]
fn a_write_that_ends_past_its_deadline_is_judged_undelivered_by_the_clock_of_the_writing_thread() {
    let until = Instant::now() + SLACK / 10;
    let mut late = Scripted::stepping([Step::TakePast(until)]);
    assert_eq!(
        delivered(&mut late, b"record\n", until).map_err(|error| error.kind()),
        Ok(false),
        "a write that returned `Ok` past the deadline"
    );
    assert_eq!(
        late.taken, b"record\n",
        "the premise: the write began ahead of the deadline and took the record"
    );
    let until = Instant::now() + SLACK / 10;
    let mut failed = Scripted::stepping([Step::FailPast(until)]);
    assert_eq!(
        delivered(&mut failed, b"record\n", until).map_err(|error| error.kind()),
        Ok(false),
        "a write that returned an error past the deadline"
    );
    assert_eq!(failed.parts, [7], "the premise: the write began");
    let until = Instant::now() + SETTLED;
    let mut timely = Scripted::default();
    assert_eq!(
        delivered(&mut timely, b"record\n", until).map_err(|error| error.kind()),
        Ok(true)
    );
    assert_eq!(timely.taken, b"record\n");
    let mut refused = Scripted::stepping([Step::Refuse(std::io::ErrorKind::StorageFull)]);
    assert_eq!(
        delivered(&mut refused, b"record\n", until).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::StorageFull),
        "an error inside the deadline stays the write's error"
    );
}

#[test]
fn a_record_goes_out_in_parts_of_pipe_buf_bytes_and_no_part_starts_at_or_past_the_deadline() {
    let record = vec![b'r'; 2 * libc::PIPE_BUF + 7];
    let until = Instant::now() + SETTLED;
    let mut whole = Scripted::default();
    assert_eq!(
        delivered(&mut whole, &record, until).map_err(|error| error.kind()),
        Ok(true)
    );
    assert_eq!(whole.parts, [libc::PIPE_BUF, libc::PIPE_BUF, 7]);
    assert_eq!(whole.taken, record);
    let lines =
        [vec![b'i'; 1000], vec![b'l'; libc::PIPE_BUF - 1]].map(|line| [line, vec![b'\n']].concat());
    let mut framed = Scripted::default();
    assert_eq!(
        delivered(&mut framed, &lines.concat(), until).map_err(|error| error.kind()),
        Ok(true)
    );
    assert_eq!(
        framed.parts,
        [1001, libc::PIPE_BUF],
        "a line that fits one part goes out in one"
    );
    let until = Instant::now() + SLACK / 10;
    let mut cut = Scripted::stepping([Step::TakePast(until)]);
    assert_eq!(
        delivered(&mut cut, &record, until).map_err(|error| error.kind()),
        Ok(false)
    );
    assert_eq!(
        cut.parts,
        [libc::PIPE_BUF],
        "the first part ended past the deadline and no second part began"
    );
}

#[test]
fn a_write_of_no_byte_is_an_error_and_an_interrupted_write_is_made_again() {
    let until = Instant::now() + SETTLED;
    let mut empty = Scripted::stepping([Step::Zero]);
    assert_eq!(
        delivered(&mut empty, b"record\n", until).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::WriteZero)
    );
    assert_eq!(empty.parts, [7]);
    let mut interrupted = Scripted::stepping([Step::Refuse(std::io::ErrorKind::Interrupted)]);
    assert_eq!(
        delivered(&mut interrupted, b"record\n", until).map_err(|error| error.kind()),
        Ok(true)
    );
    assert_eq!(interrupted.parts, [7, 7]);
    assert_eq!(interrupted.taken, b"record\n");
}

#[test]
fn an_attempt_that_would_block_is_made_again_behind_a_readiness_report_until_the_deadline() {
    let blocked = || Step::Refuse(std::io::ErrorKind::WouldBlock);
    let mut once = Scripted::stepping([blocked()]);
    assert_eq!(
        delivered(&mut once, b"record\n", Instant::now() + SETTLED).map_err(|error| error.kind()),
        Ok(true)
    );
    assert_eq!(once.readied.load(Ordering::SeqCst), 1);
    assert_eq!(
        (once.parts.as_slice(), once.taken.as_slice()),
        (&[7, 7][..], &b"record\n"[..])
    );
    let mut always = Scripted::stepping(std::iter::repeat_with(blocked).take(100_000));
    let writing = Instant::now();
    assert_eq!(
        delivered(&mut always, b"record\n", writing + BOUND).map_err(|error| error.kind()),
        Ok(false)
    );
    assert!(writing.elapsed() >= BOUND, "{:?}", writing.elapsed());
    let attempts = always.parts.len();
    assert!(
        attempts <= 1000,
        "{attempts} attempts in {BOUND:?}: the thread pauses between two"
    );
    assert!(always.taken.is_empty());
    let mut unready = Scripted::stepping([blocked()]);
    unready.unready = true;
    assert_eq!(
        delivered(&mut unready, b"record\n", Instant::now() + SETTLED)
            .map_err(|error| error.kind()),
        Ok(false),
        "a writer that reports the deadline passed ends the record"
    );
    assert_eq!(unready.parts, [7]);
}

#[test]
fn a_record_the_thread_judges_undelivered_ends_the_print_as_timed_out_and_closes_the_sink() {
    let writer = Shared::default();
    {
        let mut script = writer.0.lock().unwrap();
        script
            .steps
            .push_back(Step::Refuse(std::io::ErrorKind::WouldBlock));
        script.unready = true;
    }
    let mut out = Threaded::new(writer.clone(), SETTLED).unwrap();
    let printing = Instant::now();
    let printed = out.print("record\n".to_owned());
    assert_eq!(
        printed.map_err(|error| (error.kind(), error.to_string())),
        Err((
            std::io::ErrorKind::TimedOut,
            "the write did not end within 60s".to_owned()
        ))
    );
    assert!(
        printing.elapsed() < SETTLED / 2,
        "the print took the thread's result ahead of its own deadline: {:?}",
        printing.elapsed()
    );
    let again = out.print("second\n".to_owned());
    assert_eq!(
        again.map_err(|error| error.to_string()),
        Err("an earlier write outlasted its bound".to_owned())
    );
    assert_eq!(writer.0.lock().unwrap().parts, [7]);
}

#[test]
fn the_wait_for_a_result_ends_at_the_deadline_the_thread_was_given() {
    let mut out = Threaded::new(Shared::default(), SETTLED).unwrap();
    let waiting = Instant::now();
    let heard = out.heard(waiting);
    assert_eq!(
        heard.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::TimedOut)
    );
    assert!(
        waiting.elapsed() < SETTLED / 2,
        "the wait spent a patience of its own behind the deadline: {:?}",
        waiting.elapsed()
    );
}

#[test]
fn a_bound_past_the_range_of_the_clock_is_refused_ahead_of_the_write() {
    let writer = Shared::default();
    let mut out = Threaded::new(writer.clone(), Duration::MAX).unwrap();
    let printed = out.print("record\n".to_owned());
    assert_eq!(
        printed.map_err(|error| (error.kind(), error.to_string())),
        Err((
            std::io::ErrorKind::InvalidInput,
            "the write's bound is past the clock's range".to_owned()
        ))
    );
    let mut bounded = Threaded::new(writer.clone(), SETTLED).unwrap();
    assert_eq!(
        bounded
            .print("second\n".to_owned())
            .map_err(|error| error.to_string()),
        Ok(())
    );
    drop(out);
    assert_eq!(
        writer.0.lock().unwrap().taken,
        b"second\n",
        "the refused record reached no write"
    );
}

#[test]
fn the_drop_of_a_sink_keeps_the_handle_of_a_thread_inside_its_close_and_a_later_join_takes_it() {
    child(
        "the_drop_of_a_sink_keeps_the_handle_of_a_thread_inside_its_close_and_a_later_join_takes_it",
        || {
            let (out, release, closing, closed) = lingering(Duration::ZERO);
            assert_eq!(WRITERS.unfinished(), 0, "the premise: the list is empty");
            let dropping = Instant::now();
            drop(out);
            assert!(
                dropping.elapsed() < SLACK,
                "the drop waited for the thread: {:?}",
                dropping.elapsed()
            );
            until("the close never began", || {
                closing.lock().unwrap().is_some()
            });
            assert!(
                !closed.load(Ordering::SeqCst),
                "the premise: the thread is inside the writer's close"
            );
            assert_eq!(
                WRITERS.unfinished(),
                1,
                "the list holds the handle of the thread inside its close"
            );
            drop(release);
            until("the thread never finished", || WRITERS.unfinished() == 0);
            let mut joined = 0;
            WRITERS.join_finished(|outcome| {
                joined += 1;
                kept_threads::forget_payload(outcome);
            });
            assert_eq!(joined, 1, "a join takes the finished thread's handle");
        },
    );
}

#[test]
fn a_probe_of_the_output_s_kind_that_stalls_ends_the_line_at_its_bound_and_no_byte_follows_it() {
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let (names, named) = std::sync::mpsc::channel();
    AHEAD.set(Some(Box::new(move |attempt| {
        if attempt == Attempt::Kind {
            let _ = names.send(std::thread::current().name().map(str::to_owned));
            let _ = gate.recv_timeout(SETTLED);
        }
        Ok(())
    })));
    let (reader, writer) = pipe();
    let saying = Instant::now();
    let stalled = said(writer.as_fd(), &"kestrike-soak: line", BOUND);
    let waited = saying.elapsed();
    drop(writer);
    drop(release);
    timed_out(stalled);
    assert!(waited >= BOUND && waited < SETTLED / 2, "{waited:?}");
    assert_eq!(
        named.try_iter().collect::<Vec<_>>(),
        [Some("soak-output".to_owned())],
        "the output thread alone reads the kind, once"
    );
    assert_eq!(drained(reader), b"");
}

#[test]
fn a_sink_whose_descriptor_names_a_pipe_once_the_sink_is_made_empties_nothing_and_writes_its_record()
 {
    child(
        "a_sink_whose_descriptor_names_a_pipe_once_the_sink_is_made_empties_nothing_and_writes_its_record",
        a_pipe_behind_the_sink,
    );
}

fn a_pipe_behind_the_sink() {
    use std::os::fd::FromRawFd;
    // SAFETY: the name is a NUL-terminated literal, and `memfd_create` returns a new descriptor or -1.
    let stood = unsafe { libc::memfd_create(c"receipt".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(stood >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `stood` is an open descriptor that this case alone owns.
    let stood = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(stood) });
    assert!(
        stood.metadata().unwrap().is_file(),
        "the premise: the sink is made over a regular file"
    );
    let held = stood.as_raw_fd();
    let mut out = Threaded::new(Descriptor::emptying(stood, None), SETTLED).unwrap();
    let (reader, writer) = pipe();
    // SAFETY: the output thread keeps `held` open, and `dup2` makes that descriptor name the pipe's write end.
    let renamed = unsafe { libc::dup2(writer.as_raw_fd(), held) };
    assert_eq!(renamed, held, "{}", std::io::Error::last_os_error());
    drop(writer);
    let printed = out.print("record\n".to_owned());
    drop(out);
    assert_eq!(
        printed.map_err(|error| error.to_string()),
        Ok(()),
        "a kind read where the sink was made is a regular file's, whose emptying a pipe refuses"
    );
    assert_eq!(drained(reader), b"record\n");
}

struct Masked(std::sync::mpsc::Sender<[bool; 3]>);

impl Write for Masked {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // SAFETY: all-zero bytes are a valid `sigset_t`; with a null new mask `pthread_sigmask` writes the calling
        // thread's mask to `held`, and `sigismember` reads that initialized set.
        let blocked = unsafe {
            let mut held: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut held);
            [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU]
                .map(|signal| libc::sigismember(&held, signal) == 1)
        };
        self.0.send(blocked).unwrap();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Output for Masked {
    fn ready(&self, _: Instant) -> std::io::Result<bool> {
        Ok(true)
    }
}

#[test]
fn the_output_thread_blocks_the_signals_that_would_end_or_stop_the_process_at_a_write() {
    let (masks, seen) = std::sync::mpsc::channel();
    let mut out = Threaded::new(Masked(masks), SETTLED).unwrap();
    out.print("record\n".to_owned()).unwrap();
    assert_eq!(
        seen.try_recv(),
        Ok([true, true, true]),
        "(SIGXFSZ, SIGPIPE, SIGTTOU)"
    );
}
