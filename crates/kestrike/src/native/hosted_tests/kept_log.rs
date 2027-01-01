//! The environment's kept native log on the error stream: a served start whose port's stop stays unproven writes it ahead of its park, the write returns inside its bound over a stream no reader takes and over one that refuses it, each line is flushed ahead of the next, the bound cuts the log, the log goes out once, a start that ends with a log returns its status over a stream no reader takes, the program's bench gives its supervisor the slot its stages keep the log in, a client asked to contain ignores the terminal's signals from ahead of the write and allocates nothing from the request to its park, a loaded stop of a contained start reads the contained reply and its starter allocates nothing to its park, and a supervisor never asked to contain ends the helper of its log, which writes each line with the write signals blocked on itself. A case runs in a process of its own where its start under its guard holds SIGTERM, where a thread parks for good, where it sets a signal's action and where a helper stays inside a write no reader takes: each ends with that process.

use std::collections::VecDeque;
#[cfg(debug_assertions)]
use std::fs::File;
#[cfg(debug_assertions)]
use std::io::{Read, Write};
#[cfg(debug_assertions)]
use std::os::fd::AsRawFd;
#[cfg(debug_assertions)]
use std::os::unix::net::UnixStream;
#[cfg(debug_assertions)]
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

#[cfg(debug_assertions)]
use super::super::bringup::Stage;
use super::super::bringup::{KeptLog, ReleaseStage};
use super::super::bringup_tests::{Hooks, Plant, Process, hosted_guarded, run_in_scratch};
use super::super::dataplane_tests::{BOOT, mappings};
#[cfg(debug_assertions)]
use super::super::hosted::Stream;
#[cfg(debug_assertions)]
use super::super::hosted::runtime::woken;
use super::super::hosted::{Locked, Logged, Streams, native_bench};
#[cfg(debug_assertions)]
use super::super::hosted::{Refusal, StartError, Taken as Woke};
use super::super::watchdog::Supervisor;
#[cfg(debug_assertions)]
use super::pipe;
use super::{
    DEADLINE, Kept, Masked, Masks, ROUTED, RUN, Taken, UNRETURNED, UNSTOPPED, credential,
    fails_over, free, full, handler_of, lines_of, manager, reaches, reader, record, scratch,
    scripted, stalled, start_of, stop_the_unit, value, write_signals_masked,
};
use crate::bind::{BOOT_MARK_NAME, OwnerLock};
#[cfg(debug_assertions)]
use crate::instrument::refuse_every;
#[cfg(debug_assertions)]
use crate::net::driver::table::Table;
#[cfg(debug_assertions)]
use crate::net::driver::{Limits, Outcome};
use crate::storage::device::connect::HELD;
#[cfg(debug_assertions)]
use crate::storage::device::connect::hold_once;

/// The libtest IDs of the cases, under which a child process runs each body.
const PARKED: &str = "native::hosted_tests::kept_log::a_served_start_whose_port_s_stop_stays_unproven_writes_the_kept_native_log_ahead_of_its_park";
const BOUND: &str = "native::hosted_tests::kept_log::the_write_of_the_kept_log_returns_inside_its_bound_over_an_error_stream_no_reader_takes";
const ONCE: &str = "native::hosted_tests::kept_log::a_containment_behind_a_log_written_with_the_end_record_writes_no_second_copy";
const UNREAD: &str = "native::hosted_tests::kept_log::a_start_that_ends_with_a_native_log_returns_its_status_over_an_error_stream_no_reader_takes";
const BENCH: &str = "native::hosted_tests::kept_log::the_program_s_bench_gives_its_supervisor_the_slot_its_stages_keep_the_log_in";
const IGNORED: &str = "native::hosted_tests::kept_log::a_client_asked_to_contain_ignores_the_terminal_s_signals_from_ahead_of_its_write_of_the_log";
#[cfg(debug_assertions)]
const UNALLOCATED: &str = "native::hosted_tests::kept_log::a_client_asked_to_contain_allocates_nothing_from_the_request_to_its_park";
#[cfg(debug_assertions)]
const LOADED: &str = "native::hosted_tests::kept_log::a_loaded_stop_of_a_contained_start_reads_the_contained_reply_and_its_starter_allocates_nothing_to_its_park";

/// The native log the cases' environment stage keeps: a probe report of two lines.
const PROBE: &str = "EAL: probe line one\nEAL: probe line two\n";

/// The notice of the supervisor's park.
const CONTAINED: &str = "a stop of the client's dataplane stayed unproven or passed its deadline";

/// The bound of the write ahead of the park as the program's own text and the bind runbook state it, two seconds, held apart from the constant the write reads.
const BOUND_OF_THE_WRITE: Duration = Duration::from_secs(2);

/// The lines of [`PROBE`] as a kept stream holds them, each with whether the end record stood where it was written.
fn probe(stood: bool) -> Vec<(String, bool)> {
    let line = |line: &str| (line.to_owned(), stood);
    PROBE.lines().map(line).collect()
}

/// The writes `taken` held where a park's notice went out, as [`lines_of`] reads them on the case's own thread: a write that is no whole line then fails the case and not the parking thread.
fn lines_at(at_park: Vec<(Vec<u8>, bool)>) -> Vec<(String, bool)> {
    lines_of(&Arc::new(Mutex::new(at_park)))
}

