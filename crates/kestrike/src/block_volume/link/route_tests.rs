//! Two hosts with a [`Link`] each, and the connections between them in memory. A step is 1 ms and
//! bytes take one step. Each host makes one frame for the other in each slot of 100 steps, offers
//! again what comes back as not sent, and dials when its `Link` asks. Every case runs over the 100
//! distances of the two hosts' slots, with new connections taken ahead of each turn and behind it.
//! The search at the end plays drawn faults on hosts whose clocks, slots and bounds differ.

use super::turn_tests::Caller;
use super::*;
use crate::instrument::allocations;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::num::NonZeroU32;
use std::rc::Rc;

mod one_way_tests;
mod room_tests;
mod schedule_tests;

const SLOT: u64 = 100;
const OWED: u64 = 500;
/// From here on the first connection takes bytes and brings none.
const CUT: u64 = 1_000;
const LAST: u64 = 4_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dial {
    Works,
    Refused,
    /// It connects at both ends, takes bytes and brings none.
    Swallows,
    /// Application bytes in one direction never arrive, although the handshake completed.
    OneWay(usize),
    /// The dialler's bytes take longer than its bound and the slot in which it reads next; the accept and the other leg are prompt.
    /// The dialler gives the dial up, and the other host then reads the answer to its own ask.
    GivenUp,
    /// The first one swallows, and brings its bytes when the old connection does. Those behind
    /// it are refused.
    Stalls,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Old {
    Silent,
    /// It brings all bytes again from this step on, those that it took in between too.
    Heals(u64),
    /// Both ends read an error at the cut.
    Reset,
}

/// What the first write on a dialled connection does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum First {
    Whole,
    Blocks,
    TakesFive,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    old: Old,
    dials: [Dial; 2],
    first: First,
    /// Steps from each host's dial to its connection. The host that accepts has it one step later.
    connect: [u64; 2],
    /// This host is down from the cut until this step and forgets all.
    crash: Option<(usize, u64)>,
}

/// Both hosts stay up behind a dead connection. Host 1 dials at 1,401 and host 0 at most 99 steps
/// later, so with 150 steps to a connection each dials ahead of the other's first frame.
const BOTH: Case = Case {
    old: Old::Silent,
    dials: [Dial::Works; 2],
    first: First::Whole,
    connect: [150; 2],
    crash: None,
};

#[derive(Default)]
struct Wire {
    toward: [VecDeque<(u64, u8)>; 2],
    held: Vec<(usize, u8)>,
    closed: [Option<u64>; 2],
    silent: bool,
    lost_to: Option<usize>,
    /// The bytes toward each end that still find room, where that is bounded.
    room: [Option<usize>; 2],
    /// The most unread bytes toward each end that find room, where that is bounded.
    window: Option<usize>,
    /// Steps more that bytes toward each end take.
    slow: [u64; 2],
    reset: bool,
    /// Steps that bytes and an end take beyond the first.
    lag: u64,
    written: [usize; 2],
}

impl Wire {
    /// The other end is closed, and this one has read all that came ahead of that.
    fn ended(&self, me: usize, now: u64) -> bool {
        self.toward[me].is_empty()
            && !self.silent
            && self.closed[1 - me].is_some_and(|at| at + self.lag < now)
    }

    fn readable(&self, me: usize, now: u64) -> bool {
        self.closed[me].is_none()
            && (self.reset
                || self.ended(me, now)
                || self.toward[me].front().is_some_and(|(at, _)| *at <= now))
    }
}

struct Side {
    wire: Rc<RefCell<Wire>>,
    me: usize,
    clock: Rc<Cell<u64>>,
    first: First,
}

impl Read for Side {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let (now, mut wire) = (self.clock.get(), self.wire.borrow_mut());
        if wire.reset {
            return Err(ErrorKind::ConnectionReset.into());
        }
        let inbox = &mut wire.toward[self.me];
        let ready = inbox.iter().take_while(|(at, _)| *at <= now).count();
        let n = ready.min(out.len());
        for (to, (_, byte)) in out.iter_mut().zip(inbox.drain(..n)) {
            *to = byte;
        }
        if n == 0 && !wire.ended(self.me, now) {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(n)
    }
}

