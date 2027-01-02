//! What the hosted client's counters tell of a failed poll and of a recovery of the client's port: the four members behind the port's seven, and the port's link, which the look writes with the port's two; and how the request driver's counts of the puts and the invalidates that an engine refused reach the snapshot through the polling turn's report.
//!
//! Each of the two decision cases compares the whole snapshots of two runs that differ in one cause: a link that fails the client's calls beside an owner that stays silent, and a port that recovers beside one that stands. A service tells the two causes of a pair apart only where their snapshots differ. Each other case holds the sentences of the contract on the four that its comment names: one sentence, or the sentences that one run shows, in sequence where the case names its turns. The cases of the request driver's three counts of refused puts and invalidates are none of those: each holds what its own comment states of the three, and the ones over the mock port run at one scripted instant of the runtime's clock.
//!
//! The cases over the mock port run the runtime's body on the case's own thread, so each names the turn whose look wrote what it reads. The cases over the simulated link and over the transport that no datagram crosses start a polling thread, and the ones that name a turn hold that thread at the gate and step it. The case of the stop starts a polling thread whose body writes the port's two and its link through the shell itself.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Instant;

use super::super::handle::{Counters, Handle, Recoveries, Shell};
use super::super::lock::SIMULATED_US;
use super::super::runtime::{PLANT, Plant, spawn};
use super::port_counts::{
    Recovery, SIX, clock, over_endpoints, over_mock_port, over_watched_mock_port, seven, six,
};
use super::{
    Custody, Gate, KEY, PROMPT, Scripted, WORD_ONLY, dark_start, get, link_config, link_heard,
    link_up, put, stop_returned, two_invalidates_meet_a_frame_set_aside,
};
use crate::native::bringup::{ReleaseReport, ReleaseStage};
use crate::native::mock::{self, Counted, MockPort};
use crate::native::{Link, RecoveryWatch};
use crate::net::driver::table::Table;
use crate::net::driver::{InvalidateRefusals, Outcome, PutRefusals};
use crate::net::{AdmissionRefusals, FRAGMENT_LEN, FetchReport};

/// The four members behind the port's seven, in the contract's order: the failed polls, the last failure, the port's recoveries begun and the ones that left its link up.
type Four = (Option<u64>, Option<Option<i32>>, Option<u64>, Option<u64>);

/// The four of `counters`.
fn four(counters: &Counters) -> Four {
    (
        counters.failed_polls,
        counters.last_failure,
        counters.port_resets,
        counters.port_recoveries,
    )
}

/// The instant the cases that ask a read of the mock port script the runtime's clock at, and the instant at which the cases that count a refused request over the mock port script its timer.
const READ_US: u64 = 5_000_000;

/// The port's seven members as a snapshot holds them behind a read of the cases' mock port dated `instant`: the six counts the port gives and that instant. All seven absent where no read stands.
fn read_at(instant: Option<u64>) -> [Option<u64>; 7] {
    let mut read = [instant; 7];
    if instant.is_some() {
        read[..6].copy_from_slice(&six(SIX));
    }
    read
}

/// The snapshot of a runtime over the simulated link which was given no request, behind nine turns under `quiet`, with the receives the driver's transport failed in them. The start awaits no session, so the case waits until the owner's READY came in; it then holds the polling thread at the gate, lets `quiet` change the gate, steps the thread nine turns and takes the snapshot with the gate shut, so the nine turns are the only ones under `quiet`. The snapshot's count of turns is its rise over those nine turns, the count behind them less the count read at the stall: ahead of the stall the polling thread runs free, so the turns it made there differ between two runs and are no part of what the two snapshots are compared in. Neither the start nor the wait submits a request, so the engine's fetch report and the driver's counts of refused gets hold what a session's opening leaves.
fn quiet_link(quiet: impl FnOnce(&Gate)) -> (Counters, usize) {
    let gate: Arc<Gate> = Arc::default();
    let (runtime, _) = link_heard(link_config(), &gate);
    let shut = gate.stall();
    let stalled = runtime.handle().counters().poll_turns;
    quiet(&gate);
    for _ in 0..9 {
        gate.step();
    }
    let counters = runtime.handle().counters();
    let counters = Counters {
        poll_turns: counters.poll_turns - stalled,
        ..counters
    };
    let failed = gate.failed_receives.load(Ordering::SeqCst);
    drop(shut);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    (counters, failed)
}

/// A failed receive or send of the client's own transport shows in the snapshot, and a silent owner does not. Over the simulated link, behind the owner's READY and with no request, one run's transport fails each receive and each send of the client and the other run's owner takes no turn. Either way no reply reaches the client. The two snapshots differ: a snapshot that reads the same under both leaves a service no way to tell a transport that fails from an owner that does not answer.
///
/// They differ in the count of failed polls and in the last failure, and in no other member, each snapshot's count of turns being its rise over the nine turns. Under the silent owner no poll failed and the transport failed no receive: its run has no request, so it shows a serving transport with nothing to carry, and the case of the looks over the mock port, whose port takes the client's opening frame with no owner to answer it, shows the same of a frame that gets no answer. Under the failing transport each of the nine turns fails its poll at its receive: the transport counts nine failed receives and the count of failed polls reads nine, and the last failure is the transport's number, the receive's or a send's. The link has no port, so the port's two read absent in both runs while the driver's two stand, and the port's link reads up in both: the member is the native transport's own state, and nine failed polls move no value of it.
///
/// The case rejects a count that rises more than once for one failed poll, which reads more than nine, and a link read from the failed polls, which reads other than up under the failing transport.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent() {
    let (failing, failed) = quiet_link(|gate| gate.failing.store(true, Ordering::SeqCst));
    let (silent, served) = quiet_link(|gate| gate.silent.store(true, Ordering::SeqCst));
    assert_ne!(
        failing, silent,
        "the snapshot of a link that fails each call beside the one of a silent owner"
    );
    assert_eq!(
        (four(&silent), served),
        ((Some(0), None, None, None), 0),
        "a silent owner fails no poll"
    );
    let (polls, last, ..) = four(&failing);
    assert_eq!(
        (polls, failed),
        (Some(9), 9),
        "nine turns, each of which failed its receive, count nine failed polls"
    );
    assert!(
        matches!(last, Some(Some(libc::EIO | libc::ESTALE))),
        "the last failure reads {last:?}"
    );
    let counted = Counters {
        failed_polls: polls,
        last_failure: last,
        ..silent
    };
    assert_eq!(
        failing, counted,
        "the two snapshots differ in the driver's two alone"
    );
    assert_eq!(
        failing.link,
        Link::Up,
        "the simulated link has no port, so its link reads up where each call fails"
    );
}

/// The snapshot behind the third turn of a runtime over the mock port, which announces a reset between the first turn and the second where `resets`. The call that takes the snapshot is the run's first call of the counters, so no turn of the run took a note and none read the port: the seven members of the port read absent in the run that recovers and in the one that does not.
fn third_turn(resets: bool) -> Counters {
    let mut seen = None;
    let ended = over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            if turn == 1 && resets {
                script.reset.set(true);
            }
            if turn == 3 {
                seen = Some(handle.counters());
            }
            turn < 3
        },
    );
    assert_eq!(
        ended,
        (Link::Up, u64::from(resets)),
        "the premise: the link stands up, behind one recovery where the port announced a reset"
    );
    seen.expect("three turns finished")
}

