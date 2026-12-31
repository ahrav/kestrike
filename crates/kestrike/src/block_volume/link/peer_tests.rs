//! One peer without the turns of a link: what moves its route, what ends a dial, and what comes back from a path that fails.

use super::caller::{Event, Fault, Stream};
use super::frame::{Ask, FAMILY, FrameId, HEADER, Reject};
use super::frame_tests::{LOCAL, ONE, RUN, TWO, answer, format, frame, question};
use super::peer::{HIGHER, LOWER, Peer, ROUTE};
use super::queue::Pass;
use super::queue_tests::Script;
use std::io;
use std::time::{Duration, Instant};

const OWED: Duration = Duration::from_millis(100);

impl Stream for Script {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

/// The peer of a host with the lower seat: its own dial is `LOWER`.
fn peer() -> Peer<Script> {
    let span = HEADER + 8;
    let banks = [3 * span, HEADER + span, 2 * span];
    Peer::new(ONE, 0, LOWER, banks, 2, span).unwrap()
}

/// Reads the route, each trial and the route once more, and writes on the trials, under a clock that stands at `at`. Where `late` holds, the look behind the first read alone is at the cutoff, so that nothing but the frame that it holds back keeps the visit from its next read.
fn visit(peer: &mut Peer<Script>, at: Instant, late: bool, hear: &mut impl FnMut(Event<'_>)) {
    let (format, last, mut looks) = (format(LOCAL), &mut 100, 0);
    let mut pass = Pass {
        cutoff: at + Duration::from_nanos(1),
        owed: OWED,
        open: true,
        asked: None,
        read: None,
        brought: false,
    };
    let mut now = || {
        looks += 1;
        at + Duration::from_nanos(u64::from(late && looks == 2))
    };
    peer.room = 4;
    peer.release(format, last, &mut pass, &mut now, hear);
    for i in [ROUTE, LOWER, HIGHER, ROUTE] {
        peer.visit(i, format, last, &mut pass, &mut now, hear);
    }
    peer.speak(format, at, hear);
}

fn send(stream: &Script, bytes: &[u8]) {
    stream.0.borrow_mut().sent.extend(bytes);
}

/// Gives the peer a route on the dial of side `i` that the ask 1 of this end has shown.
fn route(peer: &mut Peer<Script>, i: usize, at: Instant) -> Script {
    let stream = Script::default();
    peer.candidate(i, stream.clone(), Ask(1), at + OWED, None);
    visit(peer, at, false, &mut |_| {});
    send(&stream, &answer(ONE, 1));
    visit(peer, at, false, &mut |_| {});
    assert!(peer.stream.is_some());
    stream
}

/// The trial uses the last place. A look with no room even for a byte cannot use the trial's
/// read to declare the route quiet and then give the trial that route.
#[test]
fn a_look_that_reads_no_byte_cannot_borrow_another_streams_read() {
    let (at, mut p) = (Instant::now(), peer());
    let late = at + 3 * OWED;
    let old = route(&mut p, LOWER, at);
    let (trial, fmt) = (Script::default(), format(LOCAL));
    p.candidate(LOWER, trial.clone(), Ask(200), late + OWED, None);
    p.speak(fmt, at, &mut |_| {});
    let mut pass = Pass {
        cutoff: late + OWED,
        owed: OWED,
        open: true,
        asked: None,
        read: None,
        brought: false,
    };
    let mut see = |i, time, room| {
        let mut hear = |e: Event<'_>| assert!(!matches!(e, Event::Promoted(..)));
        p.room = room;
        p.visit(i, fmt, &mut 100, &mut pass, &mut || time, &mut hear);
    };
    send(&old, &question(ONE, 9));
    send(&old, &frame(ONE, 11, b""));
    see(super::peer::ROUTE, at, 1);
    send(&trial, &frame(ONE, 12, b""));
    see(LOWER, late, 1);
    see(super::peer::ROUTE, late, 0);
    assert_eq!(old.0.borrow().sent.len(), 1);
    send(&trial, &answer(ONE, 200));
    see(LOWER, late, 1);
}

/// The read at 1 ms returns before its clock is sampled at 60. The next read at 111 starts
/// a new row for the 100 ms bound; its third sample, not its second, ends the trial.
#[test]
fn a_pause_after_a_read_does_not_buy_a_trial_timeout() {
    let (at, ms, mut p) = (Instant::now(), Duration::from_millis(1), peer());
    let (s, fmt) = (Script::default(), format(LOCAL));
    p.candidate(HIGHER, s.clone(), Ask(200), at + OWED, None);
    p.speak(fmt, at, &mut |_| {});
    let mut pass = Pass {
        cutoff: at + 3 * OWED,
        owed: OWED,
        open: true,
        asked: None,
        read: None,
        brought: false,
    };
    let mut ended = Vec::new();
    for (start, observed) in [(1, 60), (111, 111), (161, 161), (211, 211)] {
        send(&s, &[0]);
        p.room = 1;
        let mut clock = [at + ms * start, at + ms * observed].into_iter();
        let mut now = || clock.next().unwrap();
        let mut hear = |e: Event<'_>| {
            if matches!(e, Event::CandidateSendsEnd(_, Fault::Unanswered)) {
                ended.push(start);
            }
        };
        p.visit(HIGHER, fmt, &mut 100, &mut pass, &mut now, &mut hear);
    }
    assert_eq!(ended, [211]);
}

/// The trial hears a sound frame and the answer to an ask of another number, and never the answer to its own.
#[test]
fn a_trial_without_the_answer_to_its_ask_gets_no_route_and_ends_at_its_bound() {
    let (at, mut peer) = (Instant::now(), peer());
    let stream = Script::default();
    peer.candidate(HIGHER, stream.clone(), Ask(7), at + OWED, None);
    visit(&mut peer, at, false, &mut |_| {});
    send(
        &stream,
        &[frame(ONE, 5, b"own"), answer(ONE, 6).to_vec()].concat(),
    );
    let mut told = Vec::new();
    for wait in [OWED / 2, OWED - Duration::from_nanos(1), OWED, 2 * OWED] {
        visit(&mut peer, at + wait, false, &mut |event| match event {
            Event::Packet(p) => told.push((wait, p.id.serial)),
            Event::CandidateSendsEnd(ONE, Fault::Unanswered) => told.push((wait, 0)),
            other => panic!("{other:?}"),
        });
        assert!(peer.stream.is_none(), "a frame is no answer");
    }
    assert_eq!(told, [(OWED / 2, 5), (OWED, 0)]);
    assert_eq!(stream.0.borrow().got, question(LOCAL, 7));
}

/// A read of the route is observed at the cutoff, so its frame is held. The answer on the trial is there and could be read.
#[test]
fn a_frame_that_the_route_brought_goes_ahead_of_the_connection_that_takes_it() {
    let (at, mut peer) = (Instant::now(), peer());
    let old = route(&mut peer, HIGHER, at);
    let new = Script::default();
    // The dial of the lower seat takes the route also from one that brings frames.
    peer.candidate(LOWER, new.clone(), Ask(2), at + OWED, None);
    visit(&mut peer, at, false, &mut |_| {});
    send(&old, &frame(ONE, 11, b"old"));
    send(
        &new,
        &[answer(ONE, 2).to_vec(), frame(ONE, 12, b"new")].concat(),
    );
    let mut told = Vec::new();
    let mut note = |event: Event<'_>| match event {
        Event::Packet(p) => told.push(p.id.serial),
        Event::Promoted(ONE, RUN) => told.push(0),
        Event::SendsEnd(ONE, Fault::Superseded) => (),
        other => panic!("{other:?}"),
    };
    visit(&mut peer, at, true, &mut note);
    for ns in 1..=2 {
        visit(&mut peer, at + Duration::from_nanos(ns), false, &mut note);
    }
    assert_eq!(told, [11, 0, 12]);
    assert_eq!(new.0.borrow().got, question(LOCAL, 2));
}

