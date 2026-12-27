//! The environment's kept native log on the error stream of a start that parks: a served start whose port's stop stays unproven writes it ahead of its park, the write returns inside its bound over a stream no reader takes, the log goes out once, and the program's bench gives its supervisor the slot its stages keep the log in. Each case runs in a process of its own: a start under its guard holds SIGTERM, a parked thread ends with its process, and so does a helper that stays inside a write no reader takes.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use super::super::bringup::{KeptLog, ReleaseStage};
use super::super::bringup_tests::{Hooks, Plant, Process, hosted_guarded, run_in_scratch};
use super::super::dataplane_tests::{BOOT, mappings};
use super::super::hosted::{Locked, Logged, Stream, Streams, native_bench};
use super::{
    DEADLINE, Kept, ROUTED, RUN, UNRETURNED, UNROUTED, UNSTOPPED, credential, free, full, lines_of,
    manager, reader, record, scratch, scripted, served_counts, stalled, start_of, stop_the_unit,
    value,
};
use crate::bind::{BOOT_MARK_NAME, OwnerLock};
use crate::storage::device::connect::HELD;

/// The libtest IDs of the cases, under which a child process runs each body.
const PARKED: &str = "native::hosted_tests::kept_log::a_served_start_whose_port_s_stop_stays_unproven_writes_the_kept_native_log_ahead_of_its_park";
const BOUND: &str = "native::hosted_tests::kept_log::the_write_of_the_kept_log_returns_inside_its_bound_over_an_error_stream_no_reader_takes";
const ONCE: &str = "native::hosted_tests::kept_log::a_containment_behind_a_log_written_with_the_end_record_writes_no_second_copy";
const UNREAD: &str = "native::hosted_tests::kept_log::a_start_that_ends_with_a_native_log_returns_its_status_over_an_error_stream_no_reader_takes";
const BENCH: &str = "native::hosted_tests::kept_log::the_program_s_bench_gives_its_supervisor_the_slot_its_stages_keep_the_log_in";

/// The native log the cases' environment stage keeps: a probe report of two lines.
const PROBE: &str = "EAL: probe line one\nEAL: probe line two\n";

/// The notice of the supervisor's park.
const CONTAINED: &str = "a stop of the client's dataplane stayed unproven or passed its deadline";

/// The lines of [`PROBE`] as a kept stream holds them, each with whether the end record stood where it was written.
fn probe(stood: bool) -> Vec<(String, bool)> {
    let line = |line: &str| (line.to_owned(), stood);
    PROBE.lines().map(line).collect()
}

/// A served start whose port's stop stays unproven writes the environment's kept native log on the error stream ahead of its park. The start comes up over scripted stages whose environment stage keeps a probe report of two lines, reports ready, and takes the service manager's stop; its release reaches the port's stop, whose driver refuses, and the port asks the program's supervisor to contain. The park's notice goes out with what the error stream held at that moment: both lines, in order, written while no end record stood. The start prints no end line, publishes no end record and does not return, and the mark of the boot it laid ahead of its arena stands.
///
/// The case rejects a supervisor that parks with the log unwritten, as a contained start did, and one that writes it behind the park's notice.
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
                    let _ = told.send(Some((why.to_owned(), lines_of(&said))));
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
            };
            let streams = Streams { out, err };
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
        assert_eq!(at_park, probe(false), "the kept log, ahead of the park");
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

/// The write of the kept log comes back to its caller, which then parks, though no reader takes the error stream: the stream is a pipe with no room that nothing reads, so the write of the first line never returns, and the supervisor's wait on its helper ends at the bound of a start's last lines. The log went to that one write, and the pipe took no byte of it.
///
/// The case rejects a write made on the asking thread, and one that waits on its helper with no bound: each keeps the thread from its park for as long as the stream takes nothing.
#[test]
fn the_write_of_the_kept_log_returns_inside_its_bound_over_an_error_stream_no_reader_takes() {
    crate::exact_child::run(BOUND, DEADLINE, || {
        let (err, taken) = stalled();
        let kept = KeptLog::default();
        kept.keep(PROBE.to_owned());
        let supervisor = Logged::over(kept.clone(), Box::new(err));
        let (told, returned) = mpsc::channel();
        let asked = std::thread::spawn(move || {
            supervisor.write_log();
            let _ = told.send(());
        });
        let returned = returned.recv_timeout(UNSTOPPED);
        assert_eq!(returned, Ok(()), "the write came back to its caller");
        asked.join().expect("the asking thread ended");
        assert_eq!(kept.take(), None, "the premise: the write took the log");
        assert!(full(&taken), "the premise: the stream took no byte");
    });
}

/// The log goes out once. A start that ends writes it behind its end record, and a containment asked behind that finds the slot empty and writes no second copy: here a `start-fail` whose stages share their slot with the program's supervisor, whose write the case then calls with the park not entered.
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
        let contained = Kept::beside(&said, &state);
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
        let (kind, start) = start_of("start-fail", &state, UNROUTED);
        let locked = Locked {
            kind,
            words: &start,
            credential: &credential(),
            run: RUN,
            mappings: &mappings(false),
            locks: (OwnerLock::acquire(&state).unwrap(), None),
        };
        let read = reader(scripted(&served_counts()));
        let out: Stream = Box::new(std::io::sink());
        let status = hosted_guarded(locked, prepare, &read, None, Streams { out, err });
        assert_eq!(status, 0, "a start that failed at its stations and freed");
        let written = lines_of(&said);
        let logged = &written[..written.len().min(2)];
        assert_eq!(logged, probe(true), "the premise: the log, behind the end");
        let supervisor = supervisor.get().expect("the polling thread built it");
        supervisor.write_log();
        assert_eq!(lines_of(&said), written, "a second copy of the log");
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
            let (kind, words) = start_of("start-fail", &served, UNROUTED);
            let locked = Locked {
                kind,
                words: &words,
                credential: &credential(),
                run: RUN,
                mappings: &mappings(false),
                locks: (OwnerLock::acquire(&served).unwrap(), None),
            };
            let read = reader(scripted(&served_counts()));
            let (out, err): (Stream, Stream) = (Box::new(std::io::sink()), Box::new(err));
            let status = hosted_guarded(locked, prepare, &read, None, Streams { out, err });
            let _ = told.send(status);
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
        let written = Arc::clone(&said);
        // The bench is its thread's own: it binds the thread it is built on, and its supervisor parks the thread that asks it.
        let asked = std::thread::spawn(move || {
            let bench = native_bench(u32::MAX, err);
            assert!(
                bench.stages.keeps_log(),
                "the premise: the stages keep the log"
            );
            bench.stages.kept_log().keep(PROBE.to_owned());
            HELD.set(Some(Box::new(move |why: &str| {
                let _ = told.send((why.to_owned(), lines_of(&written)));
            })));
            bench.supervisor.contain();
        });
        let (notice, at_park) = parked.recv_timeout(DEADLINE).expect("the supervisor parks");
        assert_eq!(
            notice, CONTAINED,
            "the premise: the park is the supervisor's"
        );
        assert_eq!(at_park, probe(false), "the stages' log, ahead of the park");
        assert_eq!(lines_of(&said), probe(false), "the log alone");
        // The asking thread is parked for the life of this process.
        std::mem::forget(asked);
    });
}
