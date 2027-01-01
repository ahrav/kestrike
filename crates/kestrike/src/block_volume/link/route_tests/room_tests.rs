//! Two hosts on one sound connection with little room toward one of them. A slot is 10 ms and the bound
//! is 12 slots. No frame has a body here, so each frame and each control has 47 bytes. No dial that a host
//! asks for ever stands.

use super::*;

const BOUND: u64 = 12;
/// The first slot with little room. Both hosts have shown the connection by then.
const FROM: u64 = 16;
/// An ask, an answer and a longest frame: the least room of a bound that carries all three.
const ROOM: usize = 47 + 47 + 47;

/// What the caller has to send where there is little room.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Offer {
    /// The queue is filled in each slot.
    Queued,
    /// A frame at once in each slot.
    Now,
    /// One frame at once while the first ask waits, and one in each slot from this one on.
    GivenUp(u64),
}

#[derive(Clone, Copy, Debug)]
struct Narrow {
    /// In each `every` slots room comes `pieces` times, for `bytes` each time and first in slot `phase`.
    every: u64,
    pieces: u64,
    bytes: usize,
    phase: u64,
    offer: Offer,
    /// The caller offers ahead of each turn, and not behind it.
    ahead: bool,
    /// The host whose bytes find little room.
    me: usize,
}

/// Asks, answers and frames of the caller where there is little room, in this order.
#[derive(Debug, Default)]
struct Seen {
    /// The most slots from the making of one to its last byte, or to the end of the play.
    longest: [u64; 3],
    went: [u64; 3],
    /// Routes that ended, at either host.
    ends: u64,
}

/// Offers one frame at once while an ask waits, and never again.
fn give_up(link: &mut Caller<Side>, peer: Seat) {
    let now = link.send_now(peer, b"", |_| {});
    assert!(matches!(now, Err(NowError::Dropped(_, Unsent::InProgress))));
}

fn play(case: Narrow, slots: u64) -> Seen {
    let (clock, boot) = (Rc::new(Cell::new(0)), Instant::now());
    let at = |slot: u64| boot + Duration::from_millis(10 * slot);
    let mut links = [0, 1].map(|me| host_of(me, 1, 10 * BOUND as u32, 0));
    let [dials, accepts] = wire(&clock, false);
    let path = dials.wire.clone();
    links[0].dialled(Seat(1), dials, b"", at(0)).unwrap();
    links[1].attach(Seat(0), accepts, at(0)).unwrap();
    let to = 1 - case.me;
    let (mut seen, mut stream) = (Seen::default(), Vec::new());
    // The slot since which one of each kind waits, and which host has given an offer up.
    let (mut since, mut given_up) = ([None; 3], [false; 2]);
    for slot in 0..FROM + slots {
        clock.set(slot);
        if slot < FROM {
            for (host, link) in links.iter_mut().enumerate() {
                let _ = link.queue(Seat(1 - host as u8), b"");
                link.turn(at(slot + 1), || at(slot), |_| {});
            }
            continue;
        }
        let turn = slot - FROM + case.every - case.phase;
        let comes = turn.is_multiple_of(case.every / case.pieces);
        *path.borrow_mut().room[to].get_or_insert(0) += usize::from(comes) * case.bytes;
        let offers = match case.offer {
            Offer::GivenUp(from) => slot - FROM >= from,
            _ => true,
        };
        for (host, link) in links.iter_mut().enumerate() {
            let (peer, here) = (Seat(1 - host as u8), host == case.me);
            let offer = |link: &mut Caller<Side>| match case.offer {
                Offer::Queued => while link.queue(peer, b"").is_ok() {},
                _ => drop(link.send_now(peer, b"", |_| {})),
            };
            if here {
                let wire = path.borrow();
                let came = wire.toward[host].iter().filter(|(at, _)| *at <= slot);
                if came.skip(7).step_by(HEADER).any(|(_, kind)| *kind == b'Q') {
                    since[1].get_or_insert(slot);
                }
                if offers {
                    since[2].get_or_insert(slot);
                }
            }
            if here && offers && case.ahead {
                offer(link);
            }
            let turn = link.turn(
                at(slot + 1),
                || at(slot),
                |event| seen.ends += u64::from(matches!(event, Event::SendsEnd(..))),
            );
            // An ask goes with each dial.
            if turn.dial.contains(peer) {
                if !given_up[host] && (!here || matches!(case.offer, Offer::GivenUp(_))) {
                    give_up(link, peer);
                    given_up[host] = true;
                }
                if here {
                    since[0].get_or_insert(slot);
                }
            }
            if here && offers && !case.ahead {
                offer(link);
            }
            if !here {
                continue;
            }
            // What went out in this slot arrives in the next one.
            let wire = path.borrow();
            let new = wire.toward[to].iter().filter(|(at, _)| *at == slot + 1);
            stream.extend(new.map(|(_, byte)| *byte));
            while stream.len() >= HEADER {
                let word: Vec<u8> = stream.drain(..HEADER).collect();
                let mut kinds = b"QAK".iter();
                let kind = kinds.position(|kind| *kind == word[7]).unwrap();
                seen.went[kind] += 1;
                if let Some(from) = since[kind].take() {
                    seen.longest[kind] = seen.longest[kind].max(slot - from);
                }
            }
        }
    }
    for (kind, from) in since.into_iter().enumerate() {
        let waits = from.map_or(0, |from| FROM + slots - from);
        seen.longest[kind] = seen.longest[kind].max(waits);
    }
    seen
}