/// One bit of a length is off, so that a frame with a body of one byte ends ahead of it. The next
/// frame is sound, and by that length it begins one byte too soon. Behind a sound frame of another
/// seat it begins where it should.
#[test]
fn a_failed_seal_ends_its_connection_and_a_misfit_of_the_route_costs_itself_alone() {
    let mut damaged = frame(ONE, 7, b"A");
    damaged[0] = 0;
    for (first, why) in [(damaged, Reject::Seal), (frame(TWO, 7, b"A"), Reject::Seat)] {
        for routed in [true, false] {
            let (at, mut peer) = (Instant::now(), peer());
            let stream = if routed {
                let stream = route(&mut peer, HIGHER, at);
                let id = FrameId {
                    run: RUN,
                    serial: 2,
                };
                let head = format(LOCAL).header(FAMILY, id, b"own");
                peer.tx.push(2, head, b"own");
                stream
            } else {
                let stream = Script::default();
                peer.candidate(HIGHER, stream.clone(), Ask(1), at + OWED, None);
                stream
            };
            send(&stream, &[first.clone(), frame(ONE, 8, b"")].concat());
            let (mut told, mut back, mut ends) = (Vec::new(), 0, 0);
            for _ in 0..2 {
                visit(&mut peer, at, false, &mut |event| match event {
                    Event::Packet(p) => told.push(Ok(p.id.serial)),
                    Event::Rejected(ONE, why) => told.push(Err(why)),
                    Event::SendsEnd(ONE, Fault::BadFrame) if routed => ends += 1,
                    Event::CandidateSendsEnd(ONE, Fault::BadFrame) if !routed => ends += 1,
                    Event::NotSent(ticket, 0, b"own") if ticket.id.serial == 2 => back += 1,
                    Event::Sent(ticket) => assert_eq!(ticket.id.serial, 2),
                    other => panic!("{other:?}"),
                });
            }
            let lost = why == Reject::Seal;
            let behind = (!lost).then_some(Ok(8));
            let wanted: Vec<_> = [Err(why)].into_iter().chain(behind).collect();
            assert_eq!(told, wanted, "routed: {routed}");
            let ended = usize::from(lost || !routed);
            assert_eq!(
                (ends, back),
                (ended, usize::from(lost && routed)),
                "{why:?}"
            );
            assert_eq!(peer.stream.is_some(), routed && !lost, "{why:?}");
        }
    }
}

