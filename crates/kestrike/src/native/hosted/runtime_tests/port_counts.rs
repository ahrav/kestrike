//! The client port's six counts and their instant in the hosted client's counters.
//!
//! The cases over the mock port run the runtime's body on the case's own thread, over the native transport on a mock port, so each turn is the body's own and the case reads the handle between two turns: which turn took a note, and which turn's look wrote, is the case's to say. The cases over the two other transports start a polling thread.

use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::super::handle::{Counters, Handle, Shell};
use super::super::runtime::{OnLoan, PORT_READ_INTERVAL_US, Parts, serve};
use super::{Custody, Gate, Scripted, dark_start, link_config, link_up};
use crate::native::burst_tests::{LOCAL, PEERS};
use crate::native::mock::{self, Counted, Forged, MockPort, iova};
use crate::native::{Burst, BurstReport, Link, PortCounts, RecoveryWatch, Role, Wire};
use crate::net::driver::Outcome;
use crate::net::driver_tests::heap_arena;
use crate::net::{PacketPool, Releases};
use crate::storage::{EngineBudget, PoolKind, PoolSpec};

/// The counts a case's mock port answers: six distinct numbers, so a count carried in another's place shows.
pub(super) const SIX: PortCounts = PortCounts {
    allowances: [Some(11), Some(22), Some(33), Some(44), Some(55)],
    rx_missed: Some(66),
};

/// The six counts of `counts`, in the contract's order.
pub(super) fn six(counts: PortCounts) -> [Option<u64>; 6] {
    let [bw_in, bw_out, pps, conntrack, linklocal] = counts.allowances;
    [bw_in, bw_out, pps, conntrack, linklocal, counts.rx_missed]
}

/// The snapshot's seven members of the port, in the contract's order: the six counts, then the instant.
pub(super) fn seven(counters: &Counters) -> [Option<u64>; 7] {
    [
        counters.bw_in_allowance_exceeded,
        counters.bw_out_allowance_exceeded,
        counters.pps_allowance_exceeded,
        counters.conntrack_allowance_exceeded,
        counters.linklocal_allowance_exceeded,
        counters.rx_missed,
        counters.port_read_us,
    ]
}

/// Runs the runtime's body on this thread over the native transport on a mock port whose reads of its counts answer `counts` and which `port` configures further, and returns the burst's link and the recoveries it began once the body has ended. `step` runs between two turns with the port's script, the handle and the count of the turns finished, and the body ends behind the step that answers false. The runtime never sleeps between two turns.
pub(super) fn over_mock_port(
    counts: PortCounts,
    port: impl FnOnce(&mut MockPort),
    step: impl FnMut(&Counted, &Handle, u32) -> bool,
) -> (Link, u64) {
    let (link, report) = over_watched_mock_port(counts, port, mock::watch(), |_| {}, step);
    (link, report.resets)
}

/// [`over_mock_port`] with `watch` as the watch each recovery of the burst runs under, and with `lent` run on the handle once the body stands built, ahead of its first turn. Returns the burst's link and its whole report once the body has ended.
pub(super) fn over_watched_mock_port(
    counts: PortCounts,
    port: impl FnOnce(&mut MockPort),
    watch: RecoveryWatch,
    lent: impl FnOnce(&Handle),
    mut step: impl FnMut(&Counted, &Handle, u32) -> bool,
) -> (Link, BurstReport) {
    const RING: u32 = 8;
    let mut config = link_config();
    let batch = config.clients[0].batch;
    // The engine's client holds its control reserve to the port's receive ring plus its batch.
    config.dataplane.reserve = RING + batch;
    let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
    (config.dataplane.pools.iter_mut().find(receive))
        .expect("the link's configuration has a receive pool")
        .count += RING;
    config.idle_sleep_us = 0;
    let valid = config.validate().expect("the configuration is valid");
    let (table, charged) = valid.table();
    let shell = Shell::new(table);
    let handle = shell.handle();
    let mut unlimited = EngineBudget::unlimited();
    let arena = heap_arena(&charged.config.dataplane.pools, &mut unlimited);
    let arena = &*Box::leak(Box::new(arena));
    arena.backing().base().as_ptr().expose_provenance();
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload = mock::payload_pool(arena, 8);
    let receive = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let reserve = charged.config.dataplane.reserve;
    let view = PacketPool::new(arena, PoolKind::PacketReceive, reserve);
    let view = &*Box::leak(Box::new(view.expect("the arena's receive view")));
    let releases = Releases::new(charged.config.clients[0].caps.slots, &mut unlimited);
    let releases = &*Box::leak(Box::new(releases.expect("the release board")));
    let script = Rc::new(Counted::default());
    script.counts.set(counts);
    let mut mock_port = MockPort {
        ring: RING,
        receive: Some(receive.state),
        counted: Some(Rc::clone(&script)),
        ..MockPort::open()
    };
    port(&mut mock_port);
    let wire = Wire::new(LOCAL, &PEERS, &mut unlimited).expect("the wire");
    let translation = &*Box::leak(Box::new(Forged(iova, || true)));
    let pools = [header.state, payload.state, receive.state];
    let batch = batch as usize;
    let burst = Burst::new(
        mock_port,
        wire,
        pools,
        translation,
        watch,
        batch,
        &mut unlimited,
    );
    let mut burst = burst.expect("the burst stands over the mock port");
    let nonce = |nonce: &mut [u8; 16]| {
        *nonce = [0xC0; 16];
        Ok(())
    };
    let parts = Parts {
        view,
        releases,
        arena,
    };
    let (mut budget, mut turns) = (charged.budget, 0);
    let between = |_| {
        turns += 1;
        if !step(&script, &handle, turns) {
            shell.lock.close();
        }
    };
    let loan = OnLoan::port(&mut burst);
    let served = serve(
        &charged,
        &shell,
        loan,
        parts,
        &mut budget,
        nonce,
        || lent(&handle),
        between,
    );
    assert_eq!(served, Ok(()), "the body ran to the close of admission");
    (burst.link(), burst.report())
}