/// The second decision case's check, under `plant` where a control plants a defect in the look: the snapshot behind the third turn of a port that recovered beside the one of a port that stood.
fn recovered_beside_stood(plant: Option<Plant>) {
    /// Takes the plant out again when the check ends, by its panic too.
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            PLANT.set(None);
        }
    }
    PLANT.set(plant);
    let _planted = Planted;
    let (recovered, stood) = (third_turn(true), third_turn(false));
    assert_ne!(
        recovered, stood,
        "the snapshot behind a recovery that left the link up beside the one of a port that stood"
    );
    assert_eq!(
        four(&stood),
        (Some(0), None, Some(0), Some(0)),
        "a port that stood reads its two zero and not absent"
    );
    let counted = Counters {
        port_resets: Some(1),
        port_recoveries: Some(1),
        ..stood
    };
    assert_eq!(
        recovered, counted,
        "the two snapshots differ in the port's two alone"
    );
}

/// A recovery of the client's port shows in the snapshot. Over the mock port one run's port announces a reset, which the second turn's recovery half recovers with the link left up, and the other run's port stands throughout. Neither run calls the counters ahead of the look compared, so neither reads the port and both read its seven members absent: a run that had read the port would differ from the recovered one in those seven, whatever else the snapshot carries. The two snapshots differ: a snapshot that reads the same in both hides from a service that its port was reset.
///
/// They differ in the port's two counts and in no other member: one recovery begun and one that left the link up, beside none of either. The port's two read zero and not absent in the run that stood, which made no call of the counters ahead of the look and no read of the port: the first look hands them on, and waits for neither.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_that_recovered_reads_otherwise_than_one_that_stood() {
    recovered_beside_stood(None);
}

/// The four behind the second turn of a runtime over the mock port whose slot lists one endpoint or, with `paired`, an owner and its standby. The driver's first turn opens a session at each endpoint, the port announces a reset between the first turn and the second, and each endpoint's poll of the second turn sends its HELLO.
fn reset_in_the_turn_of_the_hellos(paired: bool) -> Four {
    let mut seen = None;
    let (link, report) = over_endpoints(
        paired,
        SIX,
        |_| {},
        mock::watch(),
        |_, _| {},
        |_| {},
        |script, handle, turn| {
            if turn == 1 {
                script.reset.set(true);
                return true;
            }
            assert!(
                !script.reset.get(),
                "the premise: the second turn's poll read the reset"
            );
            seen = Some(four(&handle.counters()));
            false
        },
    );
    assert_eq!(
        (link, report.resets),
        (Link::Up, 1),
        "the premise: one recovery, which left the link up"
    );
    seen.expect("two turns finished")
}

/// In a slot of an owner and its standby, the turn whose first poll reads a reset counts a failed poll, also where the recovery behind it leaves the link up. The owner's client polls first: its HELLO leaves, and its poll's ask for the reclaim makes the port's service, which reads the reset. The standby's client polls behind it in the same turn, and the port refuses its HELLO behind that reading, since a recovery is due. The engine records the refusal as a send that the transport failed with the input-output number and offers the frame no second time. So that turn's report counts one failed poll and holds that number, and the look behind the turn's recovery counts one recovery begun and one that left the link up. Over one endpoint the same script fails no poll: the poll's own send stands ahead of its reading.
///
/// The case rejects a port that takes a send behind the reading of a reset, and a cleanup half that leaves the port's service to the recovery half: behind either the standby's send reaches the port and no poll fails.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_later_endpoint_s_send_in_the_turn_whose_poll_read_a_reset_counts_a_failed_poll_with_the_link_up()
 {
    assert_eq!(
        reset_in_the_turn_of_the_hellos(false),
        (Some(0), None, Some(1), Some(1)),
        "one endpoint: no poll fails, and one recovery leaves the link up"
    );
    assert_eq!(
        reset_in_the_turn_of_the_hellos(true),
        (Some(1), Some(Some(libc::EIO)), Some(1), Some(1)),
        "an owner and its standby: the failed polls, the last failure, the recoveries begun and the ones that left the link up"
    );
}

/// The control of `hosted-counters-tell-a-failed-poll-and-a-port-recovery`: a look that hands the port's two on only where it writes the seven fails the same check. No call asked a read of the port that stood and no recovery ended its counts, so no look of it writes the seven, and its two read absent, as a transport with no port reads them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a port that stood reads its two zero and not absent")]
fn negative_control_the_two_handed_on_with_the_seven_alone_read_absent_over_a_port_that_stood() {
    recovered_beside_stood(Some(Plant::TwoWithTheSevenAlone));
}

/// A poll that fails twice counts once, and the last failure is the later of the two and the last failed poll's. Over the simulated link the polling thread is stepped one turn at a time, and the transport fails each call of the turns the case names. An idle session's poll fails its receive alone: one failed poll, with the receive's number. A get is then admitted in a turn the transport serves, which leaves both as they stood, and its GET waits for the next poll's sends. That poll's receive fails with one number and its send of the GET with another: the count rises by one for the two failures, and the last failure holds the send's number, the later of the two, in place of the earlier poll's. A poll the transport then serves leaves both as they stood, and so does the stop.
///
/// The case rejects a count of failures, which reads three behind the second failing poll; a last failure that keeps a poll's first number, or the first failed poll's; and a count that a served poll or the stop sets back.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_poll_whose_receive_and_send_both_fail_counts_once_and_keeps_the_later_number() {
    let gate: Arc<Gate> = Arc::default();
    let (runtime, _) = link_heard(link_config(), &gate);
    let handle = runtime.handle();
    let shut = gate.stall();
    let failed = || {
        let (receives, sends) = (&gate.failed_receives, &gate.failed_sends);
        (
            receives.load(Ordering::SeqCst),
            sends.load(Ordering::SeqCst),
        )
    };
    // One turn with the transport failing each call, or serving each, and the four behind it.
    let turn = |failing: bool| {
        gate.failing.store(failing, Ordering::SeqCst);
        gate.step();
        four(&handle.counters())
    };
    assert_eq!(four(&handle.counters()), (Some(0), None, None, None));
    let receive = (Some(1), Some(Some(libc::EIO)), None, None);
    assert_eq!(turn(true), receive);
    assert_eq!(
        failed(),
        (1, 0),
        "the premise: the idle poll's receive failed, and it made no send"
    );
    let _pending = get(&handle, KEY);
    assert_eq!(turn(false), receive, "the turn that admits the get");
    let both = (Some(2), Some(Some(libc::ESTALE)), None, None);
    assert_eq!(turn(true), both);
    let (receives, sends) = failed();
    assert!(
        receives == 2 && sends >= 1,
        "the premise: the poll's receive and its send of the GET failed: {receives} and {sends}"
    );
    assert_eq!(turn(false), both, "a poll the transport served");
    assert_eq!(failed(), (receives, sends), "no call failed in it");
    drop(shut);
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(four(&handle.counters()), both, "behind the stop");
}

