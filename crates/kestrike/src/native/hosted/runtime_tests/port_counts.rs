//! The client port's six counts and their instant in the hosted client's counters.
//!
//! The cases over the mock port run the runtime's body on the case's own thread, over the native transport on a mock port, so each turn is the body's own and the case reads the handle between two turns: which turn took a note, and which turn's look wrote, is the case's to say. Those cases that tell times script the runtime's clock on their thread, through the lock's script of it: a caller's instant and the reading a turn takes with a note are then the case's numbers, and no case sleeps to a time. The cases over the two other transports start a polling thread.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use super::super::config::PrincipalKey;
use super::super::handle::{Counters, Handle, Rekeyed, Shell, Taken};
use super::super::lock::SCRIPTED_US;
use super::super::runtime::{OnLoan, Parts, serve};
use super::rekeys::NEW_KEY;
use super::{
    Custody, FAR_US, Gate, KEY, PROMPT, SEED, Scripted, config_tests, dark_start, kind_of,
    link_config, link_up,
};
use crate::native::burst_tests::{LOCAL, PEERS};
use crate::native::mock::{self, Counted, Forged, MockPort, iova};
use crate::native::{Burst, BurstReport, Link, PortCounts, RecoveryWatch, Role, Station, Wire};
use crate::net::driver::Outcome;
use crate::net::driver_tests::{Linked, heap_arena, linked};
use crate::net::{
    DatagramError, Datagrams, Kind, Outgoing, PacketLease, PacketPool, Payload, Received, Releases,
};
use crate::storage::{EngineBudget, PoolKind, PoolSpec};

/// The counts a case's mock port answers: six distinct numbers, so a count carried in another's place shows.
pub(super) const SIX: PortCounts = PortCounts {
    allowances: [Some(11), Some(22), Some(33), Some(44), Some(55)],
    rx_missed: Some(66),
};

/// The interval between two reads that the cases script: one second, the contract's working value, in microseconds.
const INTERVAL_US: u64 = 1_000_000;

thread_local! {
    static AT_DRAW: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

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
    step: impl FnMut(&Counted, &Handle, u32) -> bool,
) -> (Link, BurstReport) {
    over_endpoints(false, counts, port, watch, armed, lent, step)
}

/// [`over_armed_mock_port`] for a slot of one endpoint or, with `paired`, for a slot of an owner and its standby: a client, a peer of the wire, a release board and a boot nonce for each, over the one mock port.
pub(super) fn over_endpoints(
    paired: bool,
    counts: PortCounts,
    port: impl FnOnce(&mut MockPort),
    watch: RecoveryWatch,
    armed: impl FnOnce(&Counted, &Arc<Shell>),
    lent: impl FnOnce(&Handle),
    mut step: impl FnMut(&Counted, &Handle, u32) -> bool,
) -> (Link, BurstReport) {
    const RING: u32 = 8;
    let mut config = link_config();
    if paired {
        config_tests::paired(&mut config);
    }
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
    let endpoints = charged.config.clients.len();
    let shell = Shell::new(table, endpoints);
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
    let slots = charged.config.clients[0].caps.slots;
    let releases: Vec<Releases> = (0..endpoints)
        .map(|_| Releases::new(slots, &mut unlimited).expect("the release board"))
        .collect();
    let releases = &*Vec::leak(releases);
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
    // Each endpoint's peer stands at an address of its own, the standby's behind the owner's.
    let peers: Vec<Station> = (0..endpoints as u8)
        .map(|at| Station {
            ip: [10, 0, 0, 2 + at],
            ..PEERS[0]
        })
        .collect();
    let wire = Wire::new(LOCAL, &peers, &mut unlimited).expect("the wire");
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
    // Each client's boot nonce is its own: the driver's build refuses a fill that hands two clients one.
    let mut drawn = 0;
    let nonce = |nonce: &mut [u8; 16]| {
        if let Some(act) = AT_DRAW.take() {
            act();
        }
        *nonce = [0xC0 + drawn; 16];
        drawn += 1;
        Ok(())
    };
    let parts = Parts {
        view,
        releases,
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

/// A note is judged where it is taken. The first read is dated at the production clock's reading, which the case then holds as the script. A caller on another thread asks a rekey, and the turn whose drain claims it decides it ahead of its pickup, with a draw of a boot nonce. Inside that draw the case moves the script to the interval's end and leaves a note through a second handle. That turn drained inside the interval, on the production clock, which the script does not move, and takes the note with the clock at the interval's end: it reads the port, once, and dates the read at that reading. A turn that judged the note by its drain's time would drop it, and a turn that took its note ahead of its drain would leave it to the next turn.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_note_posted_behind_a_turn_s_drain_is_judged_by_the_clock_at_its_pickup() {
    let mut first_us = 0;
    let noted = Rc::new(Cell::new(false));
    let (mut caller, began) = (None, Instant::now());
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
                    assert_eq!(handle.counters_unnoted().port_read_us, Some(first_us));
                    let (other, noted) = (handle.clone(), Rc::clone(&noted));
                    AT_DRAW.set(Some(Box::new(move || {
                        clock(first_us + INTERVAL_US);
                        other.counters();
                        noted.set(true);
                    })));
                    let handle = handle.clone();
                    caller = Some(thread::spawn(move || {
                        let deadline_us = handle.now_us() + FAR_US;
                        handle.rekey(2, PrincipalKey::from_bytes(NEW_KEY), deadline_us)
                    }));
                }
                _ if !noted.get() => {
                    assert_eq!(reads, 1, "turn {turn}: no note, no read");
                    assert!(began.elapsed() < PROMPT, "a turn claims the rekey");
                }
                _ => {
                    assert_eq!(
                        (reads, handle.counters().port_read_us),
                        (2, Some(first_us + INTERVAL_US)),
                        "the turn whose draw left the note took it behind its drain and judged it by the clock \
                         at its pickup"
                    );
                    let decided = caller.take().expect("the caller's thread").join();
                    assert_eq!(
                        decided.expect("the caller returned"),
                        Rekeyed::Done { decision: 1 },
                        "premise: the draw stood in a turn that decided the rekey"
                    );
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

/// What a case reads of the sends its [`Beside`] made.
#[derive(Default)]
struct Seen {
    /// Whether the port's service has read the reset the case asked for.
    read: Cell<bool>,
    /// The GET frames the burst took.
    gets: Cell<usize>,
    /// The frames the burst took behind that reading, and the CANCEL frames among them.
    behind: Cell<(usize, usize)>,
    /// The CANCEL frames of the sends the burst answered `RecoveryDue`.
    due: Cell<usize>,
}

/// A link's end beside the port's burst, for a case that needs a session over the native transport: each send is offered to the burst first, each frame by its header alone, and the burst's answer is the send's. The link carries the frames the burst took to the owner and hands in the owner's replies, and the burst's two halves are the transport's.
struct Beside<'t, D> {
    end: &'t mut D,
    burst: Burst<'static, MockPort>,
    seen: Rc<Seen>,
}

/// `frame` by its header alone, with no payload piece: what [`Beside`] offers the burst.
fn bare<'h>(frame: &Outgoing<'h, '_>) -> Outgoing<'h, 'static> {
    Outgoing {
        peer: frame.peer,
        header: frame.header,
        payload: [Payload::EMPTY, Payload::EMPTY],
    }
}