impl Write for Side {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let (now, mut wire) = (self.clock.get(), self.wire.borrow_mut());
        if wire.reset {
            return Err(ErrorKind::ConnectionReset.into());
        }
        let n = match std::mem::replace(&mut self.first, First::Whole) {
            First::Whole => bytes.len(),
            First::Blocks => return Err(ErrorKind::WouldBlock.into()),
            First::TakesFive => 5,
        };
        let (to, at) = (1 - self.me, now + 1 + wire.lag + wire.slow[1 - self.me]);
        let n = n.min(wire.room[to].unwrap_or(n));
        if n == 0 {
            return Err(ErrorKind::WouldBlock.into());
        }
        wire.room[to] = wire.room[to].map(|room| room - n);
        wire.written[self.me] += n;
        if wire.silent {
            wire.held.extend(bytes[..n].iter().map(|byte| (to, *byte)));
        } else if wire.lost_to != Some(to) {
            wire.toward[to].extend(bytes[..n].iter().map(|byte| (at, *byte)));
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Side {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        self.wire.borrow_mut().closed[self.me] = Some(self.clock.get());
    }
}

fn host(me: usize, run: u64, bound: u32) -> Caller<Side> {
    host_of(me, run, bound, 8)
}

fn host_of(me: usize, run: u64, bound: u32, max_body: u32) -> Caller<Side> {
    let link = Link::open(
        Lineage([7; 16]),
        Seat(me as u8),
        run,
        &[Seat(1 - me as u8)],
        Limits {
            max_body,
            queued: 2,
            frames_per_turn: 2,
            owed_ms: bound.try_into().unwrap(),
        },
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    Caller::new(link)
}

fn wire(clock: &Rc<Cell<u64>>, silent: bool) -> [Side; 2] {
    let wire = Rc::new(RefCell::new(Wire {
        silent,
        ..Wire::default()
    }));
    [0, 1].map(|me| Side {
        wire: wire.clone(),
        me,
        clock: clock.clone(),
        first: First::Whole,
    })
}

fn step_turn(
    link: &mut Caller<Side>,
    base: Instant,
    clock: &Cell<u64>,
    step: u64,
    us_per_step: u64,
    hear: impl FnMut(Event<'_>),
) -> Turn {
    clock.set(step);
    let now = base + Duration::from_micros(step * us_per_step);
    link.turn(now + Duration::from_millis(1), || now, hear)
}

/// Start the fault schedules with both ends of the original stream already proved.
fn warm<S: Stream>(links: &mut [Caller<S>; 2], clock: &Cell<u64>, at: Instant) {
    for step in 0..3 {
        clock.set(step);
        let now = at + Duration::from_millis(step);
        for link in &mut *links {
            link.turn(now + Duration::from_millis(1), || now, |_| {});
        }
    }
    clock.set(0);
}

#[test]
fn an_acceptor_asks_without_hearing_a_beat() {
    let (clock, base) = (Rc::new(Cell::new(0)), Instant::now());
    let mut links = [host(0, 7, 100), host(1, 8, 100)];
    for link in &mut links {
        step_turn(link, base, &clock, 0, 1_000, |_| {});
    }
    let [dial, accept] = wire(&clock, false);
    let path = dial.wire.clone();
    path.borrow_mut().lag = 14; // A round trip fits both clocks; three legs do not.
    links[0].dialled(Seat(1), dial, b"beat", base).unwrap();
    step_turn(&mut links[0], base, &clock, 0, 1_000, |_| {});
    links[1]
        .attach(Seat(0), accept, base + Duration::from_micros(2_500))
        .unwrap();
    let mut heard = [Vec::new(), Vec::new()];
    let mut early = 0;
    for step in 1..=49 {
        for (me, link) in links.iter_mut().enumerate() {
            if step == 34 {
                assert!(
                    link.queue(Seat(1 - me as u8), &[b'l' + me as u8]).is_ok(),
                    "a sole good stream proves both ways before the faster trial expires"
                );
            }
            step_turn(link, base, &clock, step, [1_000, 2_500][me], |e| {
                if let Event::Packet(p) = e {
                    heard[me].push((step, p.body.to_vec()));
                }
            });
        }
        if step == 2 {
            early = path.borrow().written[1];
        }
    }
    assert_eq!(
        early, 47,
        "the acceptor sends its ask before any beat can arrive"
    );
    assert_eq!(
        heard,
        [
            vec![(49, b"m".to_vec())],
            vec![(15, b"beat".to_vec()), (49, b"l".to_vec())]
        ]
    );
}

#[test]
fn an_answer_gets_no_answer() {
    let (clock, base) = (Rc::new(Cell::new(0)), Instant::now());
    let (mut low, mut high) = (host(0, 7, 100), host(1, 8, 100));
    step_turn(&mut low, base, &clock, 0, 1_000, |_| {});
    step_turn(&mut high, base, &clock, 0, 1_000, |_| {});
    // An earlier accept takes a number, so that the asks of the two hosts differ.
    let [_, earlier] = wire(&clock, false);
    high.attach(Seat(0), earlier, base).unwrap();
    let [dial, accept] = wire(&clock, false);
    let path = dial.wire.clone();
    low.dialled(Seat(1), dial, b"x", base).unwrap();
    high.attach(Seat(0), accept, base).unwrap();
    for step in 0..12 {
        step_turn(&mut low, base, &clock, step, 1_000, |_| {});
        step_turn(&mut high, base, &clock, step, 1_000, |_| {});
    }
    assert_eq!(
        path.borrow().written,
        [48 + 47, 47 + 47],
        "each end sends its ask and one terminal answer; an answer must not ask again"
    );
}

/// A frame at the host that read it. The body of each frame is the step at which it was made.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heard {
    made: u64,
    at: u64,
    id: FrameId,
}

#[derive(Default)]
struct Shown {
    heard: [Vec<Heard>; 2],
    unsent: [Vec<FrameId>; 2],
    /// Frames that did not pass a host's checks. No byte here is damaged on its way.
    rejected: usize,
    /// Active paths that ended, but for one that a proven path replaced.
    ended: [u64; 2],
    dials: [u64; 2],
    /// The step at which the last dial that connected stood at both hosts.
    stands: u64,
    /// The seats that dialled the connections with both ends open at the last step.
    open: Vec<usize>,
}

fn play(case: Case, distance: u64, offers_first: bool) -> Shown {
    let clock = Rc::new(Cell::new(0));
    let boot = Instant::now();
    let began = boot + Duration::from_millis(3);
    let mut shown = Shown::default();
    let open = |me: usize, run| {
        let link = Link::open(
            Lineage([7; 16]),
            Seat(me as u8),
            run,
            &[Seat(1 - me as u8)],
            Limits {
                max_body: 8,
                queued: 8,
                // More than the 10 frames that the first connection holds at most.
                frames_per_turn: 16,
                owed_ms: NonZeroU32::new(OWED as u32).unwrap(),
            },
            &mut EngineBudget::unlimited(),
        )
        .unwrap();
        Caller::new(link)
    };
    let pair = |first| {
        let wire = Rc::new(RefCell::new(Wire::default()));
        [0, 1].map(|me| Side {
            wire: wire.clone(),
            me,
            clock: clock.clone(),
            first,
        })
    };
    let mut links = [open(0, 1), open(1, 1)];
    let ends = pair(First::Whole);
    let old = ends[0].wire.clone();
    for (link, side) in links.iter_mut().zip(ends) {
        link.attach(Seat(1 - side.me as u8), side, boot).unwrap();
    }
    warm(&mut links, &clock, boot);
    let mut offers: Vec<(u64, usize, bool, Side)> = Vec::new();
    let mut wires: Vec<(usize, Rc<RefCell<Wire>>)> = Vec::new();
    let mut again: [Vec<Vec<u8>>; 2] = Default::default();
    for step in 0..LAST {
        clock.set(step);
        if step == CUT {
            old.borrow_mut().silent = true;
            old.borrow_mut().reset = case.old == Old::Reset;
            if let Some((gone, _)) = case.crash {
                links[gone] = open(gone, 2);
            }
        }
        if case.old == Old::Heals(step) {
            let stalled = wires
                .iter()
                .filter(|(me, _)| case.dials[*me] == Dial::Stalls);
            for wire in stalled.map(|(_, wire)| wire).chain([&old]) {
                let mut wire = wire.borrow_mut();
                wire.silent = false;
                for (to, byte) in std::mem::take(&mut wire.held) {
                    wire.toward[to].push_back((step + 1, byte));
                }
            }
        }
        for me in 0..2 {
            let peer = Seat(1 - me as u8);
            let due = offers
                .extract_if(.., |(at, to, ..)| *at <= step && *to == me)
                .collect::<Vec<_>>();
            if step >= CUT
                && case
                    .crash
                    .is_some_and(|(gone, back)| gone == me && step < back)
            {
                continue;
            }
            let link = &mut links[me];
            let take = |link: &mut Caller<Side>, due: Vec<(u64, usize, bool, Side)>| {
                let at = began + Duration::from_millis(step);
                for (_, _, mine, side) in due {
                    if mine {
                        // A refusal closes the connection, and its dialler asks again.
                        let _ = link.dialled(peer, side, &step.to_le_bytes(), at);
                    } else {
                        link.attach(peer, side, at).unwrap();
                    }
                }
            };
            let mut due = Some(due);
            if offers_first {
                take(link, due.take().unwrap());
            }
            if step % SLOT == [0, distance][me] {
                // A refusal without a path is the caller's to see; the next slot has a new frame.
                let _ = link.queue(peer, &step.to_le_bytes());
            }
            again[me].retain(|body| link.queue(peer, body).is_err());
            let turn = link.turn(
                began + Duration::from_secs(1 << 20),
                || began + Duration::from_millis(step),
                |event| match event {
                    Event::Packet(p) => shown.heard[me].push(Heard {
                        made: u64::from_le_bytes(p.body.try_into().unwrap()),
                        at: step,
                        id: p.id,
                    }),
                    Event::NotSent(ticket, _, body) => {
                        shown.unsent[me].push(ticket.id);
                        again[me].push(body.to_vec());
                    }
                    Event::SendsEnd(_, fault) if !matches!(fault, Fault::Superseded) => {
                        shown.ended[me] += 1;
                    }
                    Event::Rejected(..) => shown.rejected += 1,
                    _ => {}
                },
            );
            take(link, due.unwrap_or_default());
            if !turn.dial.contains(peer) {
                continue;
            }
            shown.dials[me] += 1;
            if case.dials[me] == Dial::Refused
                || case.dials[me] == Dial::Stalls && shown.dials[me] > 1
            {
                continue;
            }
            let mut sides = pair(case.first);
            sides[0].wire.borrow_mut().silent = case.dials[me] != Dial::Works;
            wires.push((me, sides[0].wire.clone()));
            sides.rotate_left(me);
            let [mine, theirs] = sides;
            let stands = step + case.connect[me];
            offers.push((stands, me, true, mine));
            offers.push((stands + 1, 1 - me, false, theirs));
            shown.stands = shown.stands.max(stands + 1);
        }
    }
    wires.retain(|(_, wire)| wire.borrow().closed == [None; 2]);
    shown.open = wires.into_iter().map(|(me, _)| me).collect();
    shown
}

/// Whether each host has a frame by `by` that the other made at or behind `from`.
fn met(shown: &Shown, from: u64, by: u64) -> bool {
    let next = |heard: &Vec<Heard>| heard.iter().any(|f| f.made >= from && f.at <= by);
    shown.heard.iter().all(next)
}

/// Whether each frame that a host made in its slots from `from` on is there one step later.
fn steady(shown: &Shown, distance: u64, from: u64) -> bool {
    [distance, 0]
        .iter()
        .zip(&shown.heard)
        .all(|(phase, heard)| {
            (from..LAST - 1)
                .filter(|step| step % SLOT == *phase)
                .all(|made| heard.iter().any(|f| f.made == made && f.at == made + 1))
        })
}

/// Whether each frame came whole and once, and none that its sender had back as not sent.
fn told_truly(shown: &Shown) -> bool {
    shown.rejected == 0
        && (0..2).all(|me| {
            let heard = &shown.heard[me];
            let once = |f: &&Heard| heard.iter().filter(|other| other.id == f.id).count() == 1;
            let kept = |f: &&Heard| !shown.unsent[1 - me].contains(&f.id);
            heard.iter().all(|f| once(&f) && kept(&f))
        })
}

/// Plays `case` over all distances in both orders and counts the wrong ends.
fn sweep(says: &str, cases: &[Case], right: impl Fn(&Case, &Shown, u64) -> bool) {
    let mut wrong = Vec::new();
    for case in cases {
        for offers_first in [true, false] {
            for distance in 0..SLOT {
                let shown = play(*case, distance, offers_first);
                if !(right(case, &shown, distance) && told_truly(&shown)) {
                    wrong.push((*case, offers_first, distance, shown.dials));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{says}: {} wrong, the first {:?}",
        wrong.len(),
        wrong[0]
    );
}

/// Each host dialled once, both have the other's next frame within a slot of the later dial,
/// every frame from the slot behind that arrives, and the lower seat's dial is the one that stays.
fn agreed(_: &Case, shown: &Shown, distance: u64) -> bool {
    shown.dials == [1, 1]
        && met(shown, CUT, shown.stands + SLOT)
        && steady(shown, distance, shown.stands + SLOT + 2)
        && shown.open == [0]
}

#[test]
fn crossed_dials_leave_the_dial_of_the_lower_seat() {
    // With 50 steps more one host's dial comes up while the other's is under way.
    let mut cases = Vec::new();
    for old in [Old::Silent, Old::Reset] {
        for connect in [[150, 150], [200, 150], [150, 300]] {
            cases.push(Case {
                old,
                connect,
                ..BOTH
            });
        }
    }
    sweep(
        "both hosts are up and dial: each has the other's next frame within a slot",
        &cases,
        agreed,
    );
}

#[test]
fn a_beat_that_found_no_room_goes_on_from_there() {
    sweep(
        "the first write on a candidate finds no room or takes 5 bytes: the beat goes on from there",
        &[First::Blocks, First::TakesFive].map(|first| Case { first, ..BOTH }),
        agreed,
    );
}

/// The old connection's last frames ahead of the cut are those of the slots before 1,000.
#[test]
fn an_old_path_that_works_again_keeps_the_route() {
    let case = |dial, connect, heals| Case {
        old: Old::Heals(heals),
        dials: [dial; 2],
        connect: [connect; 2],
        ..BOTH
    };
    // The stalled connections stand by 1,503, so both hosts have given them up by 2,004.
    let cases = [
        case(Dial::Refused, 150, CUT + 2 * OWED),
        case(Dial::Swallows, 150, CUT + 2 * OWED),
        case(Dial::Stalls, 2, CUT + 2 * OWED + 10),
    ];
    sweep(
        "no dial brings a frame and the old connection works again: the next frame arrives on it",
        &cases,
        |case, shown, distance| {
            let Old::Heals(heals) = case.old else {
                return false;
            };
            shown.dials.iter().all(|dials| (1..=3).contains(dials))
                && shown.ended == [0, 0]
                && shown.unsent.iter().all(Vec::is_empty)
                && steady(shown, distance, heals)
        },
    );
}

/// Host 0 dials the life 91 of host 1, which answers and ends. The answer comes late: the next
/// life has the route by then. The name of that life may be the smaller or the greater.
#[test]
fn an_ended_life_does_not_take_the_route_back() {
    for name in [4, 120] {
        returned_during_trial(name, true);
    }
}

fn record(
    link: &mut Caller<Side>,
    base: Instant,
    clock: &Cell<u64>,
    step: u64,
    seen: &mut Vec<(u64, u8)>,
) -> Turn {
    step_turn(link, base, clock, step, 1_000, |event| {
        if let Event::Packet(p) = event {
            seen.push((p.id.run, p.body.first().copied().unwrap_or(0)));
        }
    })
}

fn returned_during_trial(name: u64, release_old_reply: bool) {
    let (clock, base) = (Rc::new(Cell::new(0)), Instant::now());
    let at = |step| base + Duration::from_millis(step);
    let (mut low, mut old) = (host(0, 7, 50), host(1, 91, 50));
    assert!(
        record(&mut low, base, &clock, 0, &mut vec![])
            .dial
            .contains(Seat(1))
    );
    let [mine, theirs] = wire(&clock, false);
    let first = mine.wire.clone();
    low.dialled(Seat(1), mine, b"x", at(1)).unwrap();
    old.attach(Seat(0), theirs, at(1)).unwrap();
    step_turn(&mut low, base, &clock, 1, 1_000, |_| {});
    step_turn(&mut old, base, &clock, 1, 1_000, |_| {});
    step_turn(&mut old, base, &clock, 2, 1_000, |_| {});
    assert_eq!(
        first.borrow().written[1],
        94,
        "the old life sent its ask and a whole matching answer"
    );
    for (delivery, _) in &mut first.borrow_mut().toward[0] {
        *delivery = 12;
    }
    drop(old);
    let (mut high, mut at_low, mut at_high) = (host(1, name, 50), vec![], vec![]);
    assert!(
        record(&mut high, base, &clock, 3, &mut at_high)
            .dial
            .contains(Seat(0))
    );
    let [theirs, mine] = wire(&clock, false);
    high.dialled(Seat(0), mine, b"n", at(3)).unwrap();
    low.attach(Seat(1), theirs, at(3)).unwrap();
    for step in 3..=6 {
        record(&mut high, base, &clock, step, &mut at_high);
        record(&mut low, base, &clock, step, &mut at_low);
    }
    low.queue(Seat(1), b"a").unwrap();
    record(&mut low, base, &clock, 6, &mut at_low);
    record(&mut high, base, &clock, 7, &mut at_high);
    assert_eq!(
        at_high,
        [(7, b'a')],
        "the returned host gets the next frame, whatever its name"
    );
    if release_old_reply {
        record(&mut low, base, &clock, 12, &mut at_low);
        low.send_now(Seat(1), b"", |_| {}).unwrap();
        record(&mut high, base, &clock, 13, &mut at_high);
        assert_eq!(
            (at_low, at_high),
            (vec![(name, b'n')], vec![(7, b'a'), (7, 0)]),
            "the older ask does not move the route to the ended life"
        );
        assert_eq!(
            first.borrow().written[0],
            48 + 47,
            "the ended life is asked again, not sent member data"
        );
    }
}

/// The lower seat's dial passes the handshake and then carries bytes one way alone, each time
/// anew, toward either end; the higher seat's dial carries both ways. Neither end takes the
/// one-way dial, and the frames of the slots pass on the other.
#[test]
fn one_good_direction_of_dial_is_enough() {
    for lost_to in [None, Some(0), Some(1)] {
        let (clock, base) = (Rc::new(Cell::new(0)), Instant::now());
        let mut links = [host(0, 7, 105), host(1, 8, 105)];
        let mut offers: Vec<(u64, usize, bool, Side)> = vec![];
        let mut next_slot = [0; 2];
        let mut retry: [VecDeque<Vec<u8>>; 2] = Default::default();
        let mut ordinary = [0; 2];
        for t in 0..2_020 {
            clock.set(t);
            for me in 0..2 {
                let peer = Seat(1 - me as u8);
                let us = t * [1_050, 1_000][me];
                let at = |us| base + Duration::from_micros(us);
                for (_, _, mine, end) in
                    offers.extract_if(.., |(due, to, ..)| *due == t && *to == me)
                {
                    if mine {
                        links[me].dialled(peer, end, b"b", at(us)).unwrap();
                    } else {
                        links[me].attach(peer, end, at(us)).unwrap();
                    }
                }
                let mut ask = false;
                let mut drain = |link: &mut Caller<Side>, cutoff, retry: &mut VecDeque<Vec<u8>>| loop {
                    let turn = link.turn(
                        at(cutoff),
                        || at(us),
                        |e| match e {
                            Event::Packet(p) if p.body == b"d" => ordinary[me] += 1,
                            Event::NotSent(_, _, body) => retry.push_back(body.to_vec()),
                            _ => (),
                        },
                    );
                    ask |= turn.dial.contains(peer);
                    if turn.due.is_empty() {
                        break;
                    }
                };
                if us >= next_slot[me] {
                    drain(&mut links[me], next_slot[me], &mut retry[me]);
                    next_slot[me] += 96_000;
                    let _ = links[me].queue(peer, b"d");
                }
                while retry[me]
                    .front()
                    .is_some_and(|b| links[me].queue(peer, b).is_ok())
                {
                    retry[me].pop_front();
                }
                drain(&mut links[me], next_slot[me], &mut retry[me]);
                if ask {
                    let mut ends = wire(&clock, false);
                    if me == 0 {
                        ends[0].wire.borrow_mut().lost_to = lost_to;
                    }
                    ends.rotate_left(me);
                    let [mine, theirs] = ends;
                    let up = t + [1, 4][me];
                    offers.push((up, me, true, mine));
                    offers.push((up + 1, 1 - me, false, theirs));
                }
            }
        }
        // 2,020 steps hold 21 slots of 96 ms; the first proof and the last slot may each cost one.
        assert!(
            ordinary.iter().all(|n| *n >= 19),
            "one dial that carries both ways is enough for the frames of both hosts: {ordinary:?} with the other dial's bytes lost toward {lost_to:?}"
        );
    }
}

/// The lower seat's bytes on its dial come behind its own deadline: it gives the dial up at
/// step 100, and the higher seat reads the beat and the answer to its own ask at 102 and 103,
/// inside its trial. The higher seat's dial has carried both ways since step 3 and stays.
#[test]
fn a_trial_closed_by_its_dialler_cannot_retake_a_working_route() {
    let (clock, base) = (Rc::new(Cell::new(0)), Instant::now());
    let (mut l, mut h) = (host(0, 7, 105), host(1, 8, 105));
    let (mut at_l, mut at_h) = (vec![], vec![]);
    assert!(
        record(&mut l, base, &clock, 0, &mut at_l)
            .dial
            .contains(Seat(1))
    );
    assert!(
        record(&mut h, base, &clock, 0, &mut at_h)
            .dial
            .contains(Seat(0))
    );
    let [lx, hx] = wire(&clock, false);
    let [ly, hy] = wire(&clock, false);
    let (x, y) = (lx.wire.clone(), ly.wire.clone());
    x.borrow_mut().slow[1] = 100;
    l.dialled(Seat(1), lx, b"x", base).unwrap();
    h.attach(Seat(0), hx, base).unwrap();
    h.dialled(Seat(0), hy, b"y", base).unwrap();
    l.attach(Seat(1), ly, base).unwrap();
    for t in 1..=103 {
        if t == 4 {
            l.queue(Seat(1), b"a").unwrap();
        }
        step_turn(&mut l, base, &clock, t, 1_050, |e| {
            if let Event::Packet(p) = e {
                at_l.push((p.id.run, p.body[0]));
            }
        });
        record(&mut h, base, &clock, t, &mut at_h);
    }
    assert_eq!(
        x.borrow().closed[0],
        Some(100),
        "the lower seat gave its dial up at its bound"
    );
    let marker = h.send_now(Seat(0), b"", |_| {}).unwrap();
    let mut got_marker = false;
    step_turn(&mut l, base, &clock, 104, 1_050, |e| {
        if let Event::Packet(p) = e {
            got_marker |= p.id == marker.id;
        }
    });
    assert_eq!(
        (at_l, at_h, got_marker, y.borrow().closed),
        (vec![(8, b'y')], vec![(7, b'a'), (7, b'x')], true, [None; 2]),
        "the late beat is handed on once, and the next frame stays on the dial that both hold"
    );
}

/// The families of the frames that went toward end `to` of a connection that carried headers
/// alone.
fn families(wire: &Rc<RefCell<Wire>>, to: usize) -> Vec<String> {
    let bytes: Vec<u8> = wire.borrow().toward[to]
        .iter()
        .map(|(_, byte)| *byte)
        .collect();
    bytes
        .chunks(HEADER)
        .map(|frame| String::from_utf8_lossy(&frame[4..8]).into_owned())
        .collect()
}

/// Life 91 of the higher seat dials, writes its beat and ends; its handshake completes at the
/// lower seat behind that of life 4. The order of the accepts tells nothing. The ended life
/// answers no ask, so the route and the next frame stay with life 4.
#[test]
fn local_accept_order_is_not_remote_life_order() {
    let (clock, base) = (Rc::new(Cell::new(0)), Instant::now());
    let at = |step| base + Duration::from_millis(step);
    let (mut l, mut old) = (host(0, 7, 105), host(1, 91, 105));
    let (mut at_l, mut at_h) = (vec![], vec![]);
    record(&mut l, base, &clock, 0, &mut at_l);
    assert!(
        record(&mut old, base, &clock, 0, &mut at_h)
            .dial
            .contains(Seat(0))
    );
    let [pending, dial] = wire(&clock, false);
    let ended = pending.wire.clone();
    old.dialled(Seat(0), dial, b"o", at(0)).unwrap();
    record(&mut old, base, &clock, 1, &mut at_h);
    drop(old);
    for (arrival, _) in &mut ended.borrow_mut().toward[0] {
        *arrival = 6;
    }
    let mut new = host(1, 4, 105);
    assert!(
        record(&mut new, base, &clock, 2, &mut at_h)
            .dial
            .contains(Seat(0))
    );
    let [first, dial] = wire(&clock, false);
    new.dialled(Seat(0), dial, b"n", at(2)).unwrap();
    l.attach(Seat(1), first, at(2)).unwrap();
    for step in 2..=4 {
        record(&mut new, base, &clock, step, &mut at_h);
        record(&mut l, base, &clock, step, &mut at_l);
    }
    l.queue(Seat(1), b"a").unwrap();
    record(&mut l, base, &clock, 5, &mut at_l);
    record(&mut new, base, &clock, 6, &mut at_h);
    assert_eq!(at_h, [(7, b'a')]);
    l.attach(Seat(1), pending, at(6)).unwrap();
    record(&mut l, base, &clock, 6, &mut at_l);
    record(&mut l, base, &clock, 7, &mut at_l);
    let marker = l.send_now(Seat(1), b"", |_| {}).is_ok();
    record(&mut new, base, &clock, 8, &mut at_h);
    assert_eq!(
        (at_l, at_h, marker, families(&ended, 1)),
        (
            vec![(4, b'n'), (91, b'o')],
            vec![(7, b'a'), (7, 0)],
            true,
            vec!["KSLQ".to_string()]
        ),
        "the ended life gets one ask and no frame of the caller"
    );
}

#[test]
fn both_hosts_take_the_one_dial_that_works() {
    let mut cases = Vec::new();
    for dead in [Dial::Refused, Dial::Swallows] {
        // With 250 steps host 1's dial comes up while host 0's is on trial.
        for connect in [[2; 2], [150; 2], [150, 250]] {
            for dials in [[Dial::Works, dead], [dead, Dial::Works]] {
                cases.push(Case {
                    dials,
                    connect,
                    ..BOTH
                });
            }
        }
    }
    sweep(
        "one host's dials work and the other's do not: both take the one that works",
        &cases,
        |case, shown, distance| {
            // The later dial starts by 1,500. The lower seat waits for an answer on its own first.
            let trial = if case.dials[0] == Dial::Swallows {
                OWED
            } else {
                0
            };
            let stands = CUT + OWED + case.connect[0].max(case.connect[1]) + 1 + trial;
            met(shown, CUT, stands + SLOT) && steady(shown, distance, stands + SLOT + 2)
        },
    );
}

#[test]
fn a_host_that_is_back_is_heard_on_its_new_connection() {
    let back = |gone, step| Case {
        crash: Some((gone, step)),
        connect: [2; 2],
        ..BOTH
    };
    // Host 1 comes back at 1,700 while host 0's own dial to the ended run is on trial: it stands
    // by 1,550 at the latest, and its trial lasts until 1,951 at the earliest.
    let on_trial = Case {
        dials: [Dial::Swallows, Dial::Works],
        connect: [50, 2],
        ..back(1, 1_700)
    };
    sweep(
        "a host is back on a new connection: the next frame of each goes there",
        &[back(0, 1_200), back(1, 1_200), on_trial],
        |case, shown, distance| {
            // A handoff behind a turn costs one wake; the asks and replies cost two legs.
            let proved_by = shown.stands + 3;
            shown.dials[case.crash.unwrap().0] == 1
                && met(shown, CUT, proved_by + SLOT)
                && steady(shown, distance, proved_by + SLOT + 1)
        },
    );
}

/// How many plays each setting of the search gets, and the places that the callers have for each
/// turn there.
const DRAWS: [usize; 6] = [usize::MAX, usize::MAX, usize::MAX, usize::MAX, 1, 2];
const RATES: [u64; 4] = [1_000, 1_500, 2_000, 2_500];

/// One play of the search. `rate` gives the local microseconds per real millisecond.
#[derive(Clone, Debug)]
struct Plan {
    seed: u64,
    rate: [u64; 2],
    slot: u64,
    bound: u64,
    /// What each host's dials do from `opens` on. Before it none works.
    dials: [Dial; 2],
    opens: u64,
    connect: [u64; 2],
    /// Both hosts begin on a connection that is dead from step 1 on: silent or reset.
    old: Option<Old>,
    crash: Option<Crash>,
    /// The host wakes in each step. Otherwise its slots, new connections and input wake it.
    polls: [bool; 2],
    offers_first: bool,
    /// Steps that each host's connections add to the one that bytes take.
    lag: [u64; 2],
    /// Where each host's first slot begins, in microseconds of its clock.
    phase: [u64; 2],
    origin: [u64; 2],
    places: usize,
}

#[derive(Clone, Copy, Debug)]
struct Crash {
    host: usize,
    at: u64,
    back: u64,
    /// The peer reads the end of the ended life's connections. Otherwise they fall silent.
    told: bool,
    /// What the ended life had under way comes this much later.
    late: u64,
    /// Accepts of the ended dialler may be handed over only after its next life returns.
    late_accept: bool,
}

pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn roll(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

/// One set of draws for each combination of clocks, slots, bounds, dial faults and crashes.
fn plans() -> impl Iterator<Item = Plan> {
    use Dial::{GivenUp, OneWay, Refused, Swallows, Works};
    let modes = [
        [Works, Works],
        [Works, Refused],
        [Works, Swallows],
        [Refused, Works],
        [Swallows, Works],
        [Works, OneWay(0)],
        [Works, OneWay(1)],
        [OneWay(0), Works],
        [OneWay(1), Works],
        [GivenUp, Works],
        [Works, GivenUp],
    ];
    let settings = 4 * 4 * 3 * 3 * modes.len() as u64 * 3;
    (0..settings * DRAWS.len() as u64).map(move |seed| {
        let mut left = seed % settings;
        let mut pick = |n: u64| {
            let at = left % n;
            left /= n;
            at as usize
        };
        let rate = [RATES[pick(4)], RATES[pick(4)]];
        let (slot, bound) = ([50, 80, 100][pick(3)], [100, 115, 500][pick(3)]);
        let dials = modes[pick(modes.len() as u64)];
        let crash = pick(3);
        let mut dice = Dice((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let opens = dice.roll(2 * bound);
        let at = 1 + dice.roll(opens + 3 * bound);
        let down = [5, 2 * bound][dice.roll(2) as usize];
        let most = [1, 5, 15][dice.roll(3) as usize];
        let lag = [dice.roll(most), dice.roll(most)];
        // The bound of each clock covers the peer's slot and a round trip. Below that each bound
        // costs a dial, and a frame that a slower connection still carries at the move is lost.
        let trip = 2 * (lag[0].max(lag[1]) + 1) + 2;
        let covers = |me: usize| bound * 1_000 / rate[me] > slot * 1_000 / rate[1 - me] + trip;
        Plan {
            seed,
            rate,
            slot,
            bound,
            dials,
            opens,
            connect: [dice.roll(31), dice.roll(31)],
            old: [None, Some(Old::Silent), Some(Old::Reset)][dice.roll(3) as usize],
            crash: (crash != 0).then(|| Crash {
                host: crash - 1,
                at,
                back: at + 1 + dice.roll(down),
                told: dice.roll(2) == 0,
                late: dice.roll(31),
                late_accept: (seed / settings).is_multiple_of(2),
            }),
            polls: [dice.roll(2) == 0, dice.roll(2) == 0],
            offers_first: dice.roll(2) == 0,
            lag: if covers(0) && covers(1) { lag } else { [0; 2] },
            phase: [dice.roll(slot * 1_000), dice.roll(slot * 1_000)],
            origin: [0; 2],
            places: DRAWS[(seed / settings) as usize],
        }
    })
}

thread_local! {
    /// Allocations of the wires and the records of a play, which run inside a link's calls.
    static ASIDE: Cell<usize> = const { Cell::new(0) };
}

fn aside<T>(work: impl FnOnce() -> T) -> T {
    let before = allocations();
    let out = work();
    ASIDE.set(ASIDE.get() + allocations() - before);
    out
}

/// One end of a connection, with the life of the host at the other end.
struct End {
    side: Side,
    other: usize,
    /// The latest life proved by this host's route, indexed in crash order.
    proved: Rc<Cell<usize>>,
    /// A frame of the caller went to an older life than that.
    stray: Rc<Cell<bool>>,
}

impl Read for End {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        aside(|| self.side.read(out))
    }
}

impl Write for End {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        aside(|| {
            if bytes.get(4..8) == Some(b"KSLK") && self.other < self.proved.get() {
                self.stray.set(true);
            }
            self.side.write(bytes)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for End {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Traffic {
    tickets: BTreeMap<(u64, u64), Booked>,
    again: VecDeque<[u8; 5]>,
}

struct Booked {
    body: Vec<u8>,
    sent: Option<bool>,
    received: bool,
}

impl Traffic {
    fn admit(&mut self, t: Ticket, body: &[u8]) {
        let issued = self.tickets.insert(
            (t.id.run, t.id.serial),
            Booked {
                body: body.to_vec(),
                sent: None,
                received: false,
            },
        );
        assert!(issued.is_none(), "two admissions reused a ticket: {t:?}");
    }

    fn terminal(&mut self, t: Ticket, unsent: Option<(usize, &[u8])>) -> Option<&'static str> {
        let Some(entry) = self.tickets.get_mut(&(t.id.run, t.id.serial)) else {
            return Some("a terminal event has no admitted ticket");
        };
        if entry.sent.replace(unsent.is_none()).is_some() {
            return Some("a ticket ends twice");
        }
        if let Some((prefix, body)) = unsent {
            if body != entry.body || prefix >= 47 + body.len() {
                return Some("NotSent changed the ticket's body or returned a whole take");
            }
            if let Ok(body) = <[u8; 5]>::try_from(body) {
                self.again.push_back(body);
            }
        }
        None
    }

    fn receive(&mut self, p: &Packet<'_>) -> Option<&'static str> {
        let Some(entry) = self.tickets.get_mut(&(p.id.run, p.id.serial)) else {
            return Some("a member frame has no admitted ticket");
        };
        if entry.sent != Some(true) || entry.received || p.body != entry.body {
            return Some("a member frame comes twice, with changed bytes, or without Sent");
        }
        entry.received = true;
        None
    }
}

#[derive(Default)]
struct Reach {
    wait: u64,
    one_way: usize,
    given_up: usize,
    late_accept: usize,
}

/// Each caller must receive ordinary data within three slower-clock bounds while a usable dial
/// is available. At the end, resetting the simulated streams settles the live callers' tickets.
fn search(plan: &Plan) -> Result<Reach, String> {
    let clock = Rc::new(Cell::new(0));
    let boot = Instant::now();
    let began = boot + Duration::from_millis(3);
    let mut dice = Dice(plan.seed + 77);
    let peer = |me: usize| Seat(1 - me as u8);
    // Each life has a name; the later one is not the greater.
    let name = |me: usize, life: usize| [[91, 4], [50, 7]][me][life];
    let open = |me: usize, life: usize| {
        let link = Link::open(
            Lineage([7; 16]),
            Seat(me as u8),
            name(me, life),
            &[peer(me)],
            Limits {
                max_body: 8,
                queued: 2,
                frames_per_turn: 2,
                owed_ms: NonZeroU32::new(plan.bound as u32).unwrap(),
            },
            &mut EngineBudget::unlimited(),
        )
        .unwrap();
        let mut caller = Caller::new(link);
        caller.places = plan.places;
        caller
    };
    let proved: [Rc<Cell<usize>>; 2] = Default::default();
    let stray = Rc::new(Cell::new(false));
    let traffic: [RefCell<Traffic>; 2] = Default::default();
    let mut reach = Reach::default();
    let mut life = [0, 0];
    let mut links = [open(0, 0), open(1, 0)];
    let mut wires: Vec<Rc<RefCell<Wire>>> = Vec::new();
    let pair = |wires: &mut Vec<Rc<RefCell<Wire>>>, life: [usize; 2], silent, lag| {
        let wire = Rc::new(RefCell::new(Wire {
            silent,
            lag,
            ..Wire::default()
        }));
        wires.push(wire.clone());
        [0, 1].map(|me| End {
            side: Side {
                wire: wire.clone(),
                me,
                clock: clock.clone(),
                first: First::Whole,
            },
            other: life[1 - me],
            proved: proved[me].clone(),
            stray: stray.clone(),
        })
    };
    if plan.old.is_some() {
        for end in pair(&mut wires, life, false, 0) {
            let me = end.side.me;
            links[me].attach(peer(me), end, boot).unwrap();
        }
        warm(&mut links, &clock, boot);
    }
    let mut links = links.map(Some);
    let local = |me: usize, step: u64| step * plan.rate[me];
    let mut next = plan.phase;
    let mut dials: Vec<(u64, usize, usize, Dial)> = Vec::new();
    let mut offers: Vec<(u64, usize, usize, bool, End)> = Vec::new();
    // Of the slower clock.
    let three = 3 * plan.bound * 1_000 / plan.rate[0].min(plan.rate[1]);
    let calm = plan.crash.map_or(0, |crash| crash.back).max(plan.opens);
    let (mut works, mut met, mut grown) = (None::<u64>, [None::<u64>; 2], 0);
    let mut latest = [0; 2];
    let mut finish = 0;
    for step in 0.. {
        clock.set(step);
        if step == 1 && plan.old.is_some() {
            let mut wire = wires[0].borrow_mut();
            wire.silent = true;
            wire.reset = plan.old == Some(Old::Reset);
        }
        if let Some(crash) = plan.crash.filter(|crash| crash.at == step) {
            links[crash.host] = None;
            traffic[crash.host].borrow_mut().again.clear();
            offers.retain(|(_, to, ..)| *to != crash.host);
            for wire in &wires {
                let mut wire = wire.borrow_mut();
                for (at, _) in &mut wire.toward[1 - crash.host] {
                    *at += crash.late;
                }
                match &mut wire.closed[crash.host] {
                    Some(at) if *at == step && crash.told => *at += crash.late,
                    Some(at) if *at == step => wire.closed[crash.host] = None,
                    _ => {}
                }
            }
            life[crash.host] = 1;
            works = None;
        }
        if let Some(crash) = plan.crash.filter(|crash| crash.back == step) {
            links[crash.host] = Some(open(crash.host, 1));
            proved[crash.host].set(0);
            next[crash.host] = local(crash.host, step) + plan.phase[crash.host];
        }
        for (_, me, of, dial) in dials.extract_if(.., |(at, ..)| *at == step) {
            if of != life[me] || links.iter().any(Option::is_none) {
                continue;
            }
            let mut ends = pair(&mut wires, life, dial == Dial::Swallows, plan.lag[me]);
            if let Dial::OneWay(to) = dial {
                ends[0].side.wire.borrow_mut().lost_to = Some(to);
            }
            if dial == Dial::GivenUp {
                let bound = ((plan.bound + plan.slot) * 1_000).div_ceil(plan.rate[me]);
                ends[0].side.wire.borrow_mut().slow[1 - me] = bound + 2;
                reach.given_up += 1;
            }
            ends.rotate_left(me);
            let [mine, theirs] = ends;
            offers.push((step, me, life[me], true, mine));
            let mut accept = step + 1;
            if let Some(crash) = plan
                .crash
                .filter(|c| c.host == me && step < c.at && c.late_accept)
            {
                accept = accept.max(crash.back + 4 + crash.late);
            }
            offers.push((accept, 1 - me, life[1 - me], false, theirs));
            if dial == Dial::Works && step >= calm {
                works.get_or_insert(step + 1);
            }
        }
        for me in 0..2 {
            let Some(link) = &mut links[me] else {
                continue;
            };
            let now = local(me, step);
            let instant = |us| began + Duration::from_micros(plan.origin[me] + us);
            let tick = now >= next[me];
            let new: Vec<_> = offers
                .extract_if(.., |(at, to, ..)| *at == step && *to == me)
                .collect();
            let input = wires.iter().any(|wire| wire.borrow().readable(me, step));
            if !(plan.polls[me] || tick || input || !new.is_empty()) {
                continue;
            }
            let (mut asks, mut wrong) = (false, None);
            let before = allocations() - ASIDE.get();
            let take = |link: &mut Caller<End>,
                        new: Vec<(u64, usize, usize, bool, End)>,
                        reach: &mut Reach| {
                for (_, _, of, mine, end) in new {
                    if mine && of == life[me] {
                        if let Ok(t) = link.dialled(peer(me), end, b"b", instant(now)) {
                            aside(|| traffic[me].borrow_mut().admit(t, b"b"));
                        }
                    } else if !mine {
                        reach.late_accept += usize::from(end.other != life[1 - me]);
                        reach.one_way += usize::from(end.side.wire.borrow().lost_to.is_some());
                        let _ = link.attach(peer(me), end, instant(now));
                    }
                }
            };
            let mut turns = 0;
            let mut service = |link: &mut Caller<End>, cutoff: u64| loop {
                turns += 1;
                assert!(turns < 99, "the turns of one wake have an end");
                let turn = link.turn(
                    instant(cutoff),
                    || instant(now),
                    |event| {
                        aside(|| {
                            let p = match event {
                                Event::Packet(p) => p,
                                Event::Promoted(_, run) => {
                                    let from = usize::from(run == name(1 - me, 1));
                                    if from < proved[me].get() {
                                        wrong = Some(
                                            "an ended life retakes the route behind a later one",
                                        );
                                    }
                                    proved[me].set(from.max(proved[me].get()));
                                    return;
                                }
                                Event::Sent(id) => {
                                    wrong = wrong.or(traffic[me].borrow_mut().terminal(id, None));
                                    return;
                                }
                                Event::NotSent(id, n, b) => {
                                    wrong = wrong
                                        .or(traffic[me].borrow_mut().terminal(id, Some((n, b))));
                                    return;
                                }
                                _ => return,
                            };
                            wrong = wrong.or(traffic[1 - me].borrow_mut().receive(&p));
                            let from = usize::from(p.id.run == name(1 - me, 1));
                            if p.body[0] != b'd' || from != life[1 - me] {
                                return;
                            }
                            let made = u32::from_le_bytes(p.body[1..5].try_into().unwrap());
                            if works.is_some_and(|works| u64::from(made) >= works) {
                                met[me].get_or_insert(step);
                                latest[me] = step;
                            }
                        })
                    },
                );
                asks |= turn.dial.contains(peer(me));
                // Keep every returned caller body, even across Full and Disconnected.
                let mut offered = false;
                let mut traffic = traffic[me].borrow_mut();
                while let Some(&body) = traffic.again.front() {
                    let Ok(id) = link.queue(peer(me), &body) else {
                        break;
                    };
                    aside(|| traffic.admit(id, &body));
                    traffic.again.pop_front();
                    offered = true;
                }
                if turn.due.is_empty() && !offered {
                    break;
                }
            };
            let mut new = Some(new);
            if plan.offers_first || !plan.polls[me] {
                take(link, new.take().unwrap(), &mut reach);
            }
            if tick {
                service(link, next[me]);
                next[me] += plan.slot * 1_000;
                let mut body = [b'd'; 5];
                body[1..].copy_from_slice(&(step as u32).to_le_bytes());
                // Without a route the caller has the refusal, and its next slot a new frame.
                if let Ok(t) = link.queue(peer(me), &body) {
                    aside(|| traffic[me].borrow_mut().admit(t, &body));
                }
            }
            service(link, next[me]);
            take(link, new.unwrap_or_default(), &mut reach);
            grown += allocations() - ASIDE.get() - before;
            if stray.get() {
                wrong = Some("a frame goes to an ended life behind a later one");
            }
            if let Some(wrong) = wrong {
                return Err(format!("step {step}, host {me}: {wrong}"));
            }
            if asks {
                let dial = if step < plan.opens && plan.dials[me] == Dial::Works {
                    [Dial::Refused, Dial::Swallows][dice.roll(2) as usize]
                } else {
                    plan.dials[me]
                };
                if dial != Dial::Refused {
                    dials.push((step + 1 + plan.connect[me], me, life[me], dial));
                }
            }
        }
        wires.retain(|wire| wire.borrow().closed.iter().any(Option::is_none));
        if grown != 0 {
            return Err(format!("step {step}: a turn allocates"));
        }
        let Some(works) = works else {
            if step > calm + three + 31 {
                return Err(format!("no dial works by step {step}"));
            }
            continue;
        };
        for (me, latest) in latest.iter().enumerate() {
            if step > works.max(*latest) + three {
                return Err(format!(
                    "a dial works from {works} on; by {step} host {me} is without the other's frames"
                ));
            }
        }
        if let [Some(a), Some(b)] = met
            && step > works + 2 * three
        {
            reach.wait = a.max(b) - works;
            finish = step;
            break;
        }
    }
    clock.set(finish + 1);
    for wire in &wires {
        wire.borrow_mut().reset = true;
    }
    for (me, link) in links.iter_mut().enumerate() {
        let now = began + Duration::from_micros(plan.origin[me] + local(me, finish + 1));
        let mut trouble = None;
        loop {
            let t = link.as_mut().unwrap().turn(
                now + Duration::from_millis(1),
                || now,
                |e| {
                    let mut traffic = traffic[me].borrow_mut();
                    trouble = trouble.or(match e {
                        Event::Sent(id) => traffic.terminal(id, None),
                        Event::NotSent(id, n, body) => traffic.terminal(id, Some((n, body))),
                        _ => None,
                    });
                },
            );
            if t.due.is_empty() {
                break;
            }
        }
        if let Some(why) = trouble {
            return Err(why.into());
        }
        for ((run, _), entry) in &traffic[me].borrow().tickets {
            if entry.sent.is_none() && *run == name(me, life[me]) {
                return Err(format!(
                    "host {me} still has a ticket without Sent or NotSent after reset"
                ));
            }
        }
    }
    Ok(reach)
}

/// Schedules in which a wrong rule comes to the same state again and again. In the first two the
/// lower seat's dials swallow, and it may not hold the other host's back until its own trial is
/// over: with equal clocks, where the lower seat wakes for its slots and its input alone, and
/// with a clock of the higher seat that is 2.5 times as fast. In the third the higher seat's
/// connection stands one step behind the lower seat's. It answers on that one while its own beat
/// is under way, and the lower seat may not follow the beat, which comes behind the answer.
#[test]
fn schedules_that_come_to_one_state_again_still_end() {
    let equal = Plan {
        seed: 0,
        rate: [1_000; 2],
        slot: 80,
        bound: 115,
        dials: [Dial::Swallows, Dial::Works],
        opens: 0,
        connect: [4, 8],
        old: None,
        crash: None,
        polls: [false, true],
        offers_first: true,
        lag: [0; 2],
        phase: [5_000; 2],
        origin: [0; 2],
        places: usize::MAX,
    };
    let unequal = Plan {
        rate: [1_000, 2_500],
        slot: 10,
        bound: 100,
        connect: [0, 23],
        // The lower seat is up from step 20 on.
        crash: Some(Crash {
            host: 0,
            at: 1,
            back: 20,
            told: true,
            late: 0,
            late_accept: false,
        }),
        polls: [true, true],
        phase: [0, 0],
        ..equal.clone()
    };
    let behind = Plan {
        dials: [Dial::Works; 2],
        connect: [4, 5],
        polls: [true, true],
        offers_first: false,
        ..equal.clone()
    };
    for plan in [equal, unequal, behind] {
        let wait = search(&plan).map(|reach| reach.wait);
        assert!(
            wait.as_ref().is_ok_and(|steps| *steps <= plan.slot + 3),
            "the first dial that works brings each host the other's next frame: {wait:?}, {plan:?}"
        );
    }
}

#[test]
fn drawn_faults_leave_a_working_dial_in_use_and_each_ticket_ended_once() {
    let mut wrong = Vec::new();
    let mut witnessed = Reach::default();
    for plan in plans() {
        match search(&plan) {
            Ok(reach) => {
                witnessed.one_way += reach.one_way;
                witnessed.given_up += reach.given_up;
                witnessed.late_accept += reach.late_accept;
            }
            Err(why) => wrong.push((why, plan)),
        }
    }
    assert!(
        wrong.is_empty(),
        "within three bounds of the first dial that works each host has the other's frame, no send \
         goes back to a superseded life, and each live ticket ends once: {} wrong, the first {:?}",
        wrong.len(),
        wrong[0]
    );
    assert!(witnessed.one_way != 0 && witnessed.given_up != 0 && witnessed.late_accept != 0);
}
