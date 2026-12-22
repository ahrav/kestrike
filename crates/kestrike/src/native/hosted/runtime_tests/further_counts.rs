//! What the hosted client's counters tell of a failed poll and of a recovery of the client's port: the four members behind the port's seven.
//!
//! Each of the two decision cases compares the whole snapshots of two runs that differ in one cause: a link that fails the client's calls beside an owner that stays silent, and a port that recovers beside one that stands. A service tells the two causes of a pair apart only where their snapshots differ. The other cases each hold one sentence of the contract on the four.
//!
//! The cases over the mock port run the runtime's body on the case's own thread, so each names the turn whose look wrote what it reads. The cases over the simulated link and over the transport that no datagram crosses start a polling thread, and the ones that name a turn hold that thread at the gate and step it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use super::super::handle::Counters;
use super::port_counts::{SIX, over_mock_port, over_watched_mock_port, seven, six};
use super::{
    Custody, FAR_US, Gate, KEY, PROMPT, Scripted, dark_start, done, get, link_config, link_heard,
    link_up, put,
};
use crate::native::mock::{self, MockPort};
use crate::native::{Link, RecoveryWatch};
use crate::net::FRAGMENT_LEN;
use crate::net::driver::Outcome;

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

/// `counters` with the four of `other` in their place: it equals `other` where the two snapshots differ in the four alone.
fn with_the_four_of(counters: Counters, other: &Counters) -> Counters {
    Counters {
        failed_polls: other.failed_polls,
        last_failure: other.last_failure,
        port_resets: other.port_resets,
        port_recoveries: other.port_recoveries,
        ..counters
    }
}

/// The snapshot of a runtime over the simulated link whose session stands open and which was given no request, behind nine further turns under `quiet`: what the case does to the gate once the owner's READY came in. Neither the start nor the wait submits a request, so the engine's two reports hold what a session's opening leaves.
fn quiet_link(quiet: impl FnOnce(&Gate)) -> Counters {
    let gate: Arc<Gate> = Arc::default();
    let (runtime, _) = link_heard(link_config(), &gate);
    quiet(&gate);
    gate.passed(9);
    let counters = runtime.handle().counters();
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
    counters
}

/// A failed receive or send of the client's own transport shows in the snapshot, and a silent owner does not. Over the simulated link, with the session open and no request, one run's transport fails each receive and each send of the client and the other run's owner takes no turn. Either way no reply reaches the client. The two snapshots differ: a snapshot that reads the same under both leaves a service no way to tell a transport that fails from an owner that does not answer.
///
/// They differ in the count of failed polls and in the last failure, and in no other member. Under the silent owner no poll failed. Under the failing transport at least eight of the nine turns failed their poll, since the turn in which the switch was set can have made its receive ahead of it, and the last failure is the transport's number, the receive's or a send's. The link has no port, so the port's two read absent in both runs while the driver's two stand.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent() {
    let failing = quiet_link(|gate| gate.failing.store(true, Ordering::SeqCst));
    let silent = quiet_link(|gate| gate.silent.store(true, Ordering::SeqCst));
    assert_ne!(
        failing, silent,
        "the snapshot of a link that fails each call beside the one of a silent owner"
    );
    assert_eq!(four(&silent), (Some(0), None, None, None));
    let (failed, last, resets, recoveries) = four(&failing);
    assert!(failed >= Some(8), "{failed:?} failed polls in nine turns");
    assert!(
        matches!(last, Some(Some(libc::EIO | libc::ESTALE))),
        "the last failure reads {last:?}"
    );
    assert_eq!((resets, recoveries), (None, None), "the link has no port");
    assert_eq!(
        with_the_four_of(failing, &silent),
        silent,
        "the two snapshots differ in the four alone"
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

/// A recovery of the client's port shows in the snapshot. Over the mock port one run's port announces a reset, which the second turn's service recovers with the link left up, and the other run's port stands throughout. Neither run calls the counters ahead of the look compared, so neither reads the port and both read its seven members absent: a run that had read the port would differ from the recovered one in those seven, whatever else the snapshot carries. The two snapshots differ: a snapshot that reads the same in both hides from a service that its port was reset.
///
/// They differ in the port's two counts and in no other member: one recovery begun and one that left the link up, beside none of either. The port's two read zero and not absent in the run that stood, which made no call of the counters ahead of the look and no read of the port: the look hands them on in every turn, and waits for neither.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_that_recovered_reads_otherwise_than_one_that_stood() {
    let (recovered, stood) = (third_turn(true), third_turn(false));
    assert_ne!(
        recovered, stood,
        "the snapshot behind a recovery that left the link up beside the one of a port that stood"
    );
    assert_eq!(four(&stood), (Some(0), None, Some(0), Some(0)));
    assert_eq!(four(&recovered), (Some(0), None, Some(1), Some(1)));
    assert_eq!(
        with_the_four_of(recovered, &stood),
        stood,
        "the two snapshots differ in the four alone"
    );
}

