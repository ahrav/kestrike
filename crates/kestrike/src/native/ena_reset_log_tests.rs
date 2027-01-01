//! A port's recovery and the driver's reset log: what the reclaim that runs the recovery waits on, where the
//! log's lines arrive, in which order and form, and what the bound of the start's writer refuses.
//!
//! Each case runs in a child of the test executable: descriptor 2 and DPDK's log stream are the process's,
//! and a case points each of them elsewhere.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::burst::{Burst, Link};
use super::burst_tests::{LOCAL, PEERS};
use super::ena::{EnaPort, Llq};
use super::ena_tests::restartable;
use super::env::Environment;
use super::handoff::tests::{DEADLINE, Kept, gated, tally};
use super::handoff::{Handoff, Tally};
use super::hosted_tests::{fill, pipe};
use super::mempool::Role;
use super::mock;
use super::pci_tests::Dir;
use super::registration_tests::{Recorder, ready, undone};
use super::wire::Wire;
use crate::exact_child;
use crate::net::Datagrams;
use crate::storage::{EngineBudget, PoolKind};

/// How long a recovery's reclaim may take while its writer's stream takes no byte, by a clock that stands
/// around the reclaim alone. The scripted recovery itself runs in milliseconds, and a write that waits on
/// the stream stands until the case reads it. A thread the host leaves unscheduled inside the call counts
/// against the bound as well.
const BOUND: Duration = Duration::from_secs(2);

/// How long the reader of a full pipe waits for the reclaim's return before it reads the pipe, which lets a
/// replay that stands in a write go. A round whose reader waited this long fails. It is shorter than the
/// recovery watch's minute, so such a round fails by the case's assertion and not by the watch.
const RESCUE: Duration = Duration::from_secs(30);

/// The runs of each timed case.
const ROUNDS: usize = 20;

/// The lines the linked driver writes at a re-initialization, and a third of the case's own.
const LOG: &str = "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\n\
                   ENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n\
                   ENA_DRIVER: ena_device_init(): the case's third line\n";

/// Points DPDK's log stream at `/dev/null` for the child's life. A detached port's ID names no port, so the
/// ethdev library logs each call a recovery's service makes with it. Those lines are no part of the reset
/// log: the service writes them outside the capture of a driver's re-initialization, and a scripted driver
/// runs no capture.
pub(super) fn dpdk_lines_leave_standard_error() {
    // SAFETY: both arguments are C strings, and the stream is never closed, so DPDK may write to it for
    // the child's life.
    let null = unsafe { libc::fopen(c"/dev/null".as_ptr(), c"w".as_ptr()) };
    assert!(
        !null.is_null(),
        "premise: `/dev/null` opens for DPDK's lines"
    );
    // SAFETY: `null` is an open stream, and the child's one thread sets DPDK's log stream.
    assert_eq!(unsafe { sys::rte_openlog_stream(null.cast()) }, 0);
}

/// Gives `port` the writer `lines` for its reset log, as a start gives its port the start's writer.
fn handed<'l>(mut port: EnaPort<'l>, lines: &'l Handoff) -> EnaPort<'l> {
    port.replay_to(lines);
    port
}

/// A scripted driver reset and the error number its restart step ends with.
type Reset = (libc::c_int, i32);

/// The driver's reset fails, so the step ends behind the log's hand-over.
const FAILED: Reset = (-libc::EIO, libc::EIO);

/// The driver's reset returns zero. Over a log that names no placement the step then ends at its placement
/// check, so the row shows a reset that returned zero and no restart that succeeded.
const UNPLACED: Reset = (0, libc::ENOTSUP);