/// A served start whose port's stop stays unproven writes the environment's kept native log on the error stream ahead of its park. The start comes up over scripted stages whose environment stage keeps a probe report of two lines, reports ready, and takes the service manager's stop; its release reaches the port's stop, whose driver refuses, and the port asks the program's supervisor to contain. The park's notice goes out with what the error stream held at that moment: both lines, in order, written while no end record stood. The start prints no end line, publishes no end record and does not return, and the mark of the boot it laid ahead of its arena stands.
///
/// The case rejects a supervisor that parks with the log unwritten, and one that writes it behind the park's notice.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_whose_port_s_stop_stays_unproven_writes_the_kept_native_log_ahead_of_its_park() {
    run_in_scratch(PARKED, DEADLINE, || {
        let state = scratch("kept-log");
        let (manager, socket) = manager(&state);
        let ((out, printed), (err, said)) = (Kept::over(&state), Kept::over(&state));
        // The supervisor's own handle of the error stream, beside the start's.
        let contained = Kept::beside(&said, &state);
        let (told, parked) = mpsc::channel();
        let returns = told.clone();
        let prepare = {
            let said = Arc::clone(&said);
            move |process: &Process| {
                process.script.probe.set(Some(PROBE));
                let driver_stop = Plant::Refuse(ReleaseStage::PortStop);
                process.script.plant.set(Some(driver_stop));
                // This closure runs on the polling thread, where the supervisor's park writes its notice: the notice goes out with what the error stream held at the park.
                HELD.set(Some(Box::new(move |why: &str| {
                    let at_park = said.lock().unwrap().clone();
                    let _ = told.send(Some((why.to_owned(), at_park)));
                })));
                let supervisor = Logged::over(process.script.kept.clone(), contained);
                Hooks {
                    supervisor: Some(Arc::new(supervisor)),
                    ..Hooks::default()
                }
            }
        };
        let stop = std::thread::spawn(move || {
            let mut datagram = [0; 64];
            let read = manager.recv(&mut datagram).expect("the unit reports ready");
            assert_eq!(&datagram[..read], b"READY=1");
            stop_the_unit();
        });
        // The first count, the two behind the arena's and the environment's stage, and the second behind the start's return: the start reads no third.
        let counts = [free(10), free(9), free(9), free(6)];
        let counts = Arc::new(Mutex::new(VecDeque::from(counts)));
        let read = reader(scripted(&counts));
        let served = state.clone();
        let start = std::thread::spawn(move || {
            let (kind, words) = start_of("serve", &served, ROUTED);
            let locked = Locked {
                kind,
                words: &words,
                credential: &credential(),
                run: RUN,
                mappings: &mappings(false),
                locks: (OwnerLock::acquire(&served).unwrap(), None),
                swept: Vec::new(),
            };
            let swept = Box::new(std::io::sink());
            let streams = Streams { out, err, swept };
            // A return is witnessed as a return: the start's status is bound, and only then is its return told.
            let _status = hosted_guarded(locked, prepare, &read, Some(socket.as_ref()), streams);
            let _ = returns.send(None);
        });
        let notice = parked.recv_timeout(DEADLINE).expect("the start parks");
        let (notice, at_park) = notice.expect("the start returned from containment");
        assert_eq!(
            notice, CONTAINED,
            "the premise: the park is the supervisor's"
        );
        stop.join()
            .expect("the premise: the start reported ready and took its stop");
        assert_eq!(
            lines_at(at_park),
            probe(false),
            "the kept log, ahead of the park"
        );
        assert_eq!(
            lines_of(&said),
            probe(false),
            "the error stream holds the log alone"
        );
        let returned = parked.recv_timeout(UNRETURNED);
        let waiting = Err(mpsc::RecvTimeoutError::Timeout);
        assert_eq!(returned, waiting, "the start returned from containment");
        let printed = lines_of(&printed);
        assert_eq!(printed.len(), 1, "no end line: {printed:?}");
        assert!(printed[0].0.starts_with("READY "), "{printed:?}");
        assert!(!state.join("end").exists(), "a contained start has no end");
        let mark = std::fs::read(state.join(BOOT_MARK_NAME)).expect("the mark stands");
        assert_eq!(mark, BOOT.as_bytes(), "the mark holds the start's boot");
        // The start's thread waits on the parked polling thread for the life of this process.
        std::mem::forget(start);
    });
}