impl<D> Beside<'_, D> {
    /// The burst's cleanup half.
    fn tx_returns(&mut self) {
        self.burst.tx_returns();
    }

    /// The burst's recovery half, with the loan's word on whether the recovery is held back, and the link's own reclaim behind it.
    fn recovery<'a>(&mut self, withheld: &dyn Fn() -> bool)
    where
        D: Datagrams<'a>,
    {
        self.burst.recover_owed(withheld);
        self.end.reclaim();
    }
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Beside<'_, D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.end.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    /// The whole reclaim, which the loan never calls: it calls the two halves apart.
    fn reclaim(&mut self) {
        self.recovery(&|| false);
        self.tx_returns();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let of = |frames: &[Outgoing<'_, 'a>], kind: Kind| {
            let is = |frame: &&Outgoing<'_, 'a>| kind_of(frame) == Some(kind);
            frames.iter().filter(is).count()
        };
        // The burst's answer decides the send: it is offered each frame by its header alone, over an arena of its own.
        let bare: Vec<Outgoing<'_, 'static>> = batch.iter().map(bare).collect();
        let seen = &self.seen;
        let taken = match Datagrams::send(&mut self.burst, &bare) {
            Ok(taken) => taken,
            Err(refused) => {
                if refused == DatagramError::RecoveryDue {
                    seen.due.set(seen.due.get() + of(batch, Kind::Cancel));
                }
                return Err(refused);
            }
        };
        let took = &batch[..taken];
        seen.gets.set(seen.gets.get() + of(took, Kind::Get));
        if seen.read.get() {
            let (frames, cancels) = seen.behind.get();
            seen.behind
                .set((frames + taken, cancels + of(took, Kind::Cancel)));
        }
        self.end.send(took)
    }
}