/// A poll that fails twice counts once, and its last failure is the later of the two. Over the simulated link a get is admitted, so its GET waits for the next poll's sends, and the transport then fails each call: that poll's receive fails with one number and its send of the GET with another. The count of failed polls rises by one for the two failures, and the last failure holds the send's number. The poll behind it fails its receive, and its send where the get's resend fell due: the count rises by one again and the last failure holds the number of that poll's last failed call. A poll the transport then serves leaves both as they stood: the last failure stays behind it, and only a rise of the count shows a new failure.
///
/// The case rejects a count of failures, which reads two behind the first failing poll, and a last failure that keeps a poll's first number.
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
    let _pending = get(&handle, KEY);
    gate.step();
    assert_eq!(four(&handle.counters()), (Some(0), None, None, None));
    let failed = || (gate.failed.each_ref()).map(|calls| calls.load(Ordering::SeqCst));
    gate.failing.store(true, Ordering::SeqCst);
    gate.step();
    assert_eq!(
        failed(),
        [1, 1],
        "the premise: one poll's receive and its send of the GET both failed"
    );
    let twice = (Some(1), Some(Some(libc::ESTALE)), None, None);
    assert_eq!(four(&handle.counters()), twice);
    gate.step();
    let [receives, sends] = failed();
    assert_eq!(receives, 2, "the premise: the second poll's receive failed");
    let later = if sends > 1 { libc::ESTALE } else { libc::EIO };
    let again = (Some(2), Some(Some(later)), None, None);
    assert_eq!(four(&handle.counters()), again);
    gate.failing.store(false, Ordering::SeqCst);
    gate.step();
    assert_eq!(failed(), [receives, sends], "the transport served the poll");
    assert_eq!(four(&handle.counters()), again);
    drop(shut);
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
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
    // Both invalidates wait in their entries while the gate is shut, so one turn starts both.
    let shut = gate.stall();
    gate.uncertain.store(true, Ordering::SeqCst);
    let deadline_us = handle.now_us() + FAR_US;
    let tickets = [KEY, [0x52; 32]].map(|key| {
        let submitted = handle.invalidate(key, 5, 5, 0, deadline_us);
        submitted.expect("the table takes the invalidate").ticket
    });
    drop(shut);
    for ticket in tickets {
        assert_eq!(done(handle.wait(ticket)).outcome(), Outcome::Acknowledged);
    }
    assert_ne!(
        gate.refused.load(Ordering::SeqCst),
        0,
        "the premise: the transport failed an INVALIDATE at its offer"
    );
    gate.one_header.store(true, Ordering::SeqCst);
    let object = vec![0xB7; 26 * FRAGMENT_LEN as usize];
    let published = put(&handle, [0x51; 32], 1, &object, 0);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    let [short, none] = (gate.partial.each_ref()).map(|sends| sends.load(Ordering::SeqCst));
    assert!(
        short > 0 && none > 0,
        "the premise: {short} sends were taken short and {none} not at all"
    );
    assert_eq!(four(&handle.counters()), (Some(0), None, None, None));
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
}

/// The look that ends the seven counts the recovery that ended them, and the port's two go on counting while the seven are absent. Over the mock port the first turn's snapshot, taken with no read of the port made, reads both counts zero and the seven absent. The second turn reads the port for the note the first look left, and the port then announces a reset. The third turn's service recovers it with the link left up: that turn's snapshot reads all seven absent and one recovery begun and one that left the link up, in the one snapshot. A second reset behind it is recovered in the fifth turn, and the counts read two and two with the seven still absent. No poll failed throughout.
///
/// The case rejects a shell that takes the port's two from another copy of the transport's report than the look's that judges the seven, or writes them a turn behind the seven: the third turn's snapshot then reads the seven absent beside no recovery begun. It rejects a look that hands the two on only where it writes the seven: the first turn's snapshot then reads them absent, and the fifth turn's reads one and one.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_look_that_ends_the_seven_counts_its_recovery_and_later_ones_count_with_the_seven_absent() {
    let ended = over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            let counters = handle.counters();
            let (read, recoveries) = match turn {
                1 => (false, 0),
                2 => (true, 0),
                3 | 4 => (false, 1),
                _ => (false, 2),
            };
            if read {
                assert_eq!(seven(&counters)[..6], six(SIX), "turn {turn}");
                assert!(counters.port_read_us.is_some(), "turn {turn}");
            } else {
                assert_eq!(seven(&counters), [None; 7], "turn {turn}");
            }
            let counted = (Some(0), None, Some(recoveries), Some(recoveries));
            assert_eq!(four(&counters), counted, "turn {turn}");
            if turn == 2 || turn == 4 {
                script.reset.set(true);
            }
            turn < 5
        },
    );
    assert_eq!(
        ended,
        (Link::Up, 2),
        "two recoveries, which left the link up"
    );
}