/// The write of the kept log comes back to its caller, which then parks, though no reader takes the error stream: the stream is a pipe with no room that nothing reads, so the write of the first line never returns, and the supervisor's wait on its helper ends at the bound of a start's last lines and not before it. The log went to that one write, and the pipe took no byte of it.
///
/// The case rejects a write made on the asking thread, a wait on the helper with no bound, and a write that starts its helper and does not wait for it.
#[test]
fn the_write_of_the_kept_log_returns_inside_its_bound_over_an_error_stream_no_reader_takes() {
    crate::exact_child::run(BOUND, DEADLINE, || {
        let (err, taken) = stalled();
        let kept = KeptLog::default();
        kept.keep(PROBE.to_owned());
        let supervisor = Logged::over(kept.clone(), Box::new(err));
        let (told, returned) = mpsc::channel();
        let asked = std::thread::spawn(move || {
            let began = Instant::now();
            supervisor.write_log();
            let _ = told.send(began.elapsed());
        });
        let waited = returned.recv_timeout(UNSTOPPED);
        let waited = waited.expect("the write came back to its caller");
        asked.join().expect("the asking thread ended");
        assert!(
            waited >= BOUND_OF_THE_WRITE,
            "the wait ended early: {waited:?}"
        );
        assert_eq!(kept.take(), None, "the premise: the write took the log");
        assert!(full(&taken), "the premise: the stream took no byte");
    });
}

/// A stream that refuses every write, as a pipe whose reader closed does for a writer that blocks SIGPIPE, and counts the writes it refused.
struct Refusing(Arc<AtomicUsize>);

impl std::io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }
}

/// A write the error stream refuses changes nothing else: the write of the kept log comes back to its caller, which then parks, and the log went to that one write. The refused line ends the write: of the log's two lines the stream is offered the first alone.
///
/// The case rejects a write that unwinds its caller, or that keeps the log for a second try, where the stream refuses a line, and a helper that goes on to the next line behind a refused one, which would follow whatever part of that line the stream took.
#[test]
fn a_write_of_the_kept_log_that_the_error_stream_refuses_comes_back_to_its_caller() {
    let kept = KeptLog::default();
    kept.keep(PROBE.to_owned());
    let refused = Arc::new(AtomicUsize::new(0));
    let supervisor = Logged::over(kept.clone(), Box::new(Refusing(Arc::clone(&refused))));
    supervisor.write_log();
    let refused = refused.load(Ordering::SeqCst);
    assert_eq!(refused, 1, "the write ends at the line the stream refused");
    assert_eq!(kept.take(), None, "the write took the log");
}

/// A stream that keeps each write it is given.
struct Sunk(Taken);