/// Each count is carried. Over the native transport on the mock port, through the loan's second word, the shell's one write and the handle's snapshot, a read gives each of the six as the number the port gave, six distinct numbers each in its own member. Until the first read all seven are absent; the first call leaves the note and the next finished turn makes the one read. The instant is the clock's ahead of the read's device call: it stands at or past the caller's own instant ahead of that turn, and the whole time the port's read held the thread stands between it and the clock behind the turn. A report that wrote every count as zero, or every count absent, fails here, and so does an instant taken behind the read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_read_of_the_mock_port_gives_each_of_the_six_as_the_number_the_port_gave() {
    const HELD: Duration = Duration::from_millis(2);
    let mut bound_us = 0;
    let ended = over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            let counters = handle.counters();
            if turn == 1 {
                assert_eq!(seven(&counters), [None; 7], "no read was made yet");
                assert_eq!(script.reads.get(), 0, "the first turn found no note");
                script.pause.set(HELD);
                bound_us = handle.now_us();
                return true;
            }
            let behind_us = handle.now_us();
            assert_eq!(seven(&counters)[..6], six(SIX));
            let read_us = counters.port_read_us.expect("the instant dates the read");
            assert!(
                bound_us <= read_us,
                "a read at {read_us}, behind {bound_us}"
            );
            assert!(
                read_us + HELD.as_micros() as u64 <= behind_us,
                "an instant of {read_us} is the clock's ahead of a read that ended by {behind_us}"
            );
            assert_eq!(script.reads.get(), 1, "the turn behind the note read once");
            false
        },
    );
    assert_eq!(ended, (Link::Up, 0), "the port stood valid throughout");
}

/// Each absent by itself. With the port scripted to give one of the six absent, for each of the six in turn, that one reads absent and the other five read their numbers, and the instant dates the read all the same. A count the port gave as zero reads zero and not absent.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_of_the_six_reads_absent_by_itself_beside_the_other_five_numbers() {
    let read = |scripted: PortCounts| {
        let mut read = None;
        over_mock_port(
            scripted,
            |_| {},
            |_, handle, turn| {
                read = Some(handle.counters());
                turn < 2
            },
        );
        read.expect("two turns finished")
    };
    for absent in 0..6 {
        let mut scripted = SIX;
        match absent {
            5 => scripted.rx_missed = None,
            at => scripted.allowances[at] = None,
        }
        let counters = read(scripted);
        let mut expected = six(SIX);
        expected[absent] = None;
        assert_eq!(seven(&counters)[..6], expected, "count {absent} absent");
        assert!(
            counters.port_read_us.is_some(),
            "the read is dated with count {absent} absent"
        );
    }
    let zeros = PortCounts {
        allowances: [Some(0); 5],
        rx_missed: Some(0),
    };
    assert_eq!(seven(&read(zeros))[..6], [Some(0); 6]);
}

/// The clock of `handle` once it reads past `instant_us`.
fn past(handle: &Handle, instant_us: u64) -> u64 {
    loop {
        let now_us = handle.now_us();
        if now_us > instant_us {
            return now_us;
        }
        std::hint::spin_loop();
    }
}

