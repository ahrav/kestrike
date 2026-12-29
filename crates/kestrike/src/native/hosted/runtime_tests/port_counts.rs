//! The client port's six counts and their instant in the hosted client's counters.
//!
//! The cases over the mock port run the runtime's body on the case's own thread, over the native transport on a mock port, so each turn is the body's own and the case reads the handle between two turns: which turn took a note, and which turn's look wrote, is the case's to say. Those cases that tell times script the runtime's clock on their thread, through the lock's script of it: a caller's instant and the reading a turn takes with a note are then the case's numbers, and no case sleeps to a time. The cases over the two other transports start a polling thread.

use std::rc::Rc;
use std::sync::Arc;

use super::super::handle::{Counters, Handle, Shell};
use super::super::lock::SCRIPTED_US;
use super::super::runtime::{OnLoan, Parts, serve};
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

/// The interval between two reads that the cases script: one second, the contract's working value, in microseconds.
const INTERVAL_US: u64 = 1_000_000;

/// Scripts the runtime's clock on this thread: a caller's `now_us` and the reading a turn takes with a note answer `now_us` from here on.
pub(super) fn clock(now_us: u64) {
    SCRIPTED_US.set(Some(now_us));
}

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

/// Runs the runtime's body on this thread over the native transport on a mock port whose reads of its counts answer `counts` and which `port` configures further, and returns the burst's link and the recoveries it began once the body has ended. `step` runs between two turns with the port's script, the handle and the count of the turns finished, and the body ends behind the step that answers false; a body that ends ahead of that step fails the case, so each turn a step names ran. The runtime never sleeps between two turns. A script of the clock that `step` set ends with the body.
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
    step: impl FnMut(&Counted, &Handle, u32) -> bool,
) -> (Link, BurstReport) {
    over_armed_mock_port(counts, port, watch, |_, _| {}, lent, step)
}

/// [`over_watched_mock_port`] with `armed` run on the port's script and the runtime's shell once both stand, ahead of the body: a case arms there what its port does inside a turn, where no step runs.
fn over_armed_mock_port(
    counts: PortCounts,
    port: impl FnOnce(&mut MockPort),
    watch: RecoveryWatch,
    armed: impl FnOnce(&Counted, &Arc<Shell>),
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
    let shell = Shell::new(table, charged.config.clients.len());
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
    armed(&script, &shell);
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
        releases: std::slice::from_ref(releases),
        arena,
    };
    let (mut budget, mut turns, mut closed) = (charged.budget, 0, false);
    let between = |_| {
        turns += 1;
        if !step(&script, &handle, turns) {
            closed = true;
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
    assert!(
        closed,
        "the body ended behind {turns} turns, ahead of the step that closes admission"
    );
    SCRIPTED_US.set(None);
    (burst.link(), burst.report())
}

/// Each count is carried. Over the native transport on the mock port, through the loan's word, the shell's one write and the handle's snapshot, a read gives each of the six as the number the port gave, six distinct numbers each in its own member. Until the first read all seven are absent; the first call leaves the note and the next turn makes the one read. The case scripts the clock: the turn takes the note with the clock at the caller's instant, and the mock port's read moves the clock on inside the read, as a device call takes time. The instant is the reading the turn took with the note, so it is the caller's instant and not the later reading behind the read. A report that wrote every count as zero, or every count absent, fails here, and so does an instant read behind the port's read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_read_of_the_mock_port_gives_each_of_the_six_as_the_number_the_port_gave() {
    /// The caller's instant ahead of the turn that takes its note.
    const CALLED_US: u64 = 7_000_000;
    /// The microseconds the mock port's read moves the clock on.
    const HELD_US: u64 = 2_000;
    let ended = over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            if turn == 1 {
                clock(CALLED_US);
                script.held.set(Some(|| clock(CALLED_US + HELD_US)));
                let counters = handle.counters();
                assert_eq!(seven(&counters), [None; 7], "no read was made yet");
                assert_eq!(script.reads.get(), 0, "the first turn found no note");
                return true;
            }
            let counters = handle.counters();
            assert_eq!(seven(&counters)[..6], six(SIX));
            assert_eq!(
                counters.port_read_us,
                Some(CALLED_US),
                "the instant is the reading taken with the note, ahead of the port's read"
            );
            assert_eq!(
                handle.now_us(),
                CALLED_US + HELD_US,
                "the port's read moved the clock inside the read"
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

/// The instant. With no call of the counters no read is made, over three turns. The first call's note has the next turn read, once, and that read is dated at the caller's instant: the turn behind that one, with no call between, reads nothing, so one note asks one read. The case scripts the clock, so each time is the case's own number and no pause moves one. A note taken 999,999 microseconds behind the first read's instant is dropped: the snapshot keeps the first read's six and its instant, and the turn behind the interval's end, with no new note, reads nothing, so no timer kept the note. A fresh note taken at exactly 1,000,000 has its turn read once: the six are the second read's alone, a count that read gave absent among them, and its instant is that reading. A later caller, a quarter of a millisecond past the end of the interval behind the second read, takes its bound from the clock on the line ahead of its call, and the third read's instant stands at or past that bound: an instant written as the last read's plus the interval would meet the spacing and stand ahead of the caller.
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
    /// The first caller's instant, and the second read's: the first one's plus the interval.
    const FIRST_US: u64 = 3_000_000;
    const SECOND_US: u64 = FIRST_US + INTERVAL_US;
    let mut bound_us = 0;
    over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            let reads = script.reads.get();
            match turn {
                1..=3 => {
                    assert_eq!(reads, 0, "turn {turn}: no call of the counters, no read");
                    if turn == 3 {
                        clock(FIRST_US);
                        assert_eq!(seven(&handle.counters()), [None; 7]);
                    }
                }
                4 => assert_eq!(reads, 1, "the turn behind the first note read once"),
                5 => {
                    assert_eq!(reads, 1, "one note asks one read");
                    script.counts.set(LATER);
                    clock(FIRST_US + 999_999);
                    let counters = handle.counters();
                    assert_eq!(seven(&counters)[..6], six(SIX));
                    assert_eq!(counters.port_read_us, Some(FIRST_US));
                }
                6 => {
                    assert_eq!(reads, 1, "a note taken inside the interval is dropped");
                    clock(SECOND_US);
                }
                7 => {
                    assert_eq!(reads, 1, "no timer kept the note a turn dropped");
                    let counters = handle.counters();
                    assert_eq!(seven(&counters)[..6], six(SIX));
                    assert_eq!(counters.port_read_us, Some(FIRST_US));
                }
                8 => {
                    assert_eq!(reads, 2, "a note taken at the interval's end is read once");
                    clock(SECOND_US + INTERVAL_US + 250);
                    bound_us = handle.now_us();
                    let counters = handle.counters();
                    assert_eq!(seven(&counters)[..6], six(LATER));
                    assert_eq!(counters.port_read_us, Some(SECOND_US));
                }
                _ => {
                    assert_eq!(reads, 3, "the later caller's note is read once");
                    let counters = handle.counters();
                    let third_us = counters.port_read_us.expect("the instant dates the read");
                    assert!(third_us >= SECOND_US + INTERVAL_US);
                    assert!(third_us >= bound_us, "{third_us} ahead of {bound_us}");
                    return false;
                }
            }
            true
        },
    );
}