impl std::io::Write for Sunk {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().push((bytes.to_vec(), false));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Each line of the kept log is flushed ahead of the next. Over a stream that buffers what it is written, with room for the whole log, each line reaches what stands behind the buffer as a write of its own, in order.
///
/// The case rejects a helper that flushes once behind the whole log, or leaves the flush to the stream's drop: a stream that buffers then holds every line it was given until that flush, so the lines begun inside the bound go out together behind the park's notice, however many they are.
#[test]
fn each_line_of_the_kept_log_is_flushed_ahead_of_the_next() {
    let kept = KeptLog::default();
    kept.keep(PROBE.to_owned());
    let taken = Taken::default();
    let behind = Sunk(Arc::clone(&taken));
    let buffered = std::io::BufWriter::with_capacity(PROBE.len() * 2, behind);
    let supervisor = Logged::over(kept, Box::new(buffered));
    supervisor.write_log();
    assert_eq!(
        lines_of(&taken),
        probe(false),
        "a write a line, behind the buffer"
    );
}

/// A kept log whose last line has no line feed goes out with one. The slot's fill ends the log with a line feed, so each line the write hands the stream is a whole line of the log itself, the last one included.
///
/// The case rejects a slot that keeps the log as it was given, behind a write that hands the stream parts of the log and copies none: the last line then goes out with no line feed, and the park's notice follows it on the same line of the journal.
#[test]
fn a_kept_log_with_no_last_line_feed_goes_out_in_whole_lines() {
    let kept = KeptLog::default();
    kept.keep(PROBE.trim_end().to_owned());
    let taken = Taken::default();
    let supervisor = Logged::over(kept, Box::new(Sunk(Arc::clone(&taken))));
    supervisor.write_log();
    assert_eq!(lines_of(&taken), probe(false), "whole lines");
}

/// A stream that keeps each line it is written, takes each line in half the write's bound, and tells where its writer lets it go.
struct Slow {
    taken: Taken,
    gone: mpsc::Sender<()>,
}

impl std::io::Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        std::thread::sleep(BOUND_OF_THE_WRITE / 2);
        self.taken.lock().unwrap().push((bytes.to_vec(), false));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Slow {
    fn drop(&mut self) {
        let _ = self.gone.send(());
    }
}

/// The bound cuts the kept log, and it is one bound for the whole log. Over a stream that takes each line in half the bound, the write comes back to its caller with two lines of an eight-line log taken at the most, and the helper begins no line past the bound: where it lets the stream go, the stream holds the lines it began inside the bound and no other.
///
/// The case rejects a bound that starts again at each line, which keeps the asking thread from its park for the log's length, and a helper that goes on through the log behind the bound, whose lines would follow the park's notice for as long as the log lasts.
#[test]
fn the_bound_cuts_the_kept_log_behind_the_line_the_stream_was_taking() {
    let kept = KeptLog::default();
    let lines = (0..8).map(|line| format!("EAL: probe line {line}\n"));
    kept.keep(lines.collect());
    let taken = Taken::default();
    let (gone, ended) = mpsc::channel();
    let slow = Slow {
        taken: Arc::clone(&taken),
        gone,
    };
    let supervisor = Logged::over(kept, Box::new(slow));
    supervisor.write_log();
    let at_return = taken.lock().unwrap().len();
    assert!(
        at_return <= 2,
        "the write came back behind {at_return} lines"
    );
    let ended = ended.recv_timeout(UNSTOPPED);
    assert_eq!(ended, Ok(()), "the helper let its stream go");
    let written = lines_of(&taken);
    let first = written.first().map(|(line, _)| line.as_str());
    assert_eq!(
        first,
        Some("EAL: probe line 0"),
        "the premise: a line went out"
    );
    assert!(
        written.len() <= 2,
        "a line begun past the bound: {written:?}"
    );
}

/// The log goes out once. A start that ends writes it behind its end record, and a containment asked behind that finds the slot empty and writes no second copy: here a `start-fail` whose stages share their slot with the program's supervisor, whose write the case then calls with the park not entered. The supervisor's handle of the error stream fills a capture of its own, which stays empty: the start's own stream is no witness of a second copy, since the helper of the start's last lines can still add a late line to it behind the start's return.
///
/// The case rejects a supervisor that holds a copy of the log of its own, and stages that leave the log in the slot they wrote it from.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_containment_behind_a_log_written_with_the_end_record_writes_no_second_copy() {
    crate::exact_child::run(ONCE, DEADLINE, || {
        let state = scratch("kept-once");
        let (err, said) = Kept::over(&state);
        let (contained, again) = Kept::over(&state);
        let supervisor = Arc::new(OnceLock::new());
        let prepare = {
            let supervisor = Arc::clone(&supervisor);
            move |process: &Process| {
                process.script.probe.set(Some(PROBE));
                let logged = Arc::new(Logged::over(process.script.kept.clone(), contained));
                let _ = supervisor.set(Arc::clone(&logged));
                Hooks {
                    supervisor: Some(logged),
                    ..Hooks::default()
                }
            }
        };
        let status = fails_over(&state, prepare, err);
        assert_eq!(status, 0, "a start that failed at its stations and freed");
        let both = || said.lock().unwrap().len() >= PROBE.lines().count();
        assert!(reaches(both), "the premise: the start wrote its log");
        let written = lines_of(&said);
        let logged = &written[..PROBE.lines().count()];
        assert_eq!(logged, probe(true), "the premise: the log, behind the end");
        let supervisor = supervisor.get().expect("the polling thread built it");
        supervisor.write_log();
        assert_eq!(lines_of(&again), Vec::new(), "a second copy of the log");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A start that ends with a nonempty native log returns its status though no reader takes its error stream: the stream is a pipe with no room that nothing reads, the log's first line never goes out, and the start's wait on its last lines ends at their bound. The end record is published and reads `ok`, and the pipe took no byte.
///
/// The case rejects a start that writes the log on its starter's thread, or ahead of its end record, where a stream no reader takes holds the release, the record or the status for good.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_ends_with_a_native_log_returns_its_status_over_an_error_stream_no_reader_takes() {
    crate::exact_child::run(UNREAD, DEADLINE, || {
        let state = scratch("kept-unread");
        let (err, taken) = stalled();
        let slot = Arc::new(OnceLock::new());
        let prepare = {
            let slot = Arc::clone(&slot);
            move |process: &Process| {
                process.script.probe.set(Some(PROBE));
                let _ = slot.set(process.script.kept.clone());
                Hooks::default()
            }
        };
        let (told, ended) = mpsc::channel();
        let served = state.clone();
        let start = std::thread::spawn(move || {
            let _ = told.send(fails_over(&served, prepare, Box::new(err)));
        });
        let status = ended.recv_timeout(UNSTOPPED);
        assert_eq!(status, Ok(0), "the start's status, inside the bound");
        start.join().expect("the start's thread ended");
        let slot: &KeptLog = slot.get().expect("the polling thread built its stages");
        assert_eq!(slot.take(), None, "the premise: the start took the log");
        let end = record(&state, "end");
        assert_eq!(value(&end, "ok"), "true", "the end record is published");
        assert!(full(&taken), "the premise: the stream took no byte");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// The program's bench gives its supervisor the slot its stages keep the environment's log in: a log put in the stages' slot, as their environment stage puts it, is what the bench's supervisor writes on its handle of the error stream where it is asked to contain, ahead of its park.
///
/// The case rejects a bench whose supervisor holds a slot of its own, which nothing fills.
#[test]
fn the_program_s_bench_gives_its_supervisor_the_slot_its_stages_keep_the_log_in() {
    run_in_scratch(BENCH, DEADLINE, || {
        let state = scratch("kept-bench");
        let (err, said) = Kept::over(&state);
        let (told, parked) = mpsc::channel();
        let at_park = Arc::clone(&said);
        // The bench is its thread's own: it binds the thread it is built on, and its supervisor parks the thread that asks it.
        let asked = std::thread::spawn(move || {
            let bench = native_bench(u32::MAX, err);
            assert!(
                bench.stages.keeps_log(),
                "the premise: the stages keep the log"
            );
            bench.stages.kept_log().keep(PROBE.to_owned());
            HELD.set(Some(Box::new(move |why: &str| {
                let at_park = at_park.lock().unwrap().clone();
                let _ = told.send((why.to_owned(), at_park));
            })));
            bench.supervisor.contain();
        });
        let (notice, at_park) = parked.recv_timeout(DEADLINE).expect("the supervisor parks");
        assert_eq!(
            notice, CONTAINED,
            "the premise: the park is the supervisor's"
        );
        assert_eq!(
            lines_at(at_park),
            probe(false),
            "the stages' log, ahead of the park"
        );
        assert_eq!(lines_of(&said), probe(false), "the log alone");
        // The asking thread is parked for the life of this process.
        std::mem::forget(asked);
    });
}

/// A stream that notes, at its first write, whether SIGINT, SIGHUP and SIGQUIT each read ignored.
struct Watching(Arc<OnceLock<bool>>);

impl std::io::Write for Watching {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let terminal = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
        let _ = self.0.set(terminal.map(handler_of) == [libc::SIG_IGN; 3]);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A client asked to contain ignores the terminal's interrupt, hangup and quit from ahead of its write of the kept log, as its park ignores them: the three signals have their default action where the supervisor is asked, and each reads ignored where the log's first line is written, ahead of the park's notice.
///
/// The case rejects a supervisor that leaves the three signals to the park, behind a write that can take its whole bound: a quit inside that bound would end a process that was asked to keep its custody.
#[test]
fn a_client_asked_to_contain_ignores_the_terminal_s_signals_from_ahead_of_its_write_of_the_log() {
    run_in_scratch(IGNORED, DEADLINE, || {
        let terminal = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
        for signal in terminal {
            crate::exact_child::default_action(signal);
        }
        let open = terminal.map(handler_of) == [libc::SIG_DFL; 3];
        assert!(
            open,
            "the premise: the three signals have their default action"
        );
        let ignored = Arc::new(OnceLock::new());
        let kept = KeptLog::default();
        kept.keep(PROBE.to_owned());
        let supervisor = Logged::over(kept, Box::new(Watching(Arc::clone(&ignored))));
        let (told, parked) = mpsc::channel();
        let asked = std::thread::spawn(move || {
            HELD.set(Some(Box::new(move |why: &str| {
                let _ = told.send(why.to_owned());
            })));
            supervisor.contain();
        });
        let notice = parked.recv_timeout(DEADLINE).expect("the supervisor parks");
        assert_eq!(
            notice, CONTAINED,
            "the premise: the park is the supervisor's"
        );
        let ignored = ignored.get().copied();
        assert_eq!(
            ignored,
            Some(true),
            "ignored where the log's first line is written"
        );
        // The asking thread is parked for the life of this process.
        std::mem::forget(asked);
    });
}

/// The supervisor's handle of the error stream as a pipe's writing end, which notes where its holder lets it go. A write through it allocates nothing.
#[cfg(debug_assertions)]
struct Piped {
    pipe: File,
    gone: Arc<AtomicBool>,
}

#[cfg(debug_assertions)]
impl std::io::Write for Piped {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.pipe.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(debug_assertions)]
impl Drop for Piped {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
    }
}

/// A park's hook that a thread of the allocation's case sets for itself.
#[cfg(debug_assertions)]
type AtPark = Box<dyn FnOnce(&str) + Send>;

/// The scene of the arms of the allocation's case that ask through the runtime's wake: `given` behind the wake of a runtime with two stages noted, whose polling thread is a stand-in that stays parked. Without `stops`, a waiter is parked on a queued get, which no polling side takes. With `stops`, a park's hook, a thread stands in that runtime's stop where the scene returns; behind the stop's return on the notice it parks as the program's starter does, with the contained notice, and its park calls that hook. Returns the supervisor that wakes ahead of `given`, and what the case reads behind the arm's parks: the waiter's request ended `Contained` and the notice names the two stages, or the stop returned the contained report with no release. The waiter and the stopping thread keep what their calls returned and stay parked for the life of the process.
///
/// The wait for the waiter's park ends once the lock counts it parked; the wait for the stopping thread ends once a lend is refused `Stopped`, which the stop's close of admission gives ahead of its wait for the notice; the wait for either thread's answer ends once the thread stored it. Each fails at the cases' deadline. A wake that tells no notice leaves the notice's read, or the stop, waiting, which the child's deadline ends. The lock's count of parked waiters is compiled for a test build without the flag `loom` alone, so the scene and the case that asks through it are compiled for such a build alone.
#[cfg(all(debug_assertions, not(loom)))]
fn behind_the_wake(
    given: Arc<dyn Supervisor>,
    stops: Option<AtPark>,
) -> (Arc<dyn Supervisor>, Box<dyn FnOnce()>) {
    let completed = [Stage::Arena, Stage::Environment];
    let limits = Limits {
        metadata_cap: 4,
        body_cap: 12,
    };
    let (runtime, supervisor, notice) = woken(Table::new(1, limits), &completed, given);
    let handle = runtime.handle();
    // What the waiting thread read: 0 until its call returns, then 1 for the contained answer and 2 for any other.
    let read = Arc::new(AtomicU8::new(0));
    let answered = {
        let read = Arc::clone(&read);
        move || {
            let answered = || read.load(Ordering::SeqCst) != 0;
            assert!(reaches(answered), "the wake reaches the waiting thread");
            read.load(Ordering::SeqCst)
        }
    };
    let Some(at_park) = stops else {
        let submitted = handle.get([7; 32], 0, handle.now_us() + 60_000_000);
        let ticket = submitted.expect("the table takes the get").ticket;
        let waiter = {
            let handle = handle.clone();
            std::thread::spawn(move || {
                let taken = handle.wait(ticket);
                let contained =
                    matches!(&taken, Woke::Done(done) if done.outcome() == Outcome::Contained);
                read.store(if contained { 1 } else { 2 }, Ordering::SeqCst);
                loop {
                    std::thread::park();
                }
            })
        };
        let parks = || handle.parked_on(ticket.entry) > 0;
        assert!(reaches(parks), "the premise: the waiter parks in its wait");
        let woke = move || {
            assert_eq!(answered(), 1, "the waiter's request ends `Contained`");
            let held = completed.to_vec();
            let told = Some(Err(StartError::Contained { held }));
            assert_eq!(notice(), told, "the notice names the completed stages");
            // The waiter is parked for the life of this process, and the runtime is kept with it: its drop would wait on a word the case has read.
            std::mem::forget((waiter, runtime));
        };
        return (supervisor, Box::new(woke));
    };
    let stopper = std::thread::spawn(move || {
        HELD.set(Some(at_park));
        let report = runtime.stop();
        let contained = report.outcome == Outcome::Contained && report.release.is_none();
        read.store(if contained { 1 } else { 2 }, Ordering::SeqCst);
        hold_once(CONTAINED)
    });
    let refused = || handle.lend().err().map(|refused| refused.cause);
    let stopping = || refused() == Some(Refusal::Stopped);
    assert!(
        reaches(stopping),
        "the premise: the thread stands in its stop"
    );
    let woke = move || {
        let stopped = answered();
        assert_eq!(stopped, 1, "the stop returns its contained report");
        // The stopping thread is parked for the life of this process.
        std::mem::forget(stopper);
    };
    (supervisor, Box::new(woke))
}

/// A client asked to contain allocates nothing from the request to its park, on the asking thread or on the helper of its log. In a child process of the case's own, the test allocator refuses every allocation of every thread from the entry of `contain` to the park's hook: the process reaches the park alive, the helper has let its stream go by then, and the stream holds the kept log's lines. A refused allocation ends a Rust process, and here it would end a client whose stop is unproven at the point where its park was to keep the memory its device may still reach.
///
/// The case rejects a supervisor that starts the helper of its log where it is asked, one whose request or wait allocates, and a helper that copies a line of the log: each meets the refusal, which aborts the child.
///
/// The second arm asks through the runtime's wake, as a port and a watchdog ask a hosted start's supervisor: over a shell with two stages noted and a waiter parked on a queued get, the wake contains the table, wakes the waiter and tells its notice ahead of the program's supervisor, under the same refusal. The waiter reads `Contained` and the notice names the two stages. That arm rejects a wake that copies the list of the completed stages for its notice, or allocates anywhere between the request and the park.
///
/// The third arm asks through the wake while a thread stands in the runtime's stop. The notice wakes that thread, its stop returns the contained report with no release, and the thread parks as the program's starter does. The refusal holds from the request until both threads have reached their park, the asking one and the stopping one. That arm rejects a stop that allocates between the notice and its return, as one that puts the unjoined thread's handle into a list does.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_client_asked_to_contain_allocates_nothing_from_the_request_to_its_park() {
    crate::exact_child::run(UNALLOCATED, DEADLINE, || {
        // The harness's own thread allocates where it begins its wait for this case and not behind it: its state reads `S` once it waits.
        let waits = || {
            let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
            let state = stat.rsplit_once(") ").map(|(_, state)| state);
            state.is_some_and(|state| state.starts_with('S'))
        };
        assert!(reaches(waits), "the premise: the harness's thread waits");
        for arm in [Asked::Itself, Asked::ThroughTheWake, Asked::WhileAStopWaits] {
            let (mut reader, pipe) = pipe();
            let gone = Arc::new(AtomicBool::new(false));
            let kept = KeptLog::default();
            kept.keep(PROBE.to_owned());
            let err = Piped {
                pipe,
                gone: Arc::clone(&gone),
            };
            let logged: Arc<dyn Supervisor> = Arc::new(Logged::over(kept, Box::new(err)));
            // The parks the arm waits for, and those reached so far: the asking thread's, and the stopping thread's where one waits.
            let parks = if arm == Asked::WhileAStopWaits { 2 } else { 1 };
            let reached = Arc::new(AtomicU8::new(0));
            let at_a_park = {
                let (reached, case) = (Arc::clone(&reached), std::thread::current());
                move || {
                    // The arm's last park is reached: the refusal ends here, ahead of the hook's own drop and of the case's reads.
                    if reached.fetch_add(1, Ordering::SeqCst) + 1 == parks {
                        refuse_every(false);
                    }
                    case.unpark();
                }
            };
            let (supervisor, woke) = match arm {
                Asked::Itself => (logged, None),
                Asked::ThroughTheWake => {
                    let (supervisor, woke) = behind_the_wake(logged, None);
                    (supervisor, Some(woke))
                }
                Asked::WhileAStopWaits => {
                    let at_its_park = at_a_park.clone();
                    let stops: AtPark = Box::new(move |_: &str| at_its_park());
                    let (supervisor, woke) = behind_the_wake(logged, Some(stops));
                    (supervisor, Some(woke))
                }
            };
            // What the asking thread's park found: 0 until it is reached, then 1 where the helper had let its stream go and 2 where it had not.
            let parked = Arc::new(AtomicU8::new(0));
            let at_park = Arc::clone(&parked);
            let asked = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |_: &str| {
                    let written = gone.load(Ordering::SeqCst);
                    at_park.store(if written { 1 } else { 2 }, Ordering::SeqCst);
                    at_a_park();
                })));
                refuse_every(true);
                supervisor.contain();
            });
            let began = Instant::now();
            while reached.load(Ordering::SeqCst) < parks {
                assert!(began.elapsed() < DEADLINE, "the supervisor parks");
                std::thread::park_timeout(Duration::from_millis(10));
            }
            let parked = parked.load(Ordering::SeqCst);
            assert_eq!(parked, 1, "the premise: the helper's write ended");
            let mut written = vec![0; PROBE.len()];
            reader.read_exact(&mut written).expect("the log's bytes");
            assert_eq!(written, PROBE.as_bytes(), "the log, under the refusal");
            if let Some(woke) = woke {
                woke();
            }
            // The asking thread is parked for the life of this process.
            std::mem::forget(asked);
        }
    });
}