/// NO RECOVERY BEHIND A CLOSED ADMISSION, at the driver's close: nothing is sent into a port whose reset the service has read and no recovery has answered. The body runs on this thread over the native transport on a mock port, beside a link that carries each frame the burst took to an owner, so a session stands. A get of a key nothing holds is answered, the owner then takes no turn, and a second get is admitted and stays undecided once the burst took its GET. The port then announces a reset, and admission closes inside the service that reads it, as a stop closes it inside a turn. The recovery half behind that turn reads admission closed and begins no recovery, and the reading stays latched. The turn behind it finds admission closed, so the body closes the driver, whose engine hands the transport the CANCEL of the undecided get: the burst answers it `RecoveryDue`, takes no frame behind the reading, and goes back with its link up, no recovery begun and its port neither stopped nor started.
///
/// The case rejects a recovery half that takes the reading where it holds the recovery back: the burst then takes the close's CANCEL and posts it to the port whose reset was read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_close_behind_a_reset_whose_recovery_a_closed_admission_held_back_sends_no_cancel_into_the_port()
 {
    const RING: u32 = 8;
    let mut config = link_config();
    config.idle_sleep_us = 0;
    let valid = config.validate().expect("the configuration is valid");
    let (table, charged) = valid.table();
    let shell = Shell::new(table, charged.config.clients.len());
    let handle = shell.handle();
    // The burst stands over an arena of its own, whose receive pool holds the port's ring beside the link's count.
    let mut unlimited = EngineBudget::unlimited();
    let mut pools = charged.config.dataplane.pools.clone();
    let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
    (pools.iter_mut().find(receive))
        .expect("the link's configuration has a receive pool")
        .count += RING;
    let arena = &*Box::leak(Box::new(heap_arena(&pools, &mut unlimited)));
    arena.backing().base().as_ptr().expose_provenance();
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload = mock::payload_pool(arena, 8);
    let receive = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let script = Rc::new(Counted::default());
    script.counts.set(SIX);
    let port = MockPort {
        ring: RING,
        receive: Some(receive.state),
        counted: Some(Rc::clone(&script)),
        ..MockPort::open()
    };
    let wire = Wire::new(LOCAL, &PEERS, &mut unlimited).expect("the wire");
    let translation = &*Box::leak(Box::new(Forged(iova, || true)));
    let batch = charged.config.clients[0].batch;
    let burst = Burst::new(
        port,
        wire,
        [header.state, payload.state, receive.state],
        translation,
        mock::watch(),
        batch as usize,
        &mut unlimited,
    );
    let burst = burst.expect("the burst stands over the mock port");
    let seen = Rc::new(Seen::default());
    let sizes = (charged.config.dataplane.reserve, batch);
    let link_pools = &charged.config.dataplane.pools;
    linked(SEED, link_pools, sizes, charged.config.body_cap, |link| {
        let Linked {
            mut end,
            arena,
            view,
            releases,
            mut owner,
        } = link;
        let mut beside = Beside {
            end: &mut end,
            burst,
            seen: Rc::clone(&seen),
        };
        let nonce = |nonce: &mut [u8; 16]| {
            *nonce = [0xC0; 16];
            Ok(())
        };
        let parts = Parts {
            view,
            releases: std::slice::from_ref(releases),
            arena,
        };
        let get = |key| {
            let submitted = handle.get(key, 0, handle.now_us() + super::FAR_US);
            submitted.expect("the table takes the get").ticket
        };
        // The steps between two turns: the session's first answer, the get that stays undecided, the reset with the close inside its reading, and the turn that read it.
        let (mut turns, mut step, mut silent) = (0, 0, false);
        let (mut asked, mut held, mut sent) = (None, None, 0);
        let between = |_| {
            turns += 1;
            assert!(turns < 100_000, "step {step} ends within the case's turns");
            if !silent {
                owner.turn(shell.lock.now_us());
            }
            match step {
                0 => match asked.map(|ticket| handle.take(ticket)) {
                    None => asked = Some(get([0xEE; 32])),
                    Some(Taken::Done(answer)) => match answer.outcome() {
                        Outcome::OwnerUnavailable => asked = None,
                        outcome => {
                            assert_eq!(outcome, Outcome::Missing, "the session's first answer");
                            (silent, sent, step) = (true, seen.gets.get(), 1);
                            held = Some(get(KEY));
                        }
                    },
                    Some(_) => {}
                },
                1 if seen.gets.get() > sent => {
                    let (shell, seen) = (Arc::clone(&shell), Rc::clone(&seen));
                    script.at_reset.set(Some(Box::new(move || {
                        seen.read.set(true);
                        shell.lock.close();
                    })));
                    script.reset.set(true);
                    step = 2;
                }
                2 => {
                    assert!(
                        seen.read.get() && !script.reset.get(),
                        "the premise: the turn's poll read the reset, and admission closed inside that reading"
                    );
                    let pending = held.map(|ticket| handle.take(ticket));
                    assert!(
                        matches!(pending, Some(Taken::Pending)),
                        "the premise: the engine has not decided the get"
                    );
                    step = 3;
                }
                _ => {}
            }
        };
        let loan = OnLoan::new(&mut beside).halved(Beside::tx_returns, Beside::recovery);
        let mut budget = charged.budget;
        let served = serve(
            &charged,
            &shell,
            loan,
            parts,
            &mut budget,
            nonce,
            || {},
            between,
        );
        assert_eq!(served, Ok(()), "the body ran to its close of the driver");
        assert_eq!(
            step, 3,
            "the body ended behind the turn that read the reset"
        );
        assert_eq!(
            (seen.due.get(), seen.behind.get()),
            (1, (0, 0)),
            "the close's CANCEL that the burst answered `RecoveryDue`, and the frames and the CANCELs among them that the burst took behind the reading of the reset"
        );
        let (report, link) = (beside.burst.report(), beside.burst.link());
        let port = beside.burst.port();
        assert_eq!(
            (report.resets, link, port.stops, port.restarts),
            (0, Link::Up, 0, 0),
            "the recoveries begun, the link, and the port's stops and starts behind the close"
        );
    });
}
