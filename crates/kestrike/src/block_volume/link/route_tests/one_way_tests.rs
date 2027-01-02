//! Two hosts whose connection stops to carry one way and goes on to carry the other. A slot is 10
//! ms and bytes take one slot, so each number here is worked by hand from the slots.

use super::*;

/// What the connection does from the cut on with the bytes toward the deaf host.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Toward {
    /// It carries them as before.
    Whole,
    /// It takes them and brings none.
    Lost,
    /// It finds no room for any.
    Full,
    /// It takes one in each slot.
    OneASlot,
}

#[derive(Clone, Copy, Debug)]
struct Play {
    deaf: usize,
    toward: Toward,
    /// Slots that a peer may owe a frame.
    bound: u64,
    /// Slots from each host's dial to its connection. None is a host whose dials all fail.
    connect: [Option<u64>; 2],
    cut: u64,
    /// The other host has something to say from this slot on.
    speaks: u64,
    /// The connection is sound again so many slots behind the cut.
    heals: Option<u64>,
}

/// From the cut on, by host.
#[derive(Debug, Default, PartialEq)]
struct Seen {
    dials: [u64; 2],
    /// Routes that ended.
    ends: [u64; 2],
    /// Slots from the cut to the first frame made at or behind it.
    first: [Option<u64>; 2],
    /// The most slots without a frame.
    gap: [u64; 2],
}

fn play(case: &Play, slots: u64) -> Seen {
    let (clock, boot) = (Rc::new(Cell::new(0)), Instant::now());
    let at = |slot: u64| boot + Duration::from_millis(10 * slot);
    let mut links = [0, 1].map(|me| host(me, 1, (10 * case.bound) as u32));
    let [dials, accepts] = wire(&clock, false);
    let old = dials.wire.clone();
    links[0].dialled(Seat(1), dials, b"b", at(0)).unwrap();
    links[1].attach(Seat(0), accepts, at(0)).unwrap();
    let mut offers: Vec<(u64, usize, Side)> = Vec::new();
    let (mut seen, mut last) = (Seen::default(), [case.cut; 2]);
    for slot in 0..=case.cut + slots {
        clock.set(slot);
        let behind = slot.checked_sub(case.cut);
        if let Some(behind) = behind {
            let whole = case.toward == Toward::Whole || case.heals.is_some_and(|at| at <= behind);
            let mut wire = old.borrow_mut();
            wire.lost_to = (!whole && case.toward == Toward::Lost).then_some(case.deaf);
            wire.room[case.deaf] = match case.toward {
                Toward::Full if !whole => Some(0),
                Toward::OneASlot if !whole => Some(1),
                _ => None,
            };
        }
        for (_, dialler, side) in offers.extract_if(.., |(due, ..)| *due == slot) {
            let (me, peer) = (side.me, Seat(1 - side.me as u8));
            if me == dialler {
                let _ = links[me].dialled(peer, side, b"b", at(slot));
            } else {
                let _ = links[me].attach(peer, side, at(slot));
            }
        }
        for (me, link) in links.iter_mut().enumerate() {
            let peer = Seat(1 - me as u8);
            if me == case.deaf || slot >= case.speaks {
                let _ = link.queue(peer, &slot.to_le_bytes());
            }
            let turn = link.turn(
                at(slot + 1),
                || at(slot),
                |event| match (event, behind) {
                    (Event::Packet(p), Some(behind)) => {
                        let made = p.body.try_into().map_or(0, u64::from_le_bytes);
                        if made >= case.cut {
                            seen.first[me].get_or_insert(behind);
                            last[me] = slot;
                        }
                    }
                    (Event::SendsEnd(..), Some(_)) => seen.ends[me] += 1,
                    _ => (),
                },
            );
            if behind.is_none() {
                continue;
            }
            seen.gap[me] = seen.gap[me].max(slot - last[me]);
            if turn.dial.contains(peer) {
                seen.dials[me] += 1;
                if let Some(connect) = case.connect[me] {
                    let sides = wire(&clock, false).map(|side| (slot + connect, me, side));
                    offers.extend(sides);
                }
            }
        }
    }
    seen
}

/// The bound of 12 slots runs out for the deaf host, whose ask is heard 2 slots later. The other one
/// asks back, has no answer for 12 slots, and its dial stands in the next. The answer to its beat
/// comes in 2 more, and its next frame is made one slot behind that and heard in another. Where one
/// byte comes in each slot, the deaf host has read bytes for the bound one slot later. The cut lies
/// at each slot of two bounds, behind a host that spoke all the time and one that begins at the cut,
/// so that an exchange of asks can lose its last answer.
#[test]
fn a_host_that_is_not_heard_dials_though_it_hears_the_other() {
    let ways = [
        (Toward::Lost, 31),
        (Toward::Full, 31),
        (Toward::OneASlot, 32),
    ];
    for (deaf, (toward, first)) in [0, 1]
        .into_iter()
        .flat_map(|deaf| ways.map(|way| (deaf, way)))
    {
        let mut connect = [Some(1); 2];
        connect[deaf] = None;
        for (cut, spoke) in (16..40).flat_map(|cut| [(cut, true), (cut, false)]) {
            let case = Play {
                deaf,
                toward,
                bound: 12,
                connect,
                cut,
                speaks: if spoke { 0 } else { cut },
                heals: None,
            };
            let seen = play(&case, 100);
            let (at, other) = (seen.first[deaf].unwrap_or(u64::MAX), 1 - deaf);
            assert!(at == first || !spoke && at < first, "{case:?}: {seen:?}");
            assert_eq!((seen.dials[other], seen.ends), (1, [1, 1]), "{case:?}");
            assert!(seen.gap[other] <= 1, "{case:?}: {seen:?}");
        }
    }
}