/// How an arm of the allocation's case asks the program's supervisor to contain.
#[cfg(debug_assertions)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// The case asks the supervisor itself.
    Itself,
    /// The case asks through the runtime's wake, over a parked waiter.
    ThroughTheWake,
    /// The case asks through the runtime's wake while a thread stands in the runtime's stop.
    WhileAStopWaits,
}

/// The loaded stop of a start that its stop contains reads the one contained reply, and the starter allocates nothing from the containment's notice to its park. In a child process of the case's own, a served start under its guard comes up over the scripted stages, whose port's driver refuses its stop, and an asker sends a loaded stop over the requests' socket. The test allocator refuses every allocation of every thread from the driver's refusal, the port's last step ahead of its ask of the supervisor, to the starter's park, where the park's hook lifts the refusal. Inside it the runtime's wake tells the notice, the starter's stop returns on that notice, the starter writes the contained reply and parks with the contained notice. The asker reads one line, `failed code=check:contained`, and no end record stands.
///
/// The case rejects a start that forms its reply behind the notice, which meets the refusal and aborts the child, and one that parks with no reply, whose asker reads no line.
///
/// The wait for the unit's ready ends at the manager's datagram. The loaded stop's own step returns at its limit, a tenth of a second, at the latest. The wait for the park ends at the park's hook, and fails at the cases' deadline. The asker's read stands behind the park, which stands behind the reply's write, so it does not wait: it finds the line, the stream's end, or nothing.
#[cfg(debug_assertions)]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_loaded_stop_of_a_contained_start_reads_the_contained_reply_and_its_starter_allocates_nothing_to_its_park()
 {
    run_in_scratch(LOADED, DEADLINE, || {
        // The harness's own thread allocates where it begins its wait for this case and not behind it: its state reads `S` once it waits.
        let waits = || {
            let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
            let state = stat.rsplit_once(") ").map(|(_, state)| state);
            state.is_some_and(|state| state.starts_with('S'))
        };
        assert!(reaches(waits), "the premise: the harness's thread waits");
        let state = scratch("loaded-contained");
        let (manager, socket) = manager(&state);
        let ((out, _), (err, _)) = (Kept::over(&state), Kept::over(&state));
        let prepare = |process: &Process| {
            let driver_stop = Plant::Refuse(ReleaseStage::PortStop);
            process.script.plant.set(Some(driver_stop));
            // The refusal begins on the polling thread, as the driver's last act ahead of the port's ask of its supervisor.
            let refuses: Box<dyn FnMut()> = Box::new(|| refuse_every(true));
            *process.script.at_refused_stop.borrow_mut() = Some(refuses);
            let unread: Stream = Box::new(std::io::sink());
            Hooks {
                supervisor: Some(native_bench(u32::MAX, unread).supervisor),
                ..Hooks::default()
            }
        };
        // The first count, the two behind the arena's and the environment's stage, and the second behind the start's return: the start reads no third.
        let counts = [free(10), free(9), free(9), free(6)];
        let counts = Arc::new(Mutex::new(VecDeque::from(counts)));
        let read = reader(scripted(&counts));
        // What the starter's park found: 0 until it is reached, then 1 with the contained notice and 2 with any other.
        let parked = Arc::new(AtomicU8::new(0));
        let (case, at_park) = (std::thread::current(), Arc::clone(&parked));
        let served = state.clone();
        let start = std::thread::spawn(move || {
            // This closure runs on the starter's thread, where `guarded` parks: the refusal ends here, ahead of this hook's own drop and of the case's reads.
            HELD.set(Some(Box::new(move |why: &str| {
                refuse_every(false);
                at_park.store(if why == CONTAINED { 1 } else { 2 }, Ordering::SeqCst);
                case.unpark();
            })));
            let (kind, words) = start_of("serve", &served, ROUTED);
            let locked = Locked {
                kind,
                words: &words,
                credential: &credential(),
                run: RUN,
                mappings: &mappings(false),
                locks: (OwnerLock::acquire(&served).unwrap(), None),
                swept: Vec::new(),
            };
            let swept = Box::new(std::io::sink());
            let streams = Streams { out, err, swept };
            let _status = hosted_guarded(locked, prepare, &read, Some(socket.as_ref()), streams);
        });
        let mut datagram = [0; 64];
        let told = manager.recv(&mut datagram);
        let told = told.expect("the premise: the unit reports ready");
        assert_eq!(&datagram[..told], b"READY=1");
        // The scratch directory's path is longer than a socket's address holds, so the asker dials through a handle of the state directory, as the program's own asking word does.
        let held = File::open(&state).expect("the premise: the state directory opens");
        let through = format!("/proc/self/fd/{}/requests", held.as_raw_fd());
        let asker = UnixStream::connect(through);
        let mut asker = asker.expect("the premise: the requests' socket takes the asker");
        let line = b"loaded-stop --seed 7 --gets 1 --limit-ms 100\n";
        asker.write_all(line).expect("the loaded stop's line");
        let began = Instant::now();
        while parked.load(Ordering::SeqCst) == 0 {
            assert!(began.elapsed() < DEADLINE, "the starter parks");
            std::thread::park_timeout(Duration::from_millis(10));
        }
        let parked = parked.load(Ordering::SeqCst);
        assert_eq!(parked, 1, "the starter's park is the contained one");
        let still = asker.set_nonblocking(true);
        still.expect("the asker's read is set not to wait");
        let mut reply = [0; 64];
        let read = asker.read(&mut reply).map_err(|error| error.kind());
        let read = read.map(|read| &reply[..read]);
        let contained: &[u8] = b"failed code=check:contained\n";
        assert_eq!(read, Ok(contained), "the loaded stop's one reply");
        assert!(!state.join("end").exists(), "a contained start has no end");
        // The starter is parked for the life of this process.
        std::mem::forget(start);
    });
}