/// One recovery of a detached port whose writer is `lines`, through its transport's reclaim, the call an
/// owner's poll makes each turn. The scripted driver's re-initialization writes `log` and returns `rc`, and
/// the step ends with the error number `error` and no native call: behind the log's hand-over where the
/// reset failed ([`FAILED`]), at the placement check where it returned zero ([`UNPLACED`]). Either way the
/// restart fails and the recovery leaves the link down behind a second proven stop. `returned` is told how
/// long the reclaim took as the reclaim returns, ahead of the fixture's own checks and its undoing.
fn recovered(lines: &Handoff, log: &str, (rc, error): Reset, returned: impl FnOnce(Duration)) {
    let (env, packets) = (Environment::detached(), mock::arena());
    let mut registration = ready(&env, packets);
    let dir = Dir::new(0x0406, Some(true));
    let supervisor = Arc::new(Recorder::new());
    let attached = Llq {
        entry: 128,
        push: 96,
    };
    let port = restartable(&dir, &mut registration, false, Arc::clone(&supervisor))
        .driver_reset(attached, rc, log);
    let port = handed(port, lines);
    let pools = [
        mock::arena_pool(packets, PoolKind::PacketHeader, Role::Header).state,
        mock::payload_pool(packets, 8).state,
        mock::arena_pool(packets, PoolKind::PacketReceive, Role::Receive).state,
    ];
    let wire = Wire::new(LOCAL, &PEERS, &mut EngineBudget::unlimited()).unwrap();
    let (watch, mut budget) = (mock::watch(), EngineBudget::unlimited());
    let mut burst = Burst::new(port, wire, pools, &registration, watch, 8, &mut budget).unwrap();
    burst.port().request_reset();
    let began = Instant::now();
    burst.reclaim();
    returned(began.elapsed());
    assert_eq!(burst.link(), Link::Down, "the restart failed");
    let report = burst.report();
    assert_eq!((report.resets, report.restart_error), (1, Some(error)));
    let mut port = burst.into_port();
    let proof = port.stop_proof().expect("the failed restart stopped");
    registration.device_stopped(proof).unwrap();
    let _undone = undone(registration);
    assert_eq!(supervisor.requests(), 0, "no containment was asked");
}

const WAITS: &str =
    "native::ena_reset_log_tests::a_recovery_s_reclaim_returns_while_standard_error_takes_no_byte";

/// Standard error is a pipe with room for no byte that nobody reads, and the port's writer stands in front of
/// a duplicate of it, as the serving command's does. The reclaim that runs the recovery returns inside
/// [`BOUND`]: a replay that writes the descriptor on the polling thread stands until the pipe is read, and
/// the case reads it only once the reclaim has returned or [`RESCUE`] has passed, and a round that needed
/// the rescue fails. From then on the reader keeps up, and the log's lines arrive whole and in order behind
/// the fill.
#[test]
fn a_recovery_s_reclaim_returns_while_standard_error_takes_no_byte() {
    exact_child::run(WAITS, 4 * DEADLINE, || {
        dpdk_lines_leave_standard_error();
        for round in 0..ROUNDS {
            let (mut unread, stalled) = pipe();
            fill(&stalled);
            let (returned, returns) = mpsc::channel::<Duration>();
            let reader = std::thread::spawn(move || {
                let took = returns.recv_timeout(RESCUE).ok();
                let mut arrived = Vec::new();
                unread.read_to_end(&mut arrived).expect("the pipe ends");
                (took, arrived)
            });
            // The sender moves into the body, so a body that unwinds ahead of its reclaim lets the reader go.
            let ended = exact_child::on_standard_error(stalled.as_fd(), move || {
                let error = io::stderr().as_fd().try_clone_to_owned().unwrap();
                let lines = Handoff::over(File::from(error), "reset-log-waits", 16, 4096).unwrap();
                recovered(&lines, LOG, FAILED, |took| {
                    let _ = returned.send(took);
                });
                lines.finish(DEADLINE)
            });
            drop(stalled);
            let (took, arrived) = reader.join().expect("the reader ends");
            let ended = ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            assert!(
                took.is_some_and(|took| took < BOUND),
                "round {round}: the reclaim took {took:?} while standard error took no byte, and `None` is \
                 one that stood until the pipe was read"
            );
            let fill = arrived.iter().take_while(|&&byte| byte == b'.').count();
            assert_eq!(
                String::from_utf8_lossy(&arrived[fill..]),
                LOG,
                "round {round}: the log behind the fill"
            );
            assert_eq!(ended, tally(3, 0, 3, 0), "round {round}");
        }
    });
}