/// The peer asks on the route, as it does where it heard nothing for its bound, and its frames go on.
/// The route is this host's dial, as the next one is, and such a dial takes no route that carries both
/// ways. The answer to this end's ask stays out, comes in time, or comes behind the
/// dial.
#[test]
fn a_route_that_does_not_answer_for_the_bound_gives_way_to_a_dial() {
    let ms = Duration::from_millis(1);
    for (answered, moves) in [(None, true), (Some(99), false), (Some(101), false)] {
        let (at, mut peer) = (Instant::now(), peer());
        let old = route(&mut peer, LOWER, at);
        send(&old, &question(ONE, 9));
        visit(&mut peer, at, false, &mut |_| {});
        let new = Script::default();
        let mut told = Vec::new();
        for slot in [99, 100, 101, 102] {
            send(&old, &frame(ONE, slot, b"on"));
            if answered == Some(slot) {
                send(&old, &answer(ONE, 101));
            }
            visit(
                &mut peer,
                at + ms * slot as u32,
                false,
                &mut |event| match event {
                    Event::Packet(p) => assert_eq!(p.id.serial, slot),
                    Event::Promoted(ONE, RUN) => told.push(slot),
                    Event::SendsEnd(ONE, Fault::Superseded) if moves => (),
                    Event::CandidateSendsEnd(ONE, Fault::Superseded) if !moves => (),
                    other => panic!("{other:?}"),
                },
            );
            if slot == 100 {
                let ends = at + ms * slot as u32 + OWED;
                peer.candidate(LOWER, new.clone(), Ask(200), ends, None);
            } else if slot == 101 {
                send(&new, &answer(ONE, 200));
            }
        }
        assert_eq!(told, Vec::from_iter(moves.then_some(102)), "{answered:?}");
    }
}