/// The helper of the log writes each line with SIGXFSZ, SIGPIPE and SIGTTOU blocked on itself, though the thread that made its supervisor, and with it the helper, has all three open: the stream reads, inside each write, the mask of the thread that makes it.
///
/// The case rejects a helper that keeps the mask it was started with, which is its maker's: a line of the log written to a pipe whose reader closed would then be answered with a signal whose default action ends the process that the park is there to keep.
#[test]
fn the_helper_of_the_kept_log_writes_each_line_with_the_write_signals_blocked() {
    let open = write_signals_masked();
    assert_eq!(open, [false; 3], "the premise: the maker's mask");
    let kept = KeptLog::default();
    kept.keep(PROBE.to_owned());
    let taken = Masks::default();
    let supervisor = Logged::over(kept, Box::new(Masked(Arc::clone(&taken))));
    supervisor.write_log();
    let taken = taken.lock().unwrap();
    let written = |(bytes, masked): &(Vec<u8>, [bool; 3])| (bytes.clone(), *masked);
    let written: Vec<(Vec<u8>, [bool; 3])> = taken.iter().map(written).collect();
    let blocked = |line: &str| (line.as_bytes().to_vec(), [true; 3]);
    let blocked: Vec<(Vec<u8>, [bool; 3])> = PROBE.split_inclusive('\n').map(blocked).collect();
    assert_eq!(written, blocked, "each line and its writer's mask");
}