/// Ahead of an ask, an answer or the frame that waits stand at most the rest of what is under way, one of
/// each other kind and a second ask. That is less than the room of two bounds, so each is whole within 24
/// slots: with the room of a bound at one time, in pieces of a frame, and in 12 pieces where nothing has to
/// go in one write; from each slot of the bound on; and with a third more. A host asks where it heard
/// nothing for a bound, and back where it is asked. The case checks for 6 to 21 asks sent in 240 slots. In
/// these plays, whose frames have no body, a frame at once goes within three bounds; the text of the module
/// says where the observed limit was four. The answer comes two slots behind the ask, and the next ask is
/// made a bound later and gone two bounds behind that, so there are six at least. Each host has an offer
/// that came back while an ask waited and is given up. It changes none of that.
#[test]
fn room_for_one_of_each_in_a_bound_carries_all_three() {
    for (room, frames) in [(ROOM, 3), (ROOM + 47, 4)] {
        for (offer, pieces) in [Offer::Queued, Offer::Now, Offer::GivenUp(120)]
            .into_iter()
            .flat_map(|offer| [1, frames, BOUND].map(|pieces| (offer, pieces)))
        {
            if offer != Offer::Queued && pieces == BOUND {
                // A send at once ends the stream that takes a part of it.
                continue;
            }
            for (phase, me, ahead) in (0..4 * BOUND).map(|n| (n / 4, n as usize % 2, n % 4 > 1)) {
                let case = Narrow {
                    every: BOUND,
                    pieces,
                    bytes: room.div_ceil(pieces as usize),
                    phase,
                    offer,
                    ahead,
                    me,
                };
                let seen = play(case, 240);
                let [ask, answer, frame] = seen.longest;
                let most = if offer == Offer::Queued { 24 } else { 36 };
                let right = ask.max(answer) <= 24 && frame <= most && seen.ends == 0;
                assert!(right, "{case:?}: {seen:?}");
                assert!((6..=21).contains(&seen.went[0]), "{case:?}: {seen:?}");
            }
        }
    }
}

/// Room for 47 bytes in each 16th slot is less than a bound needs, and one kind can keep another one here
/// for good. A frame that is offered at once behind each turn finds that room used by a control. Nothing is
/// promised then but this: no route ends for it.
#[test]
fn a_connection_with_less_room_keeps_its_route() {
    for offer in [Offer::Now, Offer::GivenUp(u64::MAX)] {
        let case = Narrow {
            every: 16,
            pieces: 1,
            bytes: 47,
            phase: 0,
            offer,
            ahead: false,
            me: 0,
        };
        let seen = play(case, 640);
        assert_eq!(seen.ends, 0, "{case:?}: {seen:?}");
    }
}