/// A note is judged where it is taken. The first read is dated at the production clock's reading, which the case then holds as the script. A caller whose clock reads the interval's end leaves its note there. The turn behind that call drains inside the interval, on the production clock, which the script does not move, and takes the note with the clock at the interval's end: it reads the port, once, and dates the read at the caller's instant. A turn that judged the note by its drain's time would drop it, and the call at the interval's end would have asked no read. The case's one thread leaves the note ahead of the turn; the drain reads no note, so the turn cannot tell that note from one left between its drain and its pickup.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_note_posted_behind_a_turn_s_drain_is_judged_by_the_clock_at_its_pickup() {
    let (mut first_us, mut bound_us) = (0, 0);
    over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            let reads = script.reads.get();
            match turn {
                1 => {
                    first_us = handle.now_us();
                    clock(first_us);
                    assert_eq!(seven(&handle.counters()), [None; 7]);
                }
                2 => {
                    assert_eq!(reads, 1, "the turn behind the first note read once");
                    clock(first_us + INTERVAL_US);
                    bound_us = handle.now_us();
                    assert_eq!(handle.counters().port_read_us, Some(first_us));
                }
                _ => {
                    assert_eq!(reads, 2, "the note is judged by the clock at its pickup");
                    assert_eq!(handle.counters().port_read_us, Some(bound_us));
                    return false;
                }
            }
            true
        },
    );
}

/// A recovery ends the port's counts, with or without a note. A read gives the six their numbers; the port then announces a reset in a step that makes no call of the counters, so the turn whose recovery half recovers it takes no note. From that turn on, with the link left up, every snapshot reads all seven absent, the instant among them, over the numbers the read gave.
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

/// NO RECOVERY BEHIND A CLOSED ADMISSION, with a read due. The first step's call leaves a note and the port announces a reset, so the next turn takes the note, which is due a read, and its poll's service reads the reset. Admission closes inside that service, as a stop closes it inside a turn. The recovery half behind that turn reads admission closed and begins no recovery, so the look behind it finds the port valid and makes the one read the turn asked: the snapshot holds the read's six numbers with the instant of the note, and counts no recovery begun and none that left the link up.
///
/// The case rejects a loop that recovers the port behind a closed admission: its look then ends the port's counts with no read made, and the snapshot counts one recovery.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_reset_read_in_a_turn_that_a_stop_closes_begins_no_recovery_and_the_look_makes_the_turn_s_read()
{
    /// The caller's instant ahead of the turn that takes its note.
    const CALLED_US: u64 = 7_000_000;
    let closes = |script: &Counted, shell: &Arc<Shell>| {
        let shell = Arc::clone(shell);
        script
            .at_reset
            .set(Some(Box::new(move || shell.lock.close())));
    };
    let step = |script: &Counted, handle: &Handle, turn: u32| {
        if turn == 1 {
            clock(CALLED_US);
            let counters = handle.counters();
            assert_eq!(seven(&counters), [None; 7], "no read was made yet");
            script.reset.set(true);
            return true;
        }
        assert!(
            !script.reset.get(),
            "the premise: the turn's poll read the reset"
        );
        assert_eq!(
            script.reads.get(),
            1,
            "the reads of the port behind the turn that read the reset with admission closed"
        );
        let counters = handle.counters();
        assert_eq!(
            (counters.port_resets, counters.port_recoveries),
            (Some(0), Some(0)),
            "the recoveries begun and the ones that left the link up"
        );
        assert_eq!(seven(&counters)[..6], six(SIX));
        assert_eq!(counters.port_read_us, Some(CALLED_US));
        false
    };
    let (link, report) = over_armed_mock_port(SIX, |_| {}, mock::watch(), closes, |_| {}, step);
    assert_eq!(
        (link, report.resets),
        (Link::Up, 0),
        "the port went back with its link up and no recovery begun"
    );
}

/// No read is made in the turn of a recovery or behind it. The first look leaves a note, and no read was made yet, so the next turn would read a valid port at once: that turn's recovery half recovers the port instead, with the link left up, down or lost, and the turn reads nothing though it holds the due note. Each later look leaves a note of its own, no turn reads the port, and every snapshot reads all seven absent.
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
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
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
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}