/// A supervisor that was never asked to contain ends the helper of its log where it is dropped, as at the end of a start that finished with no containment, and joins it: the helper holds its stream while the supervisor lives and has let it go where the drop returns, with no line written and the log left in its slot for the start's own take.
///
/// The case rejects a supervisor whose helper outlives it, parked for the life of the process with its stream held, and one that asks the helper to end and does not wait for its exit.
#[test]
fn a_supervisor_never_asked_to_contain_ends_the_helper_of_its_log_and_joins_it() {
    let kept = KeptLog::default();
    kept.keep(PROBE.to_owned());
    let taken = Taken::default();
    let (gone, ended) = mpsc::channel();
    let slow = Slow {
        taken: Arc::clone(&taken),
        gone,
    };
    let supervisor = Logged::over(kept.clone(), Box::new(slow));
    let held = ended.try_recv();
    let waiting = Err(mpsc::TryRecvError::Empty);
    assert_eq!(held, waiting, "the premise: the helper holds its stream");
    drop(supervisor);
    let ended = ended.try_recv();
    assert_eq!(
        ended,
        Ok(()),
        "the helper let its stream go ahead of the drop's return"
    );
    assert!(taken.lock().unwrap().is_empty(), "no line was written");
    assert_eq!(
        kept.take().as_deref(),
        Some(PROBE),
        "the log stays in its slot"
    );
}