/// How a case scripts the recovery its mock port runs, and the watch that recovery runs under.
type Recovery = (fn(&mut MockPort), fn() -> RecoveryWatch);

/// A recovery that does not leave the link up raises the count of recoveries begun alone, and each later finished turn then fails its poll. Over the mock port the port announces a reset behind the first turn, and the second turn's service runs a recovery that ends with the link down, by a restart that fails behind a proven stop; with the link lost, by a stop that is not proven; or with the link lost and no device touched, under a watchdog that could not arm. In each the second turn's snapshot reads one recovery begun and none that left the link up, and no failed poll: the poll ran ahead of the recovery. Each later turn's poll fails at its receive on a transport that is closed: the count of failed polls rises by one a turn, and the last failure reads `Some(None)`. The port's two stay as the recovery left them.
///
/// The case rejects a count of recoveries begun that leaves out a recovery its watchdog refused, and one that counts each begun recovery as one that left the link up.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_recovery_that_leaves_the_link_down_or_lost_counts_as_begun_alone_and_each_later_poll_fails() {
    let ports: [(Link, Recovery); 3] = [
        (
            Link::Down,
            (|port| port.restart_error = Some(libc::EIO), mock::watch),
        ),
        (Link::Lost, (|port| port.proven_stops = 0, mock::watch)),
        (Link::Lost, (|_| {}, mock::unarmed_watch)),
    ];
    for (at, (left, (recovery, watch))) in ports.into_iter().enumerate() {
        let ended = over_watched_mock_port(SIX, recovery, watch(), |script, handle, turn| {
            let expected = match turn {
                1 => (Some(0), None, Some(0), Some(0)),
                2 => (Some(0), None, Some(1), Some(0)),
                later => (Some(u64::from(later) - 2), Some(None), Some(1), Some(0)),
            };
            let counters = handle.counters();
            assert_eq!(four(&counters), expected, "port {at}, turn {turn}");
            if turn == 1 {
                script.reset.set(true);
            }
            turn < 5
        });
        assert_eq!(ended, (left, 1), "port {at}: one recovery");
    }
}

/// A post that may have left a frame with the device begins a recovery at the end of its poll, and fails no poll; a send the port then takes none of, with no error, changes nothing. Over the mock port the ring takes no frame and the first post is uncertain: the port keeps the client's opening frame and reports it not taken. The snapshot behind the turn of that send reads one recovery begun, which left the link up, and no failed poll, since that send is short with no error. The client sends its opening frame again, the ring takes none of it, and all four stay as they stood.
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
        // Each send of the burst reaches the port's prepare once.
        port.probe = Some(Box::new(move |_| offered.set(offered.get() + 1)));
    };
    let began = Instant::now();
    let ended = over_mock_port(SIX, port, |_, handle, turn| {
        let sends = sends.get();
        let recoveries = u64::from(sends > 0);
        let expected = (Some(0), None, Some(recoveries), Some(recoveries));
        let counters = handle.counters();
        assert_eq!(four(&counters), expected, "turn {turn}, {sends} sends");
        let prompt = began.elapsed() < PROMPT;
        assert!(prompt, "the client sends its opening frame again");
        sends < 3
    });
    assert_eq!(ended, (Link::Up, 1), "one recovery, which left the link up");
}

/// On the transport that no datagram crosses the driver's two stand and the port's two read absent. A start over the scripted stages lends that transport, whose receive and send never fail: behind two turns the count of failed polls reads zero, no last failure stands, and the port's two are absent, since no report of a port exists there. The simulated link's half of the sentence stands in the first decision case, whose two runs read the port's two absent beside the driver's count.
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
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
}