/// The instant. With no call of the counters no read is made, over three turns. The first call's note has the next turn read, once: the turn behind that one, with no call between, reads nothing, so one note asks one read. That read's instant stands at or past the caller's instant ahead of the call. Looks inside one interval make no second read: the snapshot keeps the first read's six and its instant, and the note the last of them left is dropped, so the turn behind the interval's end, with no call between, reads nothing. A call behind the interval has the next turn read again: the six are the second read's alone, a count that read gave absent among them, and its instant stands an interval or more behind the first and at or past the caller's later instant.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_port_is_read_on_a_note_once_an_interval_and_the_instant_dates_each_read() {
    const LATER: PortCounts = PortCounts {
        allowances: [Some(111), Some(222), None, Some(444), Some(555)],
        rx_missed: Some(666),
    };
    let (mut first_us, mut bound_us) = (0, 0);
    over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            let reads = script.reads.get();
            match turn {
                1..=3 => {
                    assert_eq!(reads, 0, "turn {turn}: no call of the counters, no read");
                    if turn == 3 {
                        bound_us = handle.now_us();
                        assert_eq!(seven(&handle.counters()), [None; 7]);
                    }
                }
                4 => assert_eq!(reads, 1, "the turn behind the first note read once"),
                5 => {
                    let counters = handle.counters();
                    assert_eq!(reads, 1, "one note asks one read");
                    assert_eq!(seven(&counters)[..6], six(SIX));
                    first_us = counters.port_read_us.expect("the instant dates the read");
                    assert!(bound_us <= first_us, "{first_us} behind {bound_us}");
                    bound_us = past(handle, first_us);
                    script.counts.set(LATER);
                }
                6 | 7 => {
                    let counters = handle.counters();
                    assert_eq!(reads, 1, "turn {turn}: a look inside the interval");
                    assert_eq!(seven(&counters)[..6], six(SIX));
                    assert_eq!(counters.port_read_us, Some(first_us));
                }
                8 => {
                    let ends_us = first_us + PORT_READ_INTERVAL_US;
                    let left_us = ends_us.saturating_sub(handle.now_us());
                    thread::sleep(Duration::from_micros(left_us));
                }
                9 => {
                    assert_eq!(reads, 1, "no timer kept the note a turn dropped");
                    assert_eq!(handle.counters().port_read_us, Some(first_us));
                }
                _ => {
                    let counters = handle.counters();
                    assert_eq!(reads, 2, "the turn behind the interval's end read once");
                    assert_eq!(seven(&counters)[..6], six(LATER));
                    let second_us = counters.port_read_us.expect("the instant dates the read");
                    assert!(second_us >= first_us + PORT_READ_INTERVAL_US);
                    assert!(second_us >= bound_us, "{second_us} behind {bound_us}");
                    return false;
                }
            }
            true
        },
    );
}

/// A recovery ends the port's counts, with or without a note. A read gives the six their numbers; the port then announces a reset in a step that makes no call of the counters, so the turn whose poll recovers it takes no note. From that turn on, with the link left up, every snapshot reads all seven absent, the instant among them, over the numbers the read gave.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_recovery_that_leaves_the_link_up_writes_all_seven_absent_over_a_read_s_numbers() {
    let ended = over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            if turn == 3 {
                script.reset.set(true);
                return true;
            }
            let counters = handle.counters();
            match turn {
                1 => {}
                2 => {
                    assert_eq!(seven(&counters)[..6], six(SIX));
                    assert!(counters.port_read_us.is_some());
                }
                _ => {
                    assert_eq!(seven(&counters), [None; 7], "turn {turn}");
                    assert_eq!(script.reads.get(), 1, "turn {turn}");
                }
            }
            turn < 7
        },
    );
    assert_eq!(ended, (Link::Up, 1), "one recovery, which left the link up");
}

/// How a case scripts the recovery its mock port runs.
pub(super) type Recovery = fn(&mut MockPort);

/// No read is made in the turn of a recovery or behind it. The first look leaves a note, and no read was made yet, so the next turn would read a valid port at once: that turn's poll recovers the port instead, with the link left up, down or lost, and the turn reads nothing though it holds the due note. Each later look leaves a note of its own, no turn reads the port, and every snapshot reads all seven absent.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn no_read_is_made_in_or_behind_a_recovery_that_left_the_link_up_down_or_lost() {
    let ports: [(Link, Recovery); 3] = [
        (Link::Up, |_| {}),
        (Link::Down, |port| port.restart_error = Some(libc::EIO)),
        (Link::Lost, |port| port.proven_stops = 0),
    ];
    for (left, recovery) in ports {
        let ended = over_mock_port(SIX, recovery, |script, handle, turn| {
            let counters = handle.counters();
            if turn == 1 {
                script.reset.set(true);
            }
            assert_eq!(seven(&counters), [None; 7], "turn {turn}, link {left:?}");
            assert_eq!(script.reads.get(), 0, "turn {turn}, link {left:?}");
            turn < 5
        });
        assert_eq!(
            ended,
            (left, 1),
            "one recovery, which left the link {left:?}"
        );
    }
}

/// Four looks at `handle`'s counters, each behind two further turns of the polling thread: every one reads the engine's report present and all seven members of the port absent.
fn absent_at_each_look(handle: &Handle, gate: &Gate, transport: &str) {
    for look in 0..4 {
        gate.passed(2);
        let counters = handle.counters();
        assert!(counters.fetch.is_some(), "a turn over {transport} finished");
        assert_eq!(seven(&counters), [None; 7], "look {look} over {transport}");
    }
}

/// The other transports, the first: over the transport that no datagram crosses, which the start over the scripted stages lends, there is no port read, and the six and the instant read absent at every look, each of which leaves its note.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_seven_read_absent_over_the_transport_that_no_datagram_crosses() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    absent_at_each_look(&runtime.handle(), &scene.gate, "the silent transport");
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
}

/// The other transports, the second: over the simulated link, beside an owner whose session is open, there is no port read, and the six and the instant read absent at every look.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_seven_read_absent_over_the_simulated_link() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    absent_at_each_look(&runtime.handle(), &gate, "the simulated link");
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
}