/// What is no failed poll: a send the transport took short, a send it took none of with no error, and an invalidate it failed at its offer. Over the simulated link two invalidates start in one turn, and the transport answers the first INVALIDATE with an uncertain post and fails the second at its offer, with an error, while that frame stands set aside: the engine reads the failed offer as no room, a later turn offers it again, and both are acknowledged. The transport then has one header buffer, and a put of twenty-six fragments is published through it: a send of several frames takes one, and a send takes none while the device holds the buffer. Behind all of it the count of failed polls reads zero and no last failure stands.
///
/// The case rejects a count that takes a short or empty send for a failure, and one that counts the failed offer of an invalidate, which no poll made.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_send_taken_short_or_not_at_all_and_an_invalidate_failed_at_its_offer_fail_no_poll() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    two_invalidates_meet_a_frame_set_aside(&gate, &handle);
    gate.one_header.store(true, Ordering::SeqCst);
    let object = vec![0xB7; 26 * FRAGMENT_LEN as usize];
    let published = put(&handle, [0x51; 32], 1, &object, 0);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    let short = gate.short_sends.load(Ordering::SeqCst);
    let empty = gate.empty_sends.load(Ordering::SeqCst);
    assert!(
        short > 0 && empty > 0,
        "the premise: {short} sends were taken short and {empty} not at all"
    );
    assert_eq!(four(&handle.counters()), (Some(0), None, None, None));
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A look writes the port's two and its link with the seven where it writes the seven, and without them where it finds the two or the link changed; a look that writes no seven and finds the two and the link as it last wrote them writes nothing. Over the mock port, turn by turn, with one read of the port in the whole run. The case scripts the runtime's clock at one instant, so each pickup of the run reads that instant and a note left behind the read falls inside the interval between two reads at any pace of the run:
///
/// - Ahead of the first turn all four read absent and the link reads up: no look has written. That call leaves a note.
/// - The first turn's look reads the port for the note and writes the seven and the two in one write: the six counts as the mock port gives them with the scripted instant, no recovery begun and none that left the link up. The second turn's look writes nothing: the note the first step left asks no read inside the interval between two reads.
/// - The port announces a reset, which the third turn's recovery half recovers with the link left up. That look's snapshot reads all seven absent, the six counts and the instant of their read alike, and one recovery begun and one that left the link up: the write that ends the seven counts the recovery that ended them. The fourth turn's look writes nothing.
/// - A second reset is recovered in the fifth turn: the two read two and two, by a write of the two alone. The link reads up through this turn, behind two recoveries that left it up.
/// - A third reset meets a stop that is not proven, in the sixth turn: three begun and two that left the link up, one less, the link lost, by a write of the two alone that carries it, and no failed poll yet, since that turn's poll ran ahead of its recovery half. A fourth reset is announced on the lost link: the seventh turn begins no recovery, its poll fails on the closed transport with no number, and the port's two and the link stay.
/// - Behind the body's end the handle reads the four and the link as the seventh turn left them, and the port's report reads that it took a frame of the client and handed in none: no owner answered.
///
/// The case rejects a shell that takes the port's two from another copy of the transport's report than the look's that judges the seven, or that writes them a turn behind the seven once a first write stands: the third turn's snapshot then reads all seven absent beside no recovery begun. It rejects an end of the seven that clears the instant and keeps the six counts, whose third turn reads the six; a look that hands the two on only where it writes the seven, whose fifth turn reads one and one; a count of recoveries that left the link up taken from the link's state, whose sixth turn reads none; a look that hands the link on only where it writes the seven, whose sixth turn reads the link up beside three begun and two that left it up; a body's end that sets the link back; a board that writes ahead of the first turn; and a look that writes in every turn, which makes more writes than the case counts.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_look_writes_the_port_s_two_with_the_seven_or_where_they_changed_and_else_writes_nothing() {
    let mut last = None;
    let ahead = |handle: &Handle| {
        clock(READ_US);
        let counters = handle.counters();
        assert_eq!(four(&counters), (None, None, None, None));
        assert_eq!(counters.link, Link::Up, "no look has written");
    };
    let two_proven = |port: &mut MockPort| port.proven_stops = 2;
    let (link, report) = over_watched_mock_port(
        SIX,
        two_proven,
        mock::watch(),
        ahead,
        |script, handle, turn| {
            // Whether the port's read stands, the four, and the looks that wrote so far.
            let (read, counted, writes) = match turn {
                1 | 2 => (true, (Some(0), None, Some(0), Some(0)), 1),
                3 | 4 => (false, (Some(0), None, Some(1), Some(1)), 2),
                5 => (false, (Some(0), None, Some(2), Some(2)), 3),
                6 => (false, (Some(0), None, Some(3), Some(2)), 4),
                _ => (false, (Some(1), Some(None), Some(3), Some(2)), 4),
            };
            let counters = handle.counters();
            let stands = read_at(read.then_some(READ_US));
            assert_eq!(seven(&counters), stands, "turn {turn}");
            assert_eq!(four(&counters), counted, "turn {turn}");
            let link = if turn < 6 { Link::Up } else { Link::Lost };
            assert_eq!(counters.link, link, "turn {turn}: the link");
            let reads = script.reads.get();
            assert_eq!(reads, 1, "turn {turn}: the premise: one read of the port");
            assert_eq!(handle.port_writes(), writes, "turn {turn}");
            if matches!(turn, 2 | 4 | 5 | 6) {
                script.reset.set(true);
            }
            last = Some(handle.clone());
            turn < 7
        },
    );
    assert_eq!(
        (link, report.resets, report.recoveries),
        (Link::Lost, 3, 2),
        "the premise: three recoveries, of which the last lost the link"
    );
    assert!(
        report.sent > 0 && report.received == 0,
        "the premise: the port took a frame of the client and handed in none, so no owner answered"
    );
    let after = last.expect("seven turns finished").counters();
    assert_eq!(four(&after), (Some(1), Some(None), Some(3), Some(2)));
    assert_eq!(after.link, Link::Lost);
}

/// One row of the table of recoveries that do not leave the link up: the link the recovery leaves, its script, the watch it runs under, and whether that watch refused it.
type Row = (Link, Recovery, fn() -> RecoveryWatch, bool);