const ARRIVES: &str = "native::ena_reset_log_tests::\
     a_reset_log_reaches_its_start_s_writer_line_for_line_and_standard_error_takes_none_of_it";

/// A stream that takes a write whole where the write is one line, its one line feed at its end, and refuses
/// every other write. Behind a handoff, whose drain thread gives its stream each taken line in one write, a
/// refused write is a line the hand-over did not offer as one.
struct OneLineAWrite(Kept);

impl Write for OneLineAWrite {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match bytes.iter().position(|&byte| byte == b'\n') {
            Some(feed) if feed + 1 == bytes.len() => self.0.write(bytes),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// The log a recovery's re-initialization wrote reaches the stream of the writer its start gave the port:
/// every line whole and in the log's order, each offered as one line, and descriptor 2 takes no byte of it.
/// The stream takes each write at once, as a reader that keeps up does, and takes it only where it is one
/// line ([`OneLineAWrite`]), so a hand-over whose writes end anywhere but behind a line's feed fails. The
/// first log holds a line of 1,500 bytes, an empty line and two lines that differ in their last byte alone;
/// its expected bytes are the log's own. The second log ends without a line feed, and its last line arrives
/// with one, as the writer's every line does; it is the log of a driver reset that returned zero, where the
/// others are logs of a reset that failed. The third log holds a line of the writer's bound, 4,096 bytes
/// with its feed, then a line one byte longer and a short line: the writer has room for all three, takes the
/// first and the last and refuses the longer one whole, counted once, and no byte of it reaches the stream
/// or descriptor 2. The fourth log is empty, as a capture's is where its stream did not open: the writer is
/// offered no line.
#[test]
fn a_reset_log_reaches_its_start_s_writer_line_for_line_and_standard_error_takes_none_of_it() {
    exact_child::run(ARRIVES, 2 * DEADLINE, || {
        dpdk_lines_leave_standard_error();
        let whole = format!("first\n{}\n\nlast a\nlast b\n", "x".repeat(1500));
        let at_the_bound = format!("{}\n", "a".repeat(4095));
        let past = format!("{at_the_bound}{}\nshort\n", "b".repeat(4096));
        let around = format!("{at_the_bound}short\n");
        for (log, reset, arrives, taken, refused) in [
            (whole.as_str(), FAILED, whole.as_str(), 5, 0),
            ("one\ntwo", UNPLACED, "one\ntwo\n", 2, 0),
            (past.as_str(), FAILED, around.as_str(), 2, 1),
            ("", FAILED, "", 0, 0),
        ] {
            let kept = Kept::default();
            let stream = OneLineAWrite(kept.clone());
            let lines = Handoff::over(stream, "reset-log-arrives", 16, 4096).unwrap();
            let (mut error, writes) = pipe();
            let recovery = exact_child::on_standard_error(writes.as_fd(), || {
                recovered(&lines, log, reset, |_| ());
            });
            drop(writes);
            recovery.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            let ended = lines.finish(DEADLINE);
            let mut stray = String::new();
            error.read_to_string(&mut stray).expect("the pipe ends");
            assert_eq!(kept.text(), arrives, "the writer's stream");
            assert_eq!(ended, tally(taken, refused, taken, 0));
            assert_eq!(stray, "", "descriptor 2 took no byte of the log");
        }
    });
}

const COUNTED: &str = "native::ena_reset_log_tests::\
     a_reset_log_past_its_writer_s_bound_is_refused_line_by_line_and_counted";

/// The writer holds four lines beside the one its drain thread writes, and its stream takes no byte until
/// the case says so. With a line of the case's own in the drain thread's hand, a recovery whose log has nine
/// lines returns from its reclaim inside [`BOUND`] with the log's first four lines taken and its last five
/// refused, each counted: four is the queue's room and five the rest of nine. Descriptor 2, a pipe of the
/// case's own with room for all nine, takes no byte of a refused line. Once the stream takes bytes it
/// holds the case's line and those four in order, and no later line. A hand-over that ends at its first
/// refused line counts one refusal.
#[test]
fn a_reset_log_past_its_writer_s_bound_is_refused_line_by_line_and_counted() {
    exact_child::run(COUNTED, 4 * DEADLINE, || {
        dpdk_lines_leave_standard_error();
        let log: String = (1..=9).map(|line| format!("line {line}\n")).collect();
        for round in 0..ROUNDS {
            let (stream, begun, say, kept) = gated();
            let lines = Handoff::over(stream, "reset-log-counted", 4, 4096).unwrap();
            let mut own = &lines;
            own.write_all(b"the case's own line\n").unwrap();
            let standing = begun.recv_timeout(DEADLINE);
            standing.expect("the drain thread stands in its first write");
            let (mut error, writes) = pipe();
            let mut took = None;
            let recovery = exact_child::on_standard_error(writes.as_fd(), || {
                recovered(&lines, &log, FAILED, |reclaim| took = Some(reclaim));
            });
            drop(writes);
            recovery.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            let at_the_bound: Tally = lines.tally();
            assert_eq!(at_the_bound, tally(5, 5, 0, 0), "round {round}");
            assert!(
                took.is_some_and(|took| took < BOUND),
                "round {round}: the reclaim took {took:?}"
            );
            let mut stray = String::new();
            error.read_to_string(&mut stray).expect("the pipe ends");
            assert_eq!(
                stray, "",
                "round {round}: descriptor 2 took no refused line"
            );
            drop(say);
            assert_eq!(lines.finish(DEADLINE), tally(5, 5, 5, 0), "round {round}");
            let arrived = "the case's own line\nline 1\nline 2\nline 3\nline 4\n";
            assert_eq!(kept.text(), arrived, "round {round}");
        }
    });
}

#[cfg(all(debug_assertions, not(loom)))]
const REFUSED: &str = "native::ena_reset_log_tests::\
     a_re_initialization_refused_every_allocation_behind_its_log_s_copy_ends_with_its_own_error_and_stops_again";

/// A port's re-initialization whose allocator refuses every allocation behind the copy of its log ends
/// with the step's own error, and a fresh stop of the port gives its proof. The driver's
/// re-initialization turns the function's bus mastering back on, so an allocation that fails behind it
/// would end the process ahead of the stop that follows a failed restart. In a child process of the
/// case's own, a reset port that was attached with a low-latency entry of 128 bytes is re-initialized
/// over a scripted driver, which copies its log and then has the test allocator refuse every
/// allocation of the process until the step has returned. One row's reset returns zero with a
/// low-latency report of another entry size, 256 bytes, to a port that was lent no writer: the step
/// ends at its placement check. The other row's reset fails with an I/O error over a log of two lines,
/// the second with no line feed, to a port that was lent a writer: the step ends with that error, and
/// the writer, whose copy of each line was refused, counts the two lines as refused and takes none of
/// them; the one line it took and wrote is the case's own, ahead of the step.
/// Behind each step the refusal is lifted, a stop of the port proves again, and the registration takes
/// its proof.
///
/// The case rejects a reading of the placements that lists them first, and a last line that is formed
/// with its line feed ahead of the writer's copy: each asks the allocator for memory, which ends the
/// child at the refusal.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_re_initialization_refused_every_allocation_behind_its_log_s_copy_ends_with_its_own_error_and_stops_again()
 {
    use super::burst::Port;
    use super::ena::PortError;
    use crate::instrument::{refuse_behind, refuse_every};
    exact_child::run(REFUSED, 2 * DEADLINE, || {
        super::env::init_tests::harness_waits();
        dpdk_lines_leave_standard_error();
        let other = "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 256B\n\
                     ENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n";
        let unfinished = "ENA_DRIVER: ena_device_init(): a first line\n\
                          ENA_DRIVER: ena_device_init(): a last line with no line feed";
        let failed = PortError::Native("reset", -libc::EIO);
        let rows = [
            ("another entry size", other, UNPLACED, PortError::Llq, 0),
            ("a failed reset", unfinished, FAILED, failed, 2),
        ];
        for (what, log, (rc, errno), error, offered) in rows {
            let (env, packets) = (Environment::detached(), mock::arena());
            let mut registration = ready(&env, packets);
            let dir = Dir::new(0x0402, Some(true));
            let supervisor = Arc::new(Recorder::new());
            let attached = Llq {
                entry: 128,
                push: 96,
            };
            let lines = Handoff::over(Kept::default(), "refused-replay", 16, 4096).unwrap();
            // The premise of a refusal that covers the process: the writer's thread has started and stands in its wait for a line. It wrote the case's own line, so its start, which allocates, lies behind it.
            (&lines).write_all(b"the case's own line\n").unwrap();
            let waits = super::hosted_tests::reaches(|| lines.tally().written == 1);
            assert!(waits, "{what}: the premise: the writer's thread waits");
            let port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor));
            let port = port.reinitializing(attached, move || {
                let copy = log.to_owned();
                refuse_behind(0);
                (rc, copy)
            });
            let mut port = match offered {
                0 => port,
                _ => handed(port, &lines),
            };
            assert_eq!(Port::reset(&mut port), Ok(()), "{what}");
            let step = Port::reinitialize(&mut port);
            refuse_every(false);
            assert_eq!(step, Err(errno), "{what}: the step's own error");
            assert_eq!(port.restart_error(), Some(error), "{what}");
            assert!(Port::stop(&mut port).is_ok(), "{what}: a fresh stop");
            let proof = port.stop_proof().expect("the stop proves again");
            registration.device_stopped(proof).unwrap();
            drop(port);
            let counted = lines.finish(DEADLINE);
            assert_eq!(
                counted,
                tally(1, offered, 1, 0),
                "{what}: the lines refused"
            );
            let _undone = undone(registration);
            assert_eq!(supervisor.requests(), 0, "{what}: no containment was asked");
        }
    });
}