/// A frame of 55 bytes that go one by one is whole in time for a bound of 60 slots. A host that has
/// nothing to say for 25 bounds answers its peer, which asks and dials for each silence.
#[test]
fn a_slow_or_quiet_host_keeps_its_route_and_does_not_dial() {
    for deaf in [0, 1] {
        for (toward, bound, speaks, first) in [
            (Toward::OneASlot, 60, 0, Some(55)),
            (Toward::Whole, 12, u64::MAX, None),
        ] {
            let mut connect = [Some(1); 2];
            connect[deaf] = None;
            let case = Play {
                deaf,
                toward,
                bound,
                connect,
                cut: 70,
                speaks,
                heals: None,
            };
            let seen = play(&case, 300);
            let other = 1 - deaf;
            assert_eq!((seen.dials[other], seen.ends), (0, [0, 0]), "{case:?}");
            assert_eq!((seen.first[deaf], seen.gap[other]), (first, 0), "{case:?}");
        }
    }
}

/// The deaf host dials at slot 12 and the other at 26. Their connections stand in the same slot, or
/// either one stands a slot or two ahead. Each host changes its route twice at most, and the deaf one
/// hears the other within two slots of the time that one dial alone takes.
#[test]
fn dials_of_both_hosts_behind_a_lost_direction_leave_one_connection() {
    for (deaf, toward) in [0, 1]
        .map(|deaf| [(deaf, Toward::Lost), (deaf, Toward::Full)])
        .concat()
    {
        for wait in 13..=17 {
            let mut connect = [Some(1); 2];
            connect[deaf] = Some(wait);
            let case = Play {
                deaf,
                toward,
                bound: 12,
                connect,
                cut: 16,
                speaks: 0,
                heals: None,
            };
            let seen = play(&case, 200);
            assert_eq!(seen.dials[1 - deaf], 1, "{case:?}: {seen:?}");
            assert!(
                seen.first[deaf].is_some_and(|at| at <= 33) && seen.gap[1 - deaf] <= 3,
                "{case:?}: {seen:?}"
            );
            assert!(
                seen.ends.iter().all(|ends| (1..=2).contains(ends)),
                "{case:?}: {seen:?}"
            );
        }
    }
}

/// The dial of the host that is not heard is asked for at slot 26, stands at 29 and is answered at 31.
/// The connection finds room again at 29 at the latest: the ask that waited there is answered at 31
/// too, and the route is read first. One slot later the dial has the route.
#[test]
fn a_direction_that_is_back_ahead_of_the_dial_keeps_the_route() {
    for deaf in [0, 1] {
        for (heals, ends) in [(27, 0), (28, 0), (29, 0), (30, 1)] {
            let mut connect = [Some(3); 2];
            connect[deaf] = None;
            let case = Play {
                deaf,
                toward: Toward::Full,
                bound: 12,
                connect,
                cut: 16,
                speaks: 0,
                heals: Some(heals),
            };
            let seen = play(&case, 200);
            assert_eq!(
                (seen.dials[1 - deaf], seen.ends),
                (1, [ends; 2]),
                "{case:?}"
            );
            assert_eq!(seen.first[deaf], Some(heals + 1), "{case:?}");
        }
    }
}

/// Both hosts stay on a sound connection. From slot 16 on neither has more to say than one frame of 51
/// bytes, and the connection has room for 47 bytes toward the other host in each 16th slot alone. Both
/// ask for each bound of silence. The first window is the ask's and the second the answer's. The frame
/// has 47 bytes in the third and its last four in the fourth, which are read one slot later.
#[test]
fn a_frame_goes_through_windows_that_fit_one_control() {
    let (clock, boot) = (Rc::new(Cell::new(0)), Instant::now());
    let at = |slot: u64| boot + Duration::from_millis(10 * slot);
    let mut links = [0, 1].map(|me| host(me, 1, 120));
    let [dials, accepts] = wire(&clock, false);
    let path = dials.wire.clone();
    links[0].dialled(Seat(1), dials, b"b", at(0)).unwrap();
    links[1].attach(Seat(0), accepts, at(0)).unwrap();
    let (mut heard, mut ends) = (None, 0);
    for slot in 0..=16 + 640 {
        clock.set(slot);
        if slot >= 16 && slot % 16 == 0 {
            path.borrow_mut().room[1] = Some(if slot == 16 { 0 } else { HEADER });
        }
        for (me, link) in links.iter_mut().enumerate() {
            let peer = Seat(1 - me as u8);
            if slot < 16 {
                let _ = link.queue(peer, b"");
            } else if slot == 16 && me == 0 {
                link.queue(peer, b"user").unwrap();
            }
            link.turn(
                at(slot + 1),
                || at(slot),
                |event| match event {
                    Event::Packet(p) if p.body == b"user" => heard = heard.or(Some(slot - 16)),
                    Event::SendsEnd(..) => ends += 1,
                    _ => (),
                },
            );
        }
    }
    assert_eq!((heard, ends), (Some(65), 0));
}