/// A recovery that does not leave the link up raises the count of recoveries begun alone, the snapshot reads the link it left, and each later finished turn then fails its poll. Over the mock port a call ahead of the first turn leaves the run's one note, so the first turn's look reads the port, and no snapshot of the run leaves another. The port announces a reset behind the first turn, and the second turn's recovery half runs a recovery that ends with the link down, by a restart that fails between two proven stops; with the link lost, by the same failed restart where the stop behind it is not proven; with the link lost, by a first stop that is not proven; or with the link lost and no device touched, under a watchdog that could not arm. In each the first turn's snapshot reads the six counts and the instant of their read beside the link up and the two at zero, and the second turn's reads all seven absent beside one recovery begun, none that left the link up and the link as that recovery left it, `Down` in the first row and `Lost` in the three others, through the loan's word and the look's one write, which the recovery's turn makes with no note to pick up; it reads no failed poll: the poll ran ahead of the recovery. Each later turn's poll fails at its receive on a transport that is closed: the count of failed polls rises by one a turn, and the last failure reads `Some(None)`. The port's two and the link stay as the recovery left them, the seven stay absent, and the run reads the port once.
///
/// The case rejects a count of recoveries begun that leaves out a recovery its watchdog refused, and one that counts each begun recovery as one that left the link up. It rejects a snapshot that reads `Lost` as `Down`, one that reads the link from the port's two, which are the same in all four rows, one that reads it from the restart's failure, which the first two rows share, and a link written a turn behind the recovery that left it, whose second turn reads up beside the one recovery begun. It rejects a look that writes the failed link and leaves a read's numbers standing where the port's first recovery fails, whose second turn reads the six counts beside that link, and one that ends the numbers there and writes the link a turn later.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_recovery_that_leaves_the_link_down_or_lost_counts_as_begun_alone_and_each_later_poll_fails() {
    let ports: [Row; 4] = [
        (
            Link::Down,
            |port| port.restart_error = Some(libc::EIO),
            mock::watch,
            false,
        ),
        (
            Link::Lost,
            |port| {
                port.restart_error = Some(libc::EIO);
                port.proven_stops = 1;
            },
            mock::watch,
            false,
        ),
        (Link::Lost, |port| port.proven_stops = 0, mock::watch, false),
        (Link::Lost, |_| {}, mock::unarmed_watch, true),
    ];
    for (at, (left, recovery, watch, refused)) in ports.into_iter().enumerate() {
        let asks = |handle: &Handle| {
            clock(READ_US);
            let _ = handle.counters();
        };
        let step = |script: &Counted, handle: &Handle, turn: u32| {
            let expected = match turn {
                1 => (Some(0), None, Some(0), Some(0)),
                2 => (Some(0), None, Some(1), Some(0)),
                later => (Some(u64::from(later) - 2), Some(None), Some(1), Some(0)),
            };
            let counters = handle.counters_unnoted();
            assert_eq!(four(&counters), expected, "port {at}, turn {turn}");
            let link = if turn == 1 { Link::Up } else { left };
            assert_eq!(counters.link, link, "port {at}, turn {turn}: the link");
            let read = read_at((turn == 1).then_some(READ_US));
            assert_eq!(seven(&counters), read, "port {at}, turn {turn}: the seven");
            assert_eq!(script.reads.get(), 1, "port {at}, turn {turn}: one read");
            if turn == 1 {
                script.reset.set(true);
            }
            turn < 5
        };
        let (link, report) = over_watched_mock_port(SIX, recovery, watch(), asks, step);
        assert_eq!(
            (link, report.resets, report.episode.refused),
            (left, 1, refused),
            "the premise of port {at}: one recovery, and how it ended"
        );
        // The first two rows fail their restart, so the second does not end at its first stop.
        let restart = (at < 2).then_some(libc::EIO);
        assert_eq!(report.restart_error, restart, "the premise of port {at}");
    }
}

/// A post that may have left a frame with the device begins a recovery behind the turn of its send, and the post itself fails no poll; a send the port then takes none of, with no error, changes nothing. Over the mock port the ring takes no frame and the first post is uncertain: the port accepts no frame and reports the opening frame as one it may hold. The snapshot behind the turn of that send reads one recovery begun, which left the link up, and no failed poll, since that send returns its count with no error. The client sends its opening frame again, the ring takes none of it, and all four stay as they stood. The burst's report tells that those later sends reached the ring: one frame set aside behind the uncertain post, none accepted by the device, and each later frame counted as one the full ring left with the client.
///
/// The case rejects a count of failed polls that takes the uncertain post or the full ring for a failure, and a recovery that shows a turn behind the post that began it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_post_the_device_may_have_taken_begins_a_recovery_and_a_send_it_took_none_of_changes_nothing() {
    let sends = Rc::new(Cell::new(0_u32));
    let offered = Rc::clone(&sends);
    let port = move |port: &mut MockPort| {
        port.accept = 0;
        port.uncertain = true;
        // Each send of the burst that offers a frame reaches the port's prepare with it; a prepare of no frame is no send.
        port.probe = Some(Box::new(move |frames| {
            offered.set(offered.get() + u32::from(!frames.is_empty()));
        }));
    };
    let began = Instant::now();
    let step = |_: &Counted, handle: &Handle, turn: u32| {
        let sends = sends.get();
        let recoveries = u64::from(sends > 0);
        let expected = (Some(0), None, Some(recoveries), Some(recoveries));
        let counters = handle.counters();
        assert_eq!(four(&counters), expected, "turn {turn}, {sends} sends");
        let prompt = began.elapsed() < PROMPT;
        assert!(prompt, "the client sends its opening frame again");
        sends < 3
    };
    let (link, report) = over_watched_mock_port(SIX, port, mock::watch(), |_| {}, step);
    assert_eq!(
        (link, report.resets, report.recoveries),
        (Link::Up, 1, 1),
        "the premise: one recovery, which the uncertain post began and which left the link up"
    );
    assert_eq!(
        (report.quarantined, report.sent),
        (1, 0),
        "the premise: the uncertain post set one frame aside, and the ring took none"
    );
    assert!(
        report.ring_full >= 2,
        "the premise: {} later frames met the full ring",
        report.ring_full
    );
}

/// On the transport that no datagram crosses the driver's two stand, the port's two read absent and the port's link reads up. A start over the scripted stages lends that transport, whose receive and send never fail: behind two turns the count of failed polls reads zero, no last failure stands, the port's two are absent, since no report of a port exists there, and the link reads up, since no look is made of a transport with no port. The simulated link's half of the sentence stands in the first decision case, whose two runs read the port's two absent and the link up beside the driver's count.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_port_s_two_read_absent_and_the_driver_s_two_stand_where_no_datagram_crosses() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    scene.gate.passed(2);
    let counters = runtime.handle().counters();
    assert_eq!(four(&counters), (Some(0), None, None, None));
    assert_eq!(counters.link, Link::Up);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// One row of the table of snapshots taken inside a recovery: how the port comes to recover, the turn whose recovery half runs the recovery, whether a call ahead of the first turn asks a read of the port, and the four as a call reads them inside that recovery's restart.
type Inside = (Recovery, u32, bool, Four);