#[cfg(all(debug_assertions, not(loom)))]
const UNCLEARED: &str = "native::ena_reset_log_tests::\
     a_failed_restart_whose_second_clear_fails_asks_its_containment_with_every_allocation_refused";

/// A failed restart is answered with a second stop, and where that stop's clear of the bus mastering
/// fails, the function stays in reach of memory and the port asks its supervisor to contain. The road
/// from the failed clear to that request allocates nothing that can end the process. In a child process
/// of the case's own, a reset port that claims an address, shares its environment's registrations and
/// was lent a writer is re-initialized over a scripted driver. The driver's reset makes the function's
/// command register read all zeroes, so that the next clear fails at its first read, has the test
/// allocator refuse every allocation of the process, and fails. The refusal stands across the second
/// stop. That stop ends unproven with one containment asked, the environment names a lost port with
/// the words it keeps where the address's copy was refused, and the writer counts three refused lines
/// and no taken one behind the case's own: the two of the reset's log and the line of the stop that is
/// not shown.
///
/// The case rejects a line of the failed clear that is an owned string, at the clear's error, at the
/// function's address or at the whole line, and a record of the lost port that copies the address by
/// an allocation that cannot fail: each ends the child at the refusal, ahead of the containment.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_failed_restart_whose_second_clear_fails_asks_its_containment_with_every_allocation_refused() {
    use std::os::unix::fs::FileExt;

    use super::burst::{Port, Unproven};
    use super::ena::PortError;
    use super::env::UNNAMED;
    use crate::instrument::{refuse_behind, refuse_every};
    exact_child::run(UNCLEARED, 2 * DEADLINE, || {
        super::env::init_tests::harness_waits();
        dpdk_lines_leave_standard_error();
        let (env, packets) = (Environment::detached(), mock::arena());
        let mut registration = ready(&env, packets);
        let dir = Dir::new(0x0402, Some(true));
        let supervisor = Arc::new(Recorder::new());
        let attached = Llq {
            entry: 128,
            push: 96,
        };
        let lines = Handoff::over(Kept::default(), "refused-clear", 16, 4096).unwrap();
        // The premise of a refusal that covers the process: the writer's thread has started and stands in its wait for a line.
        (&lines).write_all(b"the case's own line\n").unwrap();
        let waits = super::hosted_tests::reaches(|| lines.tally().written == 1);
        assert!(waits, "the premise: the writer's thread waits");
        let config = File::options()
            .write(true)
            .open(dir.path().join("config"))
            .unwrap();
        let port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor));
        let port = port.reinitializing(attached, move || {
            let copy = "ENA_DRIVER: ena_device_init(): a first line\n\
                        ENA_DRIVER: ena_device_init(): a last line\n"
                .to_owned();
            config.write_all_at(&[0, 0], 4).unwrap();
            refuse_behind(0);
            (-libc::EIO, copy)
        });
        let port = port.claiming("0000:00:1d.0").sharing(env.registrations());
        let mut port = handed(port, &lines);
        assert_eq!(Port::reset(&mut port), Ok(()));
        assert_eq!(
            dir.command() & 0x0004,
            0x0004,
            "the premise: the reset turned bus mastering on"
        );
        let step = Port::reinitialize(&mut port);
        let stopped = Port::stop(&mut port);
        refuse_every(false);
        assert_eq!(step, Err(libc::EIO), "the step's own error");
        assert_eq!(
            port.restart_error(),
            Some(PortError::Native("reset", -libc::EIO))
        );
        assert_eq!(stopped, Err(Unproven), "the second stop's clear failed");
        assert_eq!(supervisor.requests(), 1, "one containment was asked");
        assert!(port.stop_proof().is_none(), "the lost port gives no proof");
        assert_eq!(env.registrations().lost_port(), Some(UNNAMED));
        assert_eq!(
            lines.tally(),
            tally(1, 3, 1, 0),
            "the reset's two lines and the line of the stop that is not shown, each refused"
        );
    });
}