/// A snapshot taken while a recovery of the port runs holds the turn's report beside the port's two, its link and the port's seven as the look before left them, and the recovery shows behind the look that follows it. Over the mock port a call reads the counters while the polling thread stands inside the restart stage of a recovery, behind its turn's publication and ahead of its look. The call is made on a thread of its own, as a service's is, and the restart waits for its snapshot within the cases' bound:
///
/// - A reset that the port announces at its first service is recovered behind the first turn. Inside it the driver's two stand, which the first turn's report wrote where all four read absent ahead of that turn, and the port's two read absent: no look has written them yet, over a port as over a transport with none.
/// - A reset announced behind the first turn is recovered behind the second. Inside it the port's two read zero and zero, as the first look wrote them.
/// - A call ahead of the first turn leaves a note, and the first turn's look reads the port: the snapshot behind that look holds the six counts as the mock port gives them and the instant of their read. The port's prepare refuses each frame and leaves no error number, so the second turn's poll, which sends the client's opening frame, fails where the first turn's poll failed nothing, and a reset announced behind the first turn is recovered behind the second. Inside that recovery the driver's two are the second turn's, one failed poll whose last failure reads `Some(Some(0))`, a failure numbered zero; the port's two read zero and zero; and each of the seven reads as the snapshot behind the first look read it.
///
/// In every row the seven read inside the recovery as the snapshot ahead of the recovery's turn read them, and the link reads up there, where the transport holds its own link lost from the recovery's first stage to its last: in the first row since no look has written, in the two others as the first look wrote it. Behind the look of the recovery's turn the port's two read one and one, the link reads up and all seven read absent. The burst's report tells of each row that the port refused one prepare for each failed poll the row expects.
///
/// The case rejects an end of the seven written ahead of the port's recovery half or inside the recovery, whose third row reads the seven absent inside the recovery; a report written behind the port's recovery half, whose first and third rows read inside the recovery the driver's two of the turn before; a look made ahead of the port's recovery half, whose first row reads zero and zero inside the recovery; a board that writes ahead of the first look, whose port's two stand ahead of the first turn; a snapshot that reads the transport's own counts, which reads one recovery begun and none that left the link up inside the restart; a snapshot that reads the transport's own link at the call, which reads lost inside the restart; a shell that holds the lock of the turn's report across the port's recovery half, under which the call does not return and the restart's wait fails the case at its bound; and a refused prepare whose number of zero is lost on its way to the snapshot, whose third row reads another last failure.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_snapshot_inside_a_recovery_holds_the_turn_s_report_beside_the_port_s_two_of_the_look_before() {
    let refusing: Recovery = |port| {
        port.prepare = 0;
        port.prepare_error = 0;
    };
    let failed = (Some(1), Some(Some(0)), Some(0), Some(0));
    let rows: [Inside; 3] = [
        (
            |port| port.reset = true,
            1,
            false,
            (Some(0), None, None, None),
        ),
        (|_| {}, 2, false, (Some(0), None, Some(0), Some(0))),
        (refusing, 2, true, failed),
    ];
    for (at, (recovery, recovers, asks, expected)) in rows.into_iter().enumerate() {
        let kept: Rc<OnceCell<Handle>> = Rc::default();
        let inside: Rc<Cell<Option<Counters>>> = Rc::default();
        let (held, seen) = (Rc::clone(&kept), Rc::clone(&inside));
        let port = move |port: &mut MockPort| {
            recovery(port);
            // The restart stage of a recovery: the polling thread stands inside the port's recovery half.
            port.before_restart = Some(Box::new(move || {
                let Some(handle) = held.get().cloned() else {
                    return;
                };
                let (told, read) = mpsc::channel();
                thread::spawn(move || {
                    // Where the restart's wait ran out, the snapshot finds no receiver and is dropped.
                    let _ = told.send(handle.counters());
                });
                let snapshot = read.recv_timeout(PROMPT);
                seen.set(Some(
                    snapshot.expect("a call of the counters returns while a recovery runs"),
                ));
            }));
        };
        // The snapshot ahead of the recovery's turn: ahead of the first turn, or behind the first turn's look.
        let before = Cell::new(None);
        let keep = |handle: &Handle| {
            let ahead = handle.counters_unnoted();
            assert_eq!(four(&ahead), (None, None, None, None), "row {at}: ahead");
            before.set(Some(ahead));
            if asks {
                clock(READ_US);
                let _ = handle.counters();
            }
            assert!(kept.set(handle.clone()).is_ok(), "row {at}: one body");
        };
        let step = |script: &Counted, handle: &Handle, turn: u32| {
            if turn < recovers {
                assert_eq!(inside.get(), None, "row {at}: no recovery ran yet");
                let first = handle.counters_unnoted();
                let none_yet = (Some(0), None, Some(0), Some(0));
                assert_eq!(four(&first), none_yet, "row {at}: turn {turn}");
                let read = read_at(asks.then_some(READ_US));
                assert_eq!(seven(&first), read, "row {at}: behind the first look");
                before.set(Some(first));
                script.reset.set(true);
                return true;
            }
            let before = before
                .get()
                .expect("a snapshot ahead of the recovery's turn");
            let inside = inside.get();
            let counted = inside.as_ref().map(four);
            assert_eq!(counted, Some(expected), "row {at}: inside");
            let read = inside.as_ref().map(seven);
            assert_eq!(read, Some(seven(&before)), "row {at}: the seven inside");
            let link = inside.as_ref().map(|inside| inside.link);
            assert_eq!(link, Some(Link::Up), "row {at}: the link inside");
            let behind = handle.counters();
            let (polls, last, ..) = expected;
            assert_eq!(four(&behind), (polls, last, Some(1), Some(1)), "row {at}");
            assert_eq!(seven(&behind), [None; 7], "row {at}: the seven behind");
            assert_eq!(behind.link, Link::Up, "row {at}: the link behind");
            false
        };
        let (link, report) = over_watched_mock_port(SIX, port, mock::watch(), keep, step);
        let refused = expected.0.unwrap_or(0);
        assert_eq!(
            (
                link,
                report.resets,
                report.recoveries,
                report.prepare_refused
            ),
            (Link::Up, 1, 1, refused),
            "the premise of row {at}: one recovery, which left the link up, and a prepare the port refused for each failed poll"
        );
    }
}

/// The port's two and its link stand behind the stop as the last look wrote them. A runtime's polling thread writes them through the shell, tells its starter and returns a release that shows the port's stop proven, so the stop ends the runtime. A handle kept across the stop reads the three ahead of the stop and the same three behind it, in a run for each link a look writes: up behind three recoveries that each left it up, and down and lost behind three of which two did.
///
/// The case rejects a stop that clears the port's two, one that sets them back to zero, and one that writes a link of its own, whichever it writes: up, down for the port it stopped, or lost.
#[test]
fn the_port_s_two_stand_behind_the_stop_as_the_last_look_wrote_them() {
    for (left_up, link) in [(3, Link::Up), (2, Link::Down), (2, Link::Lost)] {
        stands_behind_the_stop(Recoveries { begun: 3, left_up }, link);
    }
}

/// One run of the stop's case: a runtime whose polling thread writes `written` and `link` through the shell, and a handle that reads them ahead of the stop and behind it.
fn stands_behind_the_stop(written: Recoveries, link: Link) {
    let started = spawn(
        Shell::new(Table::new(1, WORD_ONLY), 1),
        move |shell, tell| {
            shell.port(None, written, link);
            tell.send(Ok(Vec::new()));
            Ok(ReleaseReport {
                stages: vec![ReleaseStage::PortStop],
            })
        },
    );
    let runtime = started.expect("a polling thread that tells its starter starts");
    let handle = runtime.handle();
    let read = || {
        let counters = handle.counters();
        (
            counters.port_resets,
            counters.port_recoveries,
            counters.link,
        )
    };
    let stands = (Some(written.begun), Some(written.left_up), link);
    assert_eq!(read(), stands, "ahead of the stop");
    assert_eq!(
        runtime.stop().outcome,
        Outcome::Stopped,
        "the premise: the release shows the port's stop proven, so the stop ended the runtime"
    );
    assert_eq!(read(), stands, "behind the stop");
}

/// The calling thread's own CPU time in microseconds, by a call of the case's own on the calling thread's clock.
fn own_cpu_us() -> u64 {
    let mut read = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes one `timespec` through the pointer, which names a live local of that type, and keeps no pointer.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut read) };
    assert_eq!(failed, 0, "the calling thread's clock reads");
    u64::try_from(read.tv_sec).expect("seconds") * 1_000_000
        + u64::try_from(read.tv_nsec).expect("nanoseconds") / 1_000
}

/// THE NAMED CLOCK IS A LIVE THREAD'S, over a polling thread that works until the case tells it and then waits parked. A handle reads no CPU time ahead of the start. While the polling thread works and the case's thread pauses between its reads, the reading rises by 20 milliseconds. Then the polling thread waits parked and the case's own thread works for 20 milliseconds of its own CPU time, and over that stretch the reading rises by under 10. Behind the stop, which joins the thread, the handle reads no CPU time again, and no reading is a zero in the place of a missing one.
///
/// The second stretch rejects each other clock: the calling thread's own rises by the 20 milliseconds the case's thread works, and so do the process's, which adds every thread's time, and the wall's. The first stretch rejects a reading that stands.
#[test]
#[cfg_attr(
    miri,
    ignore = "reads the thread CPU-time clock, which Miri does not provide"
)]
fn the_cpu_time_read_is_of_the_polling_thread_s_own_clock_while_that_thread_runs() {
    /// The most pauses of a millisecond the case waits for the working thread's clock: half a minute.
    const PAUSES: u32 = 30_000;
    let shell = Shell::new(Table::new(1, WORD_ONLY), 1);
    let handle = shell.handle();
    assert_eq!(handle.poll_cpu_us(), None, "ahead of the start");
    let (rest, rests) = mpsc::channel::<()>();
    let (end, ends) = mpsc::channel::<()>();
    let started = spawn(shell, move |_, tell| {
        tell.send(Ok(Vec::new()));
        // A sender that is dropped ends the work and the wait alike.
        while matches!(rests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            std::hint::spin_loop();
        }
        let _ = ends.recv();
        Ok(ReleaseReport {
            stages: vec![ReleaseStage::PortStop],
        })
    });
    let runtime = started.expect("a polling thread that tells its starter starts");
    // The senders stand behind the runtime, so a failed assertion drops them first: the polling thread then ends, and the runtime's drop, which joins it, returns.
    let (rest, end) = (rest, end);
    let read = || {
        handle
            .poll_cpu_us()
            .expect("the polling thread runs its body")
    };
    let from_us = read();
    let worked = (0..PAUSES).any(|_| {
        thread::sleep(std::time::Duration::from_millis(1));
        read() - from_us >= 20_000
    });
    assert!(
        worked,
        "the working thread's clock rises by 20 milliseconds"
    );

    rest.send(()).expect("the polling thread works");
    let (from_us, own_us) = (read(), own_cpu_us());
    while own_cpu_us() - own_us < 20_000 {
        std::hint::spin_loop();
    }
    let parked_us = read() - from_us;
    assert!(parked_us < 10_000, "{parked_us} while the thread parks");

    end.send(()).expect("the polling thread waits");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    assert_eq!(handle.poll_cpu_us(), None, "behind the stop");
}

/// The invalidates an engine refused and the count of finished turns as the snapshot behind each turn of `reads` holds them, each beside its turn, over the mock port with no owner, at one scripted instant of the runtime's clock. An invalidate is submitted behind the first turn, so the second turn starts it, offers it to an engine with no session and ends it, and no later turn counts anything. The clock stands, so the invalidate is at no turn at its deadline.
fn refused_invalidate_read_behind(reads: &[u32]) -> Vec<(u32, Option<InvalidateRefusals>, u64)> {
    let mut read = Vec::new();
    let last = *reads.last().expect("a turn to read behind");
    at_one_instant(|| {
        over_mock_port(
            SIX,
            |_| {},
            |_, handle, turn| {
                if turn == 1 {
                    let deadline_us = handle.now_us() + 60_000_000;
                    let submitted = handle.invalidate(KEY, 5, 5, 0, deadline_us);
                    // The ticket is let go: the second turn ends the invalidate, and no case here reads its completion.
                    let _ = submitted.expect("the table takes the invalidate");
                }
                if reads.contains(&turn) {
                    let counters = handle.counters();
                    read.push((turn, counters.invalidate_refusals, counters.poll_turns));
                }
                turn < last
            },
        )
    });
    read
}

/// A COUNT THAT A TURN MOVES STANDS IN THAT TURN'S REPORT, and each report behind it keeps it. The invalidate is submitted behind the first turn, so the snapshot behind that turn holds the count of invalidates refused for no session at zero. The second turn starts the invalidate and offers it, the engine refuses it, the driver counts it and its word reads true: the snapshot behind the second turn holds one. The third turn and the three behind it count nothing, under a false word, and hand their reports none of the three counts: the snapshots behind the third turn and the sixth hold one, each beside its own count of turns.
///
/// The case rejects a polling turn that asks the driver's word ahead of the driver's turn, whose report carries a count one turn late and reads zero behind the second turn; one that hands its report none of the three, which reads zero behind every turn; and a shell that clears what a turn did not carry, which reads zero behind the third.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_invalidate_stands_in_the_report_of_the_turn_that_counted_it_and_in_each_behind_it() {
    let once = InvalidateRefusals {
        no_session: 1,
        ..InvalidateRefusals::default()
    };
    assert_eq!(
        refused_invalidate_read_behind(&[1, 2, 3, 6]),
        [
            (1, Some(InvalidateRefusals::default()), 1),
            (2, Some(once), 2),
            (3, Some(once), 3),
            (6, Some(once), 6)
        ],
        "the turn read behind, the invalidates an engine refused and the count of turns"
    );
}

/// A COUNT OF A TURN WHOSE REPORT NOBODY READ STANDS AT THE NEXT READ: the run of the case above with one call of the counters, behind the sixth turn. No turn of the run found a note of a reader, the second turn counted the invalidate and four turns that counted nothing followed it, and the snapshot holds one.
///
/// The case rejects a carry that waits for a reader: a polling turn that takes the driver's word and hands its report the three counts only where a call of the counters left a note loses the count of the second turn, and the snapshot reads zero.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_invalidate_that_no_call_read_in_its_turn_stands_at_the_first_read_four_turns_later() {
    let once = InvalidateRefusals {
        no_session: 1,
        ..InvalidateRefusals::default()
    };
    assert_eq!(
        refused_invalidate_read_behind(&[6]),
        [(6, Some(once), 6)],
        "the turn read behind, the invalidates an engine refused and the count of turns"
    );
}