#[cfg(all(debug_assertions, not(loom)))]
const UNRESET: &str = "native::ena_reset_log_tests::\
     a_stop_whose_reset_leaves_the_function_in_reach_asks_its_containment_with_every_allocation_refused";

/// A port's stop resets its function behind the clear of its bus mastering, and a reset can leave the
/// command register other than the clear left it: the clear that stands ahead of the reset is no proof
/// behind it. Where neither the device's own reset nor the kernel's is shown, the port is lost and asks
/// its supervisor to contain, and from a reset that left the function in reach to that request the stop
/// allocates nothing that can end the process. In a child process of the case's own, a configured port
/// over a file-backed function and a scripted device, which claims an address, shares its environment's
/// registrations and was lent a writer, is stopped twice over, once a row.
///
/// In the first row the device never shows its own reset, so the stop goes on to the kernel's. The
/// clear of the bus mastering behind the kernel's reset fails: between its write and its read-back the
/// command register is made to read all zeroes, and the test allocator refuses every allocation of the
/// process from there on. In the second row the device's own reset runs, and where the stop ends it the
/// command register is made to read bus mastering on, as a reset that restored it would leave it, and
/// the refusal is set; the read-back finds bus mastering set, and the kernel's reset finds no queue
/// address standing.
///
/// Each stop ends unproven with one containment asked and no proof, the environment names a lost port
/// by the words it keeps where the address's copy was refused, and the writer counts one line refused
/// and none taken behind the case's own: the line of the stop that is not shown.
///
/// The case rejects a refusal of either reset that is an owned text, at the register it names, at the
/// clear's error or where the two refusals are joined: each meets the allocator's refusal, which ends
/// the child with the function in reach and no containment asked.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_stop_whose_reset_leaves_the_function_in_reach_asks_its_containment_with_every_allocation_refused()
 {
    use std::cell::Cell;
    use std::os::unix::fs::FileExt;
    use std::rc::Rc;

    use super::burst::{Port, Unproven};
    use super::ena_reset::tests::{Act, Card};
    use super::env::UNNAMED;
    use crate::instrument::refuse_every;
    exact_child::run(UNRESET, 2 * DEADLINE, || {
        super::env::init_tests::harness_waits();
        dpdk_lines_leave_standard_error();
        for kernel in [true, false] {
            let row = if kernel {
                "a clear that fails behind the kernel's reset"
            } else {
                "bus mastering found on behind the device's reset"
            };
            let (env, packets) = (Environment::detached(), mock::arena());
            let mut registration = ready(&env, packets);
            // Memory decoding and bus mastering on, with a capability list that states the function-level reset.
            let dir = Dir::new(0x0406, Some(true));
            let supervisor = Arc::new(Recorder::new());
            let lines = Handoff::over(Kept::default(), "refused-reset", 16, 4096).unwrap();
            // The premise of a refusal that covers the process: the writer's thread has started and stands in its wait for a line.
            (&lines).write_all(b"the case's own line\n").unwrap();
            let waits = super::hosted_tests::reaches(|| lines.tally().written == 1);
            assert!(waits, "{row}: the premise: the writer's thread waits");
            let config = File::options()
                .write(true)
                .open(dir.path().join("config"))
                .unwrap();
            let card = Rc::new(Card::default());
            card.reserve(8);
            let port = restartable(&dir, &mut registration, false, Arc::clone(&supervisor));
            let port = if kernel {
                // The device's own reset is never shown, and the kernel's is the write of the function's `reset`.
                card.resets.set(false);
                *card.kernel.borrow_mut() = Some(dir.path().join("reset"));
                port.driver_stop(move |function| {
                    let config = config.try_clone().unwrap();
                    function.stall_before_readback(move || {
                        config.write_all_at(&[0, 0], 4).unwrap();
                        refuse_every(true);
                    });
                    0
                })
            } else {
                let ended = Cell::new(false);
                *card.observer.borrow_mut() = Some(Box::new(move |act| {
                    if act == Act::Control(0) && !ended.replace(true) {
                        config.write_all_at(&0x0406u16.to_le_bytes(), 4).unwrap();
                        refuse_every(true);
                    }
                }));
                port
            };
            let address = if kernel {
                "0000:00:1b.0"
            } else {
                "0000:00:1c.0"
            };
            let port = port
                .device(Rc::clone(&card))
                .claiming(address)
                .sharing(env.registrations());
            let mut port = handed(port, &lines);
            let stopped = Port::stop(&mut port);
            refuse_every(false);
            assert_eq!(stopped, Err(Unproven), "{row}");
            assert_eq!(supervisor.requests(), 1, "{row}: one containment was asked");
            assert!(
                port.stop_proof().is_none(),
                "{row}: a lost port gives no proof"
            );
            assert_eq!(env.registrations().lost_port(), Some(UNNAMED), "{row}");
            assert_eq!(
                lines.tally(),
                tally(1, 1, 1, 0),
                "{row}: the line of the stop that is not shown, refused"
            );
            let live = dir.command() & 0x0004 != 0;
            assert_eq!(live, !kernel, "{row}: the register as the row left it");
        }
    });
}