/// A PUT THAT AN ENGINE REFUSED REACHES THE SNAPSHOT THROUGH THE POLLING TURN, over the mock port with no owner, at one scripted instant of the runtime's clock. A put is submitted through a loan behind the first turn, so the snapshot behind that turn holds the three counts at zero. The second turn starts the put and offers it to an engine with no session, the engine refuses it, the driver counts it for no session and its word reads true: the turn reads the three through the driver's accessor and hands them to its report. The snapshots behind the second turn and the third hold the puts at one for no session and the invalidates and the waits at zero.
///
/// The case rejects a driver whose accessor for the polling turn gives the puts as none counted, which reads zero behind the second turn though the driver's own snapshot holds the put.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_put_reaches_the_snapshot_through_the_polling_turn_that_counted_it() {
    let mut read = Vec::new();
    at_one_instant(|| {
        over_mock_port(
            SIX,
            |_| {},
            |_, handle, turn| {
                if turn == 1 {
                    let mut lent = handle.lend().expect("an entry is free");
                    assert!(lent.write(&[0xB7; 300]), "the object fits the caps");
                    let deadline_us = handle.now_us() + 60_000_000;
                    let submitted = lent.put(KEY, 1, 5, 295, 60_000, 0, deadline_us);
                    // The ticket is let go: the case reads no terminal.
                    let _ = submitted.expect("the table takes the put");
                }
                let counters = handle.counters();
                read.push((
                    turn,
                    counters.put_refusals,
                    counters.invalidate_refusals,
                    counters.put_source_waits,
                ));
                turn < 3
            },
        )
    });
    let (none, quiet) = (PutRefusals::default(), InvalidateRefusals::default());
    let once = PutRefusals {
        no_session: 1,
        ..none
    };
    assert_eq!(
        read,
        [
            (1, Some(none), Some(quiet), Some(0)),
            (2, Some(once), Some(quiet), Some(0)),
            (3, Some(once), Some(quiet), Some(0))
        ],
        "the turn read behind, the puts and the invalidates an engine refused and the puts' waits for a source slot"
    );
}

/// THE CARRY FOLLOWS THE DRIVER'S WORD, WHICH A REFUSED GET SETS AS WELL: a turn in which an engine refused a get, and no put and no invalidate, hands its report the three counts of the puts and the invalidates. Over the mock port with no owner, at one scripted instant of the runtime's clock, the case writes a report of its own behind the first turn that holds seven under each of the three, which no turn of the driver gave. The second turn offers no request, reads a false word and hands its report none of the three: the snapshot behind it holds the sevens. A get is then submitted. The third turn offers it to an engine with no session, the engine refuses it, the driver counts the get and sets its word: the turn reads the three, which stand at zero in the driver, and its report replaces the sevens. The snapshot behind the third turn holds the get counted once for no session and each of the three at zero.
///
/// The case rejects a word that a refused get leaves unset, under which the third turn hands its report none of the three and the snapshot keeps the sevens.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_that_refused_a_get_alone_hands_its_report_the_three_counts_of_puts_and_invalidates() {
    let shell: OnceCell<Arc<Shell>> = OnceCell::new();
    let mut sevens = None;
    let mut read = Vec::new();
    at_one_instant(|| {
        over_endpoints(
            false,
            SIX,
            |_| {},
            mock::watch(),
            |_, built| {
                let _ = shell.set(Arc::clone(built));
            },
            |_| {},
            |_, handle, turn| {
                if turn == 1 {
                    let shell = shell.get().expect("the fixture handed the shell");
                    sevens = Some(sevens_written(shell));
                }
                if turn == 2 {
                    let _ = get(handle, KEY);
                }
                if turn > 1 {
                    let counters = handle.counters();
                    read.push((
                        turn,
                        counters.refusals.map(|gets| gets.no_session),
                        counters.put_refusals,
                        counters.invalidate_refusals,
                        counters.put_source_waits,
                    ));
                }
                turn < 3
            },
        )
    });
    let sevens = sevens.expect("the step behind the first turn ran");
    let (none, quiet) = (PutRefusals::default(), InvalidateRefusals::default());
    assert_eq!(
        read,
        [
            (2, Some(0), Some(sevens.0), Some(sevens.1), Some(sevens.2)),
            (3, Some(1), Some(none), Some(quiet), Some(0))
        ],
        "the turn read behind, the gets refused for no session and the three counts of puts and invalidates"
    );
}

/// A report of seven under each of the three counts of refused puts and invalidates, which no turn of a driver gave, written into `shell` beside counters that hold nothing else; returns the sevens. A case writes it to tell a turn that kept the three it found from one that wrote the driver's own.
fn sevens_written(shell: &Shell) -> (PutRefusals, InvalidateRefusals, u64) {
    let sevens = (
        PutRefusals {
            no_session: 7,
            request_pressure: 7,
            unrouted: 7,
        },
        InvalidateRefusals {
            no_session: 7,
            request_pressure: 7,
            unrouted: 7,
            request_numbers_spent: 7,
        },
        7,
    );
    let written = crate::net::driver::Counters {
        fetch: FetchReport::default(),
        refusals: AdmissionRefusals::default(),
        entries_in_use: 0,
        late_results: 0,
        failed_polls: 0,
        last_failure: None,
        strangers: 0,
        received: 0,
        stale: 0,
        put_refusals: sevens.0,
        invalidate_refusals: sevens.1,
        put_source_waits: sevens.2,
    };
    shell.report(written, Some(sevens), None, 0);
    sevens
}

/// Runs `run` with the runtime's timer scripted at [`READ_US`] on this thread, and ends the script behind it. Every reading of the runtime's clock then answers that instant, a caller's, a drain's and a turn's alike, so a body that `run` turns on this thread turns at one instant and no pause of the thread brings a request to its deadline ahead of its offer. `run` may move the script on.
fn at_one_instant<R>(run: impl FnOnce() -> R) -> R {
    SIMULATED_US.set(Some(READ_US));
    let ran = run();
    SIMULATED_US.set(None);
    ran
}

/// A TURN UNDER A FALSE WORD LEAVES THE THREE AS THEY STOOD, IN ITS REPORT AND IN THE DRIVER, over the mock port with no owner, at one scripted instant. A put is submitted behind the first turn. The second turn offers it to an engine with no session and counts it under a true word: the snapshot behind that turn and the driver's own whole snapshot, [`Driver::counters`](crate::net::driver::Driver::counters), each hold the put once for no session. The case then writes a report of its own that holds seven under each of the three. The third turn counts nothing and reads a false word: it hands its report the driver's common counters and none of the three, so the snapshot behind it holds the sevens, as they stood in the report. The driver's whole snapshot behind that turn holds what the driver counted: the put once, no invalidate and no wait.
///
/// The case rejects a `Driver::counters` that is the common read alone, whose three read zero behind each turn, and a polling turn that hands its report the three under a false word, whose snapshot behind the third turn holds the driver's counts in the sevens' place.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_under_a_false_word_leaves_the_three_counts_in_its_report_and_in_the_driver_s_snapshot() {
    let shell: OnceCell<Arc<Shell>> = OnceCell::new();
    let mut sevens = None;
    let mut read = Vec::new();
    at_one_instant(|| {
        over_endpoints(
            false,
            SIX,
            |_| {},
            mock::watch(),
            |_, built| {
                let _ = shell.set(Arc::clone(built));
            },
            |_| {},
            |_, handle, turn| {
                let shell = shell.get().expect("the fixture handed the shell");
                if turn == 1 {
                    let mut lent = handle.lend().expect("an entry is free");
                    assert!(lent.write(&[0xB7; 300]), "the object fits the caps");
                    let deadline_us = handle.now_us() + 60_000_000;
                    let submitted = lent.put(KEY, 1, 5, 295, 60_000, 0, deadline_us);
                    // The ticket is let go: the case reads no terminal.
                    let _ = submitted.expect("the table takes the put");
                    return true;
                }
                let counters = handle.counters();
                let driver = shell.driver_counters();
                let driver = driver.expect("a turn of the serving loop finished");
                read.push((
                    turn,
                    (
                        counters.put_refusals,
                        counters.invalidate_refusals,
                        counters.put_source_waits,
                    ),
                    (
                        driver.put_refusals,
                        driver.invalidate_refusals,
                        driver.put_source_waits,
                    ),
                ));
                if turn == 2 {
                    sevens = Some(sevens_written(shell));
                }
                turn < 3
            },
        )
    });
    let sevens = sevens.expect("the step behind the second turn ran");
    let (quiet, none) = (InvalidateRefusals::default(), PutRefusals::default());
    let once = PutRefusals {
        no_session: 1,
        ..none
    };
    let counted = (once, quiet, 0);
    assert_eq!(
        read,
        [
            (2, (Some(once), Some(quiet), Some(0)), counted),
            (3, (Some(sevens.0), Some(sevens.1), Some(sevens.2)), counted)
        ],
        "the turn read behind, the three counts in the hosted snapshot and the three in the driver's whole snapshot"
    );
}

/// A PUT'S WAIT FOR A SOURCE SLOT REACHES THE SNAPSHOT THROUGH THE POLLING THREAD'S TURN, over the simulated link with an owner that answers. The arena holds one `ReadResponse` buffer, so the one client has one source slot, and a put of three fragments is published through it: the step that copies a fragment into the slot offers the engine the next fragment in the same call, and the engine refuses that one for want of a slot. The driver counts the put once, its word reads true, and the turn hands its report the three. Ahead of the put the snapshot holds the waits at zero, and behind the put's completion it holds one.
///
/// The case rejects a polling turn that hands its report the wait as zero, and one that hands its report none of the three: each reads zero behind the put.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_s_wait_for_a_source_slot_reaches_the_snapshot_through_the_polling_thread_s_turn() {
    let gate: Arc<Gate> = Arc::default();
    let mut config = link_config();
    use crate::storage::{PoolKind, PoolSpec};
    let response = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
    let pool = config.dataplane.pools.iter_mut().find(response);
    pool.expect("a read-response pool").count = 1;
    let runtime = super::link_up_over(config, None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let before = handle.counters().put_source_waits;
    let object = vec![0xB7; 3 * FRAGMENT_LEN as usize];
    let published = put(&handle, [0x51; 32], 1, &object, 0);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    assert_eq!(
        (before, handle.counters().put_source_waits),
        (Some(0), Some(1)),
        "the puts' waits for a source slot ahead of a put of three fragments through one source slot, and behind it"
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A REQUEST THAT REACHES ITS DEADLINE IN THE TABLE IS OFFERED TO NO ENGINE AND COUNTS NOTHING, over the mock port with no owner, at scripted instants. Behind the first turn a get, a put and an invalidate are submitted with a deadline one millisecond out, and the timer is moved to that deadline. The second turn's drain finds each at its deadline: the table writes the ending itself, `Expired` for the get and the invalidate and `NotStarted` for the put, and hands the polling side no start, so no engine is offered one of the three. The snapshot behind the second turn holds the gets refused for no session and each count of a put and an invalidate at zero. A get, a put and an invalidate with a far deadline follow: the third turn offers each to the engine, which holds no session, and each ends `OwnerUnavailable` and counts once for no session.
///
/// The case rejects a runtime in which no reading of the deadline stands ahead of the offer, neither the drain's nor that of the driver's submit nor that of its step: the first three are then offered, end `OwnerUnavailable` and count once each. Each of the three readings alone ends a request at its deadline with no offer, so the case tells none of them from the others.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_request_that_reaches_its_deadline_in_the_table_is_offered_to_no_engine_and_counts_nothing() {
    use super::super::handle::Ticket;
    use super::done;
    /// The three counts for no session as a snapshot holds them: the gets, the puts and the invalidates.
    fn no_session(counters: &Counters) -> [Option<u64>; 3] {
        [
            counters.refusals.map(|gets| gets.no_session),
            counters.put_refusals.map(|puts| puts.no_session),
            (counters.invalidate_refusals).map(|invalidates| invalidates.no_session),
        ]
    }
    /// A get, a put and an invalidate of one key, each ending at `deadline_us`; returns their tickets in that order.
    fn three(handle: &Handle, deadline_us: u64) -> [Ticket; 3] {
        let got = handle.get(KEY, 0, deadline_us);
        let mut lent = handle.lend().expect("an entry is free");
        assert!(lent.write(&[0xB7; 300]), "the object fits the caps");
        let put = lent.put(KEY, 1, 5, 295, 60_000, 0, deadline_us);
        let invalidated = handle.invalidate(KEY, 5, 5, 0, deadline_us);
        [
            got.expect("the table takes the get").ticket,
            put.expect("the table takes the put").ticket,
            (invalidated.expect("the table takes the invalidate")).ticket,
        ]
    }
    let (mut due, mut far) = (None, None);
    let mut read = Vec::new();
    at_one_instant(|| {
        over_mock_port(
            SIX,
            |_| {},
            |_, handle, turn| {
                let outcomes = |tickets: [Ticket; 3]| {
                    tickets.map(|ticket| done(handle.take(ticket)).outcome())
                };
                match turn {
                    1 => {
                        due = Some(three(handle, READ_US + 1_000));
                        SIMULATED_US.set(Some(READ_US + 1_000));
                    }
                    2 => {
                        let ended = outcomes(due.take().expect("the first step submitted"));
                        read.push((ended, no_session(&handle.counters())));
                        far = Some(three(handle, READ_US + 60_000_000));
                    }
                    _ => {
                        let ended = outcomes(far.take().expect("the second step submitted"));
                        read.push((ended, no_session(&handle.counters())));
                    }
                }
                turn < 3
            },
        )
    });
    assert_eq!(
        read,
        [
            (
                [Outcome::Expired, Outcome::NotStarted, Outcome::Expired],
                [Some(0); 3]
            ),
            ([Outcome::OwnerUnavailable; 3], [Some(1); 3])
        ],
        "the endings of a get, a put and an invalidate, and the gets, the puts and the invalidates counted for no session: at their deadline in the table, then offered to an engine with no session"
    );
}
