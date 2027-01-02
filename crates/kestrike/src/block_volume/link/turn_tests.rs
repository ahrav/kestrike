//! A link whose streams are scripts: what each read brings and each write takes stands in the case, and the bytes on the wire are held against the hand-made frames.

use super::frame_tests::{
    HEAD, LOCAL, ONE, OPAQUE, RUN, TWO, VOLUME, answer, beat, fixture, frame, question,
};
use super::*;
use crate::instrument::{allocations, unmeasured};
use std::cell::{Cell, RefCell};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::num::NonZeroU32;

mod receipt_tests;

const THREE: Seat = Seat(3);
const OWED_MS: NonZeroU32 = NonZeroU32::new(123).unwrap();

#[derive(Clone, Copy)]
enum In<'a> {
    Bytes(&'a [u8]),
    Cross(&'a [u8], &'a Cell<Instant>, Instant),
    Pending,
    Eof,
    Error(ErrorKind),
}

enum Prelude {
    None,
    AwaitAsk(Seat),
    Reply([u8; HEAD]),
}

struct Tape<'a> {
    prelude: Prelude,
    input: &'a [In<'a>],
    rest: &'a [u8],
    writes: &'a [io::Result<usize>],
    out: Option<&'a RefCell<Vec<u8>>>,
}

impl<'a> Tape<'a> {
    fn new(input: &'a [In<'a>]) -> Self {
        Self {
            prelude: Prelude::None,
            input,
            rest: &[],
            writes: &[],
            out: None,
        }
    }

    fn proving(mut self, seat: Seat) -> Self {
        self.prelude = Prelude::AwaitAsk(seat);
        self
    }

    fn writing(mut self, writes: &'a [io::Result<usize>], out: &'a RefCell<Vec<u8>>) -> Self {
        self.writes = writes;
        self.out = Some(out);
        self
    }
}

impl Read for Tape<'_> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        match &self.prelude {
            Prelude::None => (),
            Prelude::AwaitAsk(_) => return Err(ErrorKind::WouldBlock.into()),
            Prelude::Reply(bytes) => {
                dst[..HEAD].copy_from_slice(bytes);
                self.prelude = Prelude::None;
                return Ok(HEAD);
            }
        }
        if self.rest.is_empty() {
            let Some((&step, tail)) = self.input.split_first() else {
                return Err(io::ErrorKind::WouldBlock.into());
            };
            self.input = tail;
            self.rest = match step {
                In::Bytes(bytes) => bytes,
                In::Cross(bytes, clock, at) => {
                    clock.set(at);
                    bytes
                }
                In::Pending => return Err(io::ErrorKind::WouldBlock.into()),
                In::Eof => return Ok(0),
                In::Error(kind) => return Err(kind.into()),
            };
        }
        let n = self.rest.len().min(dst.len());
        dst[..n].copy_from_slice(&self.rest[..n]);
        self.rest = &self.rest[n..];
        Ok(n)
    }
}

impl Write for Tape<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.write_vectored(&[IoSlice::new(bytes)])
    }

    fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
        if let Prelude::AwaitAsk(from) = self.prelude {
            assert_eq!(
                (parts.len(), parts[0].len(), &parts[0][4..8]),
                (1, HEAD, b"KSLQ".as_slice())
            );
            let serial = u64::from_le_bytes(parts[0][35..43].try_into().unwrap());
            self.prelude = Prelude::Reply(unmeasured(|| answer(from, serial)));
            return Ok(HEAD);
        }
        let Some((step, tail)) = self.writes.split_first() else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        self.writes = tail;
        let mut left = *step.as_ref().map_err(|e| io::Error::from(e.kind()))?;
        let mut written = 0;
        for part in parts {
            let n = left.min(part.len());
            self.out.unwrap().borrow_mut().extend_from_slice(&part[..n]);
            written += n;
            left -= n;
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Tape<'_> {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

fn limits(frames_per_turn: usize) -> Limits {
    Limits {
        max_body: 8,
        queued: 2,
        frames_per_turn,
        owed_ms: OWED_MS,
    }
}

/// A link under a caller that has a place for all that a peer sends and says so ahead of each
/// turn, until a case names that peer's places itself. From then on the case names them for
/// each turn.
pub(super) struct Caller<S = TcpStream> {
    pub(super) link: Link<S>,
    pub(super) free: Vec<Seat>,
    pub(super) places: usize,
}

impl<S: Stream> Caller<S> {
    pub(super) fn new(link: Link<S>) -> Self {
        let free = link.peers.iter().map(|peer| peer.seat).collect();
        Self {
            link,
            free,
            places: usize::MAX,
        }
    }

    pub(super) fn room(&mut self, from: Seat, places: usize) -> bool {
        self.free.retain(|seat| *seat != from);
        self.link.room(from, places)
    }

    pub(super) fn turn(
        &mut self,
        cutoff: Instant,
        now: impl FnMut() -> Instant,
        hear: impl FnMut(Event<'_>),
    ) -> Turn {
        for seat in &self.free {
            assert!(self.link.room(*seat, self.places));
        }
        self.link.turn(cutoff, now, hear)
    }
}

impl<S> std::ops::Deref for Caller<S> {
    type Target = Link<S>;

    fn deref(&self) -> &Link<S> {
        &self.link
    }
}

impl<S> std::ops::DerefMut for Caller<S> {
    fn deref_mut(&mut self) -> &mut Link<S> {
        &mut self.link
    }
}

fn open<S: Stream>(peers: &[Seat], frames: usize) -> Caller<S> {
    open_as(LOCAL, peers, frames)
}

/// A link whose caller always has a place, until a case says otherwise.
fn open_as<S: Stream>(local: Seat, peers: &[Seat], frames: usize) -> Caller<S> {
    let (limits, mut budget) = (limits(frames), EngineBudget::unlimited());
    Caller::new(Link::open(VOLUME, local, RUN, peers, limits, &mut budget).unwrap())
}

fn turn(link: &mut Caller<impl Stream>, hear: impl FnMut(Event<'_>)) -> Turn {
    let now = Instant::now();
    link.turn(now + Duration::from_secs(1), || now, hear)
}

fn prove_tapes(link: &mut Caller<Tape<'_>>, at: Instant) {
    for _ in 0..2 {
        link.turn(at + Duration::from_millis(1), || at, |_| {});
    }
}

/// Establish a route without consuming the case's input or write tape.
fn routed_at<'a>(link: &mut Caller<Tape<'a>>, peer: Seat, tape: Tape<'a>, at: Instant) {
    link.attach(peer, tape.proving(peer), at).unwrap();
    prove_tapes(link, at);
}

fn routed<'a>(link: &mut Caller<Tape<'a>>, peer: Seat, tape: Tape<'a>) {
    routed_at(link, peer, tape, Instant::now());
}

/// An immediate send says the name of its packet and nothing else.
fn named(e: Event<'_>) {
    assert!(matches!(e, Event::Sending(_)), "unexpected {e:?}");
}

#[test]
fn a_split_frame_is_heard_once_with_its_last_byte() {
    let bytes = frame(ONE, 8, OPAQUE);
    let mut steps: Vec<_> = bytes[..HEAD].chunks(1).map(In::Bytes).collect();
    steps.extend(bytes[HEAD..].chunks(1).map(In::Bytes));
    let mut link = open(&[ONE], 2);
    routed(&mut link, ONE, Tape::new(&steps));
    let mut received = 0;
    for i in 0..steps.len() {
        turn(&mut link, |e| {
            if let Event::Packet(p) = e {
                assert_eq!(i, 49, "a frame has no delivery before its last byte");
                assert_eq!(
                    (p.from, p.to, p.id.run, p.id.serial, p.body),
                    (ONE, LOCAL, RUN, 8, OPAQUE)
                );
                received += 1;
            }
        });
    }
    assert_eq!(received, 1, "a split frame reaches the caller once");
}

#[test]
fn two_frames_of_one_read_are_heard_in_their_order() {
    let bytes = [frame(ONE, 8, OPAQUE), frame(ONE, 9, b"")].concat();
    let input = [In::Bytes(&bytes)];
    let mut link = open(&[ONE], 2);
    routed(&mut link, ONE, Tape::new(&input));
    let mut received = 0;
    turn(&mut link, |e| {
        if let Event::Packet(p) = e {
            let expected = [(8, OPAQUE), (9, b"".as_slice())];
            assert_eq!((p.id.serial, p.body), expected[received]);
            received += 1;
        }
    });
    assert_eq!(received, 2, "both frames in one read are consumed in order");
}

#[test]
fn a_bad_frame_is_refused_alone_and_an_oversized_length_ends_the_stream() {
    let good = frame(ONE, 254, OPAQUE);
    let mut bad_body = frame(ONE, 13, OPAQUE);
    bad_body[47] ^= 1;
    let mut bad_id = frame(ONE, 13, OPAQUE);
    bad_id[35] ^= 1;
    let mut shorter = frame(ONE, 13, b"A");
    shorter[0] = 0;
    let mut longer = frame(ONE, 13, OPAQUE);
    longer[0] += 1;
    let mut returns = Vec::new();
    for (label, bytes, reason) in [
        (
            "foreign",
            fixture(b"KSLK", 1, Lineage([0xb5; 16]), ONE, 13, OPAQUE),
            Reject::Lineage,
        ),
        (
            "family",
            fixture(b"OTHR", 1, VOLUME, ONE, 13, OPAQUE),
            Reject::Family,
        ),
        (
            "version",
            fixture(b"KSLK", 2, VOLUME, ONE, 13, OPAQUE),
            Reject::Version,
        ),
        ("seat", frame(TWO, 13, OPAQUE), Reject::Seat),
        ("badseal", bad_body, Reject::Seal),
        ("seal_header", bad_id, Reject::Seal),
        ("shorter", shorter, Reject::Seal),
        ("longer", longer, Reject::Seal),
        ("over", frame(ONE, 13, b"123456789"), Reject::OverLimit),
    ] {
        let joined = [bytes, good.clone()].concat();
        let steps = [In::Bytes(&joined)];
        let mut link = open(&[ONE, TWO], 2);
        routed(&mut link, ONE, Tape::new(&steps));
        let (mut successor, mut bad, mut closed) = (0, 0, 0);
        let mut rejected = Vec::new();
        turn(&mut link, |e| match e {
            Event::Packet(p) if (p.from, p.id.serial, p.body) == (ONE, 254, OPAQUE) => {
                successor += 1
            }
            Event::Packet(_) => bad += 1,
            Event::Rejected(seat, why) => rejected.push((seat, why)),
            Event::SendsEnd(ONE, Fault::BadFrame) => closed += 1,
            _ => {}
        });
        returns.push((
            label,
            (bad, successor, rejected, closed),
            if matches!(reason, Reject::OverLimit | Reject::Seal) {
                (0, 0, vec![(ONE, reason)], 1)
            } else {
                (0, 1, vec![(ONE, reason)], 0)
            },
        ));
    }
    for (label, got, want) in returns {
        assert_eq!(
            got, want,
            "{label}: a sealed frame that does not fit is counted once and its good successor survives; an oversized prefix or a failed seal ends the stream"
        );
    }
}

#[test]
fn a_peer_blocked_both_ways_does_not_stop_the_others() {
    let two = frame(TWO, 4, b"two");
    let three = frame(THREE, 5, b"three");
    let a = [In::Bytes(&[3]), In::Pending];
    let b = [In::Pending, In::Bytes(&two)];
    let c = [In::Pending, In::Bytes(&three)];
    let out = RefCell::new(Vec::new());
    let writes = [Ok(5), Err(io::ErrorKind::WouldBlock.into())];
    let mut link = open(&[ONE, TWO, THREE], 1);
    let at = Instant::now();
    link.attach(ONE, Tape::new(&a).writing(&writes, &out).proving(ONE), at)
        .unwrap();
    link.attach(TWO, Tape::new(&b).proving(TWO), at).unwrap();
    link.attach(THREE, Tape::new(&c).proving(THREE), at)
        .unwrap();
    prove_tapes(&mut link, at);
    let ticket = link.queue(ONE, b"one").unwrap();
    let mut partial = None;
    turn(&mut link, |e| {
        if let Event::PartialSend(id, n) = e {
            partial = Some((id, n));
        }
    });
    assert_eq!(partial, Some((ticket, 5)));
    let mut others = Vec::new();
    turn(&mut link, |e| {
        if let Event::Packet(p) = e {
            others.push((p.from, p.id.serial));
        }
    });
    assert_eq!(
        others,
        [(TWO, 4), (THREE, 5)],
        "blocked read and write at one peer do not stop the sweep"
    );
    assert_eq!(&*out.borrow(), &frame(LOCAL, 4, b"one")[..5]);
}

#[test]
fn a_flood_has_one_read_ahead_of_the_next_peer() {
    let one = [
        frame(ONE, 1, b"a"),
        frame(ONE, 2, b"b"),
        frame(ONE, 3, b"c"),
    ]
    .concat();
    let two = frame(TWO, 4, b"d");
    let a = [In::Bytes(&one)];
    let b = [In::Bytes(&two)];
    let mut link = open(&[ONE, TWO], 1);
    let at = Instant::now();
    link.attach(ONE, Tape::new(&a).proving(ONE), at).unwrap();
    link.attach(TWO, Tape::new(&b).proving(TWO), at).unwrap();
    prove_tapes(&mut link, at);
    let mut got = Vec::new();
    let budget = turn(&mut link, |e| {
        if let Event::Packet(p) = e {
            got.push((p.from, p.id.serial));
        }
    });
    assert_eq!(
        got,
        [(ONE, 1), (ONE, 2), (TWO, 4)],
        "the flood's frames that one read brought whole keep their order, and no second read runs ahead of the other peer in this turn"
    );
    assert!(budget.due.is_empty() && budget.waiting.is_empty());
    got.clear();
    turn(&mut link, |e| {
        if let Event::Packet(p) = e {
            got.push((p.from, p.id.serial));
        }
    });
    assert_eq!(got, [(ONE, 3)]);
}

#[test]
fn a_full_queue_refuses_and_keeps_what_it_holds() {
    let mut link = open(&[ONE], 1);
    let out = RefCell::new(Vec::new());
    let writes = [Ok(7), Err(io::ErrorKind::WouldBlock.into()), Ok(99), Ok(99)];
    routed(&mut link, ONE, Tape::new(&[]).writing(&writes, &out));
    let a = link.queue(ONE, b"a").unwrap();
    let b = link.queue(ONE, OPAQUE).unwrap();
    let full = link.queue(ONE, b"c");
    assert_eq!(
        full,
        Err(SendRefusal::Full),
        "enqueue at the bound refuses without changing the queue"
    );
    let mut sent = Vec::new();
    for expected in [0, 0, 1, 2] {
        turn(&mut link, |e| {
            if let Event::Sent(ticket) = e {
                sent.push(ticket);
            }
        });
        assert_eq!(sent.len(), expected);
    }
    assert_eq!(sent, [a, b]);
    assert_eq!(
        *out.borrow(),
        [frame(LOCAL, 2, b"a"), frame(LOCAL, 3, OPAQUE)].concat()
    );
}

#[test]
fn a_stream_that_ends_returns_its_queue_and_leaves_no_cursor() {
    let valid = frame(ONE, 70, b"x");
    let prefix = frame(ONE, 71, b"y");
    let bytes = [&valid[..], &prefix[..HEAD]].concat();
    let steps = [In::Bytes(&bytes), In::Eof];
    let first = RefCell::new(Vec::new());
    let second = RefCell::new(Vec::new());
    let output1 = [Ok(9)];
    let output2 = [Ok(99), Ok(99)];
    let fresh = [answer(ONE, 4).to_vec(), frame(ONE, 72, b"z")].concat();
    let again = [In::Pending, In::Bytes(&fresh)];
    let mut link = open(&[ONE], 1);
    routed(&mut link, ONE, Tape::new(&steps).writing(&output1, &first));
    let torn = link.queue(ONE, b"torn").unwrap();
    let kept = link.queue(ONE, b"kept").unwrap();
    let mut got = Vec::new();
    turn(&mut link, |e| {
        if let Event::Packet(p) = e {
            got.push(p.id.serial);
        }
    });
    let (mut left, mut ended, mut unsent) = (None, false, Vec::new());
    turn(&mut link, |e| match e {
        Event::PartialInput(ONE, n) => left = Some(n),
        Event::SendsEnd(ONE, Fault::Eof) => ended = true,
        Event::NotSent(id, n, body) => unsent.push((id, n, body.to_vec())),
        _ => {}
    });
    assert_eq!((left, ended), (Some(47), true));
    assert_eq!(
        unsent,
        [(torn, 9, b"torn".to_vec()), (kept, 0, b"kept".to_vec())]
    );
    assert_eq!(&*first.borrow(), &frame(LOCAL, 2, b"torn")[..9]);
    link.attach(
        ONE,
        Tape::new(&again).writing(&output2, &second),
        Instant::now(),
    )
    .unwrap();
    assert_eq!(
        link.queue(ONE, b"early"),
        Err(SendRefusal::Disconnected),
        "behind the first turn a handshake alone gives no route"
    );
    let mut sent = Vec::new();
    let mut record = |e: Event<'_>| match e {
        Event::Packet(p) => got.push(p.id.serial),
        Event::Sent(id) => sent.push(id),
        _ => {}
    };
    turn(&mut link, &mut record); // Ask.
    turn(&mut link, &mut record); // Prove before the staged member frame.
    let new = link.queue(ONE, b"new").unwrap();
    turn(&mut link, &mut record);
    assert_eq!(got, [70, 72], "only the unfinished receive frame is lost");
    assert_eq!(sent, [new]);
    assert_eq!(
        *second.borrow(),
        [question(LOCAL, 4).to_vec(), frame(LOCAL, 5, b"new")].concat(),
        "no retained cursor or serial reset crosses the stream break"
    );
}

#[test]
fn a_read_observed_behind_the_cutoff_waits_for_the_slot() {
    use super::super::slots::Slots;
    let ms = Duration::from_millis;
    let base = Instant::now();
    let edge = base + ms(10);
    let clock = Cell::new(edge - ms(1));
    let early = [frame(ONE, 11, b"a"), frame(ONE, 12, b"b")].concat();
    let late = frame(TWO, 13, b"c");
    let more = frame(ONE, 14, b"more");
    let a = [In::Bytes(&early), In::Bytes(&more)];
    let b = [In::Cross(&late, &clock, edge + ms(1))];
    let mut slots = Slots::open(edge, ms(10)).unwrap();
    let mut link = open(&[ONE, TWO], 1);
    link.attach(ONE, Tape::new(&a).proving(ONE), base).unwrap();
    link.attach(TWO, Tape::new(&b).proving(TWO), base).unwrap();
    prove_tapes(&mut link, base);
    let mut seen = Vec::new();
    let before = link.turn(
        slots.deadline(),
        || clock.get(),
        |e| {
            if let Event::Packet(p) = e {
                seen.push(p.id.serial);
            }
        },
    );
    assert_eq!(
        seen,
        [11, 12],
        "a read observed after the edge is not delivered before it"
    );
    assert!(before.due.is_empty() && before.waiting.contains(TWO));
    assert!(!before.waiting.contains(ONE));
    let after = link.turn(
        slots.deadline(),
        || clock.get(),
        |e| {
            if let Event::Packet(p) = e {
                seen.push(p.id.serial);
            }
        },
    );
    assert_eq!(
        seen,
        [11, 12],
        "nothing is read or delivered between the edge and the tick"
    );
    assert!(after.due.is_empty() && after.waiting.contains(TWO));
    let start = slots.take(clock.get()).unwrap().unwrap();
    assert_eq!((start.sequence, start.late_by), (1, ms(1)));
    link.turn(
        slots.deadline(),
        || clock.get(),
        |e| {
            if let Event::Packet(p) = e {
                seen.push(p.id.serial);
            }
        },
    );
    assert_eq!(
        seen,
        [11, 12, 13, 14],
        "the frame that the edge held back came whole ahead of the flood's unread bytes"
    );
}

#[test]
fn only_the_answer_on_a_newer_stream_moves_the_route() {
    let proof = [answer(ONE, 6).to_vec(), frame(ONE, 21, b"new")].concat();
    let invalid = frame(TWO, 20, b"wrong");
    let bogus = [In::Bytes(&invalid)];
    let steps = [In::Pending, In::Bytes(&proof)];
    let old_bytes = RefCell::new(Vec::new());
    let new_bytes = RefCell::new(Vec::new());
    let old_writes = [
        Ok(4),
        Err(ErrorKind::WouldBlock.into()),
        Err(ErrorKind::WouldBlock.into()),
        Ok(99),
    ];
    let new_writes = [Ok(99), Ok(99)];
    // The peer closes the old stream once it has taken its new dial.
    let ended = [In::Pending, In::Pending, In::Pending, In::Eof];
    let mut link = open(&[ONE], 1);
    routed(
        &mut link,
        ONE,
        Tape::new(&ended).writing(&old_writes, &old_bytes),
    );
    let first = link.queue(ONE, b"old").unwrap();
    let second = link.queue(ONE, b"back").unwrap();
    let mut cursor = None;
    turn(&mut link, |e| {
        if let Event::PartialSend(id, n) = e {
            cursor = Some((id, n));
        }
    });
    assert_eq!(cursor, Some((first, 4)));
    link.attach(ONE, Tape::new(&bogus), Instant::now()).unwrap();
    let mut rejects = 0;
    turn(&mut link, |e| match e {
        Event::Rejected(ONE, Reject::Seat) => rejects += 1,
        Event::Promoted(..) | Event::NotSent(..) => {
            panic!("a foreign seat cannot take the route")
        }
        _ => {}
    });
    assert_eq!(rejects, 1);
    link.attach(ONE, Tape::new(&[]), Instant::now()).unwrap();
    assert_eq!(
        link.attach(
            ONE,
            Tape::new(&steps).writing(&new_writes, &new_bytes),
            Instant::now()
        )
        .unwrap(),
        Some(0),
        "a newer stream can displace an earlier silent candidate without taking the active path"
    );
    let mut heard = Vec::new();
    turn(&mut link, |e| match e {
        Event::Packet(p) => heard.push(p.id.serial),
        Event::Promoted(..) | Event::NotSent(..) => {
            panic!("a handshake alone may not move the route")
        }
        _ => {}
    });
    assert!(heard.is_empty());
    let mut retired = Vec::new();
    let mut switches = 0;
    for _ in 0..2 {
        turn(&mut link, |e| match e {
            Event::Packet(p) => heard.push(p.id.serial),
            Event::Promoted(ONE, RUN) => switches += 1,
            Event::NotSent(id, n, body) => retired.push((id, n, body.to_vec())),
            Event::Sent(id) => panic!("the caller has no ticket of a control: {id:?}"),
            _ => {}
        });
    }
    assert_eq!(heard, [21]);
    assert_eq!(switches, 1);
    assert_eq!(
        retired,
        [(first, 4, b"old".to_vec()), (second, 0, b"back".to_vec())]
    );
    let sent = link.send_now(ONE, b"next", named).unwrap();
    assert_eq!(sent.id.serial, 7);
    assert_eq!(
        *new_bytes.borrow(),
        [question(LOCAL, 6).to_vec(), frame(LOCAL, 7, b"next")].concat(),
        "the next caller frame uses the stream that echoed its ask, once the old one has ended"
    );
    assert_eq!(&*old_bytes.borrow(), &frame(LOCAL, 2, b"old")[..4]);
}

#[test]
fn a_dial_sends_its_beat_first_and_takes_the_route_by_its_answer() {
    // The longest body: the link's answer and the frame behind it come in one read.
    let answer = [answer(ONE, 4).to_vec(), frame(ONE, 61, b"yes, yes")].concat();
    let (old_bytes, new_bytes) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let old_writes = [Ok(99), Ok(9)];
    // One write more than the two frames take, so that a frame too many shows in the bytes.
    let new_writes = [
        Err(ErrorKind::WouldBlock.into()),
        Ok(20),
        Ok(99),
        Ok(99),
        Ok(99),
    ];
    // No answer is there ahead of the beat, which goes whole in the third turn.
    let wait = In::Pending;
    // One that comes ahead of it shows nothing.
    let early = self::answer(ONE, 4);
    let reads = [wait, In::Bytes(&early), wait, wait, In::Bytes(&answer)];
    let mut link = open(&[ONE], 2);
    routed(
        &mut link,
        ONE,
        Tape::new(&[]).writing(&old_writes, &old_bytes),
    );
    let sent = link.send_now(ONE, b"once", named).unwrap();
    let torn = link.queue(ONE, b"torn").unwrap();
    let dial = link
        .dialled(
            ONE,
            Tape::new(&reads).writing(&new_writes, &new_bytes),
            b"beat",
            Instant::now(),
        )
        .unwrap();
    assert_eq!([sent, torn, dial].map(|t| t.id.serial), [2, 3, 4]);
    assert!(
        matches!(
            link.dialled(ONE, Tape::new(&[]), b"more", Instant::now()),
            Err(AttachError::CandidateBusy)
        ),
        "one dial to a peer is on trial at a time"
    );
    let mut told = Vec::new();
    for _ in 0..6 {
        turn(&mut link, |e| {
            told.push(match e {
                Event::PartialSend(t, n) => format!("part {} {n}", t.id.serial),
                Event::Sent(t) => format!("sent {}", t.id.serial),
                Event::NotSent(t, n, body) => format!("back {} {n} {body:?}", t.id.serial),
                Event::Packet(p) => format!("packet {}", p.id.serial),
                Event::Dialling(t) => format!("dial {}", t.id.serial),
                e => format!("{e:?}"),
            });
        });
    }
    // The first write of the beat finds no room, and its ticket is told once, ahead of that write.
    assert_eq!(
        told,
        [
            "part 3 9",
            "dial 4",
            "part 4 20",
            "sent 4",
            "SendsEnd(Seat(1), Superseded)",
            "back 3 9 [116, 111, 114, 110]",
            "Promoted(Seat(1), 24898)",
            "packet 61"
        ],
        "the beat goes on from its cursor, and the old path keeps its ticket until the answer, which moves the route ahead of the frame that came whole behind it"
    );
    let next = link.send_now(ONE, b"next", named).unwrap();
    assert_eq!(next.id.serial, 5);
    assert_eq!(
        *old_bytes.borrow(),
        [
            frame(LOCAL, 2, b"once"),
            frame(LOCAL, 3, b"torn")[..9].to_vec()
        ]
        .concat()
    );
    assert_eq!(
        *new_bytes.borrow(),
        [beat(LOCAL, 4, b"beat"), frame(LOCAL, 5, b"next")].concat(),
        "a frame that the old path took whole does not go out again"
    );
}

#[test]
fn deferred_whole_answer_at_trial_end() {
    let us = Duration::from_micros;
    for local in [LOCAL, TWO] {
        for finish in [0, 1, 2].map(us) {
            let start = Instant::now();
            let edge = start + Duration::from_millis(OWED_MS.get().into());
            let clock = Cell::new(start);
            let reply = answer(ONE, 1);
            let member = frame(ONE, 11, b"r");
            let read = [
                In::Pending,
                In::Cross(&reply, &clock, edge - us(1) + finish),
                In::Bytes(&member),
            ];
            let out = RefCell::new(Vec::new());
            let write = [Ok(HEAD + 1)];
            let mut link = open_as(local, &[ONE], 1);
            assert!(link.turn(edge, || clock.get(), |_| {}).dial.contains(ONE));
            link.dialled(ONE, Tape::new(&read).writing(&write, &out), b"b", start)
                .unwrap();
            link.turn(edge, || clock.get(), |_| {});
            clock.set(edge - us(1));
            let (mut packets, mut proved, mut unanswered) = (0, 0, 0);
            let mut count = |e: Event<'_>| match e {
                Event::Packet(p) if p.body == b"r" => packets += 1,
                Event::Promoted(ONE, RUN) => proved += 1,
                Event::CandidateSendsEnd(_, Fault::Unanswered) => unanswered += 1,
                _ => {}
            };
            let cut = link.turn(edge, || clock.get(), &mut count);
            assert!(cut.due.is_empty());
            assert_eq!(
                cut.waiting.contains(ONE),
                !(finish < us(1)),
                "a whole answer read at the end of the trial or behind it is kept"
            );
            link.turn(edge + us(9), || clock.get(), &mut count);
            link.turn(edge + us(9), || clock.get(), &mut count);
            assert_eq!((packets, proved, unanswered), (1, 1, 0));
        }
    }
}

#[test]
fn a_first_connection_answers_a_beat_ahead_of_any_route() {
    let beat = beat(ONE, 5, b"beat");
    let duplicate = question(ONE, 5);
    let unrelated = answer(ONE, 9);
    let matching = answer(ONE, 1);
    let steps = [
        In::Pending,
        In::Bytes(&beat),
        In::Bytes(&duplicate),
        In::Bytes(&unrelated),
        In::Bytes(&matching),
    ];
    let (out, writes) = (RefCell::new(Vec::new()), [Ok(99), Ok(99), Ok(99)]);
    let mut link = open(&[ONE], 1);
    link.attach(
        ONE,
        Tape::new(&steps).writing(&writes, &out),
        Instant::now(),
    )
    .unwrap();
    let mut packets = vec![];
    for _ in 0..4 {
        turn(&mut link, |e| {
            if let Event::Packet(p) = e {
                packets.push(p.id.serial);
            }
        });
        assert_eq!(
            link.queue(ONE, b"own"),
            Err(SendRefusal::Disconnected),
            "neither a handshake nor a frame other than this stream's matching answer may take a route"
        );
    }
    assert_eq!(
        packets,
        [5],
        "a beat is handed on even before the route is proved"
    );
    assert_eq!(
        *out.borrow(),
        [question(LOCAL, 1), answer(LOCAL, 5)].concat(),
        "the first beat gets one answer on its stream, even ahead of any route"
    );
    turn(&mut link, |_| {});
    assert!(link.queue(ONE, b"own").is_ok());
}

#[test]
fn an_ended_path_leaves_no_answer_for_the_next_one() {
    let ms = Duration::from_millis;
    let start = Instant::now();
    let clock = Cell::new(start);
    let (late, arriving) = (beat(ONE, 5, b"late"), beat(ONE, 6, b"beat"));
    let first = [In::Cross(&late, &clock, start + ms(2))];
    let (gone, out) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let broken = [Err(ErrorKind::BrokenPipe.into())];
    let mut link = open(&[ONE], 1);
    routed_at(
        &mut link,
        ONE,
        Tape::new(&first).writing(&broken, &gone),
        start,
    );
    link.queue(ONE, b"own").unwrap();
    let mut heard = Vec::new();
    let mut ends = 0;
    for cutoff in [1, 5] {
        link.turn(
            start + ms(cutoff),
            || clock.get(),
            |e| match e {
                Event::Packet(p) => heard.push(p.id.serial),
                Event::SendsEnd(ONE, Fault::Write(_)) => ends += 1,
                _ => (),
            },
        );
    }
    assert_eq!((heard, ends), (vec![5], 1));
    let second = [In::Bytes(&arriving)];
    let writes = [Ok(99), Ok(99), Ok(99)];
    link.attach(ONE, Tape::new(&second).writing(&writes, &out), clock.get())
        .unwrap();
    for _ in 0..3 {
        link.turn(start + ms(5), || clock.get(), |_| {});
    }
    assert_eq!(
        *out.borrow(),
        [question(LOCAL, 3), answer(LOCAL, 6)].concat(),
        "the frame of a path that has ended leaves no answer behind for the next one"
    );
}

#[test]
fn a_partial_link_answer_owns_no_caller_ticket() {
    let (old_out, new_out) = (
        RefCell::new(Vec::with_capacity(2 * HEAD)),
        RefCell::new(Vec::with_capacity(3 * HEAD)),
    );
    let old = [beat(ONE, 8, b""), answer(ONE, 1).to_vec()].concat();
    let new = [beat(ONE, 9, b"n"), answer(ONE, 3).to_vec()].concat();
    let (first, next) = (
        [In::Pending, In::Bytes(&old), In::Eof],
        [In::Pending, In::Bytes(&new)],
    );
    let (short, whole) = ([Ok(99), Ok(5)], [Ok(99), Ok(99), Ok(99)]);
    let mut link = open(&[ONE], 2);
    let (mut heard, mut returned, mut sent) = (
        Vec::with_capacity(2),
        Vec::with_capacity(1),
        Vec::with_capacity(1),
    );
    let mut note = |e: Event<'_>| match e {
        Event::Packet(p) => heard.push((p.id.serial, p.body.len())),
        Event::NotSent(id, n, b) => returned.push((id, n, b == b"job")),
        Event::Sent(id) | Event::PartialSend(id, _) => sent.push(id),
        _ => (),
    };
    let before = allocations();
    link.attach(
        ONE,
        Tape::new(&first).writing(&short, &old_out),
        Instant::now(),
    )
    .unwrap();
    turn(&mut link, &mut note);
    turn(&mut link, &mut note);
    let job = link.queue(ONE, b"job");
    assert!(
        job.is_ok(),
        "a beat and the answer behind it come in one read and show the stream in that turn"
    );
    let job = job.unwrap();
    turn(&mut link, &mut note); // EOF with a five-byte control ahead of the caller's job.
    link.attach(
        ONE,
        Tape::new(&next).writing(&whole, &new_out),
        Instant::now(),
    )
    .unwrap();
    for _ in 0..3 {
        turn(&mut link, &mut note);
    }
    let cost = allocations() - before;
    assert_eq!(
        returned,
        [(job, 0, true)],
        "an unfinished control cannot hide the caller's work behind it"
    );
    assert!(sent.is_empty(), "the caller never resubmitted its job");
    assert_eq!(heard, [(8, 0), (9, 1)]);
    assert_eq!(
        &old_out.borrow()[..],
        [&question(LOCAL, 1)[..], &answer(LOCAL, 8)[..5]].concat()
    );
    assert_eq!(
        *new_out.borrow(),
        [question(LOCAL, 3), answer(LOCAL, 9)].concat()
    );
    assert_eq!(cost, 0);
}

#[test]
fn an_ended_path_asks_for_no_second_dial() {
    let (first, late) = (frame(ONE, 5, b"first"), frame(ONE, 6, b"late"));
    let old = [In::Bytes(&first), In::Pending, In::Bytes(&late), In::Eof];
    for steps in [3, 4] {
        let start = Instant::now();
        let mut link = open_as(TWO, &[ONE], 1);
        routed_at(&mut link, ONE, Tape::new(&old), start);
        let mut asks = Vec::new();
        for ms in &[0, 123, 124, 125][..steps] {
            let now = start + Duration::from_millis(*ms);
            let turn = link.turn(now + Duration::from_millis(1), || now, |_| {});
            if turn.dial.contains(ONE) {
                asks.push(*ms);
            }
        }
        assert_eq!(
            asks,
            [123],
            "a path that ends asks for no second dial, which would displace the first"
        );
        assert!(
            link.dialled(
                ONE,
                Tape::new(&[]),
                b"b",
                start + Duration::from_millis(126)
            )
            .is_ok(),
            "a late word on the old path does not refuse the dial that is under way"
        );
    }
}

#[test]
fn a_silent_trial_ends_at_the_bound() {
    for (local, dialled) in [(LOCAL, true), (TWO, true), (LOCAL, false), (TWO, false)] {
        let start = Instant::now();
        let edge = start + Duration::from_millis(OWED_MS.get().into());
        let mut link = open_as(local, &[ONE], 1);
        link.turn(edge, || start, |_| {});
        let ticket = if dialled {
            Some(link.dialled(ONE, Tape::new(&[]), b"b", start).unwrap())
        } else {
            link.attach(ONE, Tape::new(&[]), start).unwrap();
            None
        };
        let (mut ends, mut back) = (Vec::new(), Vec::new());
        for at in [
            start + Duration::from_millis(1),
            edge - Duration::from_nanos(1),
            edge,
            edge + Duration::from_millis(1),
        ] {
            link.turn(
                edge + Duration::from_secs(1),
                || at,
                |e| match e {
                    Event::CandidateSendsEnd(ONE, Fault::Unanswered) => ends.push(at),
                    Event::NotSent(id, n, body) => {
                        assert_eq!(body, b"b");
                        back.push((id, n, at));
                    }
                    _ => (),
                },
            );
        }
        assert_eq!(
            ends,
            [edge],
            "one bound from handoff for either seat and either dialler"
        );
        assert_eq!(
            back,
            ticket.map(|id| (id, 0, edge)).as_slice(),
            "expiry returns the unfinished beat once at equality"
        );
    }
}

#[test]
fn a_beat_that_breaks_off_comes_back_unsent() {
    let out = RefCell::new(Vec::new());
    let writes = [Ok(5), Err(ErrorKind::BrokenPipe.into())];
    let mut link = open(&[ONE], 1);
    assert!(
        turn(&mut link, |_| {}).dial.contains(ONE),
        "a peer without a path is to be dialled at once"
    );
    let beat = link
        .dialled(
            ONE,
            Tape::new(&[]).writing(&writes, &out),
            b"beat",
            Instant::now(),
        )
        .unwrap();
    assert_eq!(link.queue(ONE, b"early"), Err(SendRefusal::Disconnected));
    let mut back = Vec::new();
    for _ in 0..3 {
        turn(&mut link, |e| {
            if let Event::NotSent(id, n, body) = e {
                back.push((id, n, body.to_vec()));
            }
        });
    }
    assert_eq!(back, [(beat, 5, b"beat".to_vec())]);
    assert_eq!(&*out.borrow(), &self::beat(LOCAL, 1, b"beat")[..5]);
}

#[test]
fn the_route_s_frames_go_ahead_of_a_held_frame_of_a_trial() {
    let old = [frame(ONE, 31, b"same"), frame(ONE, 32, b"same")].concat();
    let fresh = frame(ONE, 33, b"new");
    let edge = Instant::now() + Duration::from_millis(10);
    let clock = Cell::new(edge - Duration::from_millis(1));
    let a = [In::Bytes(&old)];
    let b = [In::Cross(&fresh, &clock, edge)];
    let mut link = open(&[ONE], 1);
    routed_at(&mut link, ONE, Tape::new(&a), clock.get());
    let mut ids = Vec::new();
    let mut record = |e: Event<'_>| {
        if let Event::Packet(p) = e {
            ids.push(p.id.serial);
        }
    };
    link.attach(ONE, Tape::new(&b), clock.get()).unwrap();
    let held = link.turn(edge, || clock.get(), &mut record);
    assert!(held.due.is_empty() && held.waiting.contains(ONE));
    assert!(
        matches!(
            link.attach(ONE, Tape::new(&[]), Instant::now()),
            Err(AttachError::CandidateBusy)
        ),
        "a staged whole frame cannot be erased by a handshake"
    );
    let next = edge + Duration::from_millis(1);
    let out = link.turn(next, || clock.get(), &mut record);
    assert!(out.waiting.is_empty());
    assert_eq!(
        ids,
        [31, 32, 33],
        "both frames of the route go ahead of the trial's, even with identical bodies"
    );
}

#[test]
fn an_immediate_send_goes_whole_or_comes_back() {
    let mut link: Caller<Tape<'_>> = open(&[ONE], 1);
    let first = RefCell::new(Vec::new());
    let next = RefCell::new(Vec::new());
    let calls = [Err(io::ErrorKind::WouldBlock.into()), Ok(99), Ok(6)];
    let resumed = [Ok(99), Ok(99), Ok(99)];
    routed(&mut link, ONE, Tape::new(&[]).writing(&calls, &first));
    link.queue(ONE, b"delay").unwrap();
    link.queue(ONE, b"bulk").unwrap();
    let refused = link.send_now(ONE, b"drop", named);
    assert!(matches!(
        refused,
        Err(NowError::Dropped(
            Ticket {
                id: FrameId { serial: 4, .. },
                ..
            },
            Unsent::Blocked
        ))
    ));
    let went = link.send_now(ONE, b"now", named).unwrap();
    assert_eq!((went.to, went.id.run, went.id.serial), (ONE, RUN, 5));
    let mut returned = Vec::new();
    let short = link.send_now(ONE, b"torn", |e| {
        if let Event::NotSent(t, n, body) = e {
            returned.push((t.id.serial, n, body.to_vec()));
        }
    });
    assert_eq!(
        returned,
        [(2, 0, b"delay".to_vec()), (3, 0, b"bulk".to_vec())],
        "short immediate send returns the closed path's queued work"
    );
    assert!(matches!(
        short,
        Err(NowError::Dropped(
            Ticket {
                id: FrameId { serial: 6, .. },
                ..
            },
            Unsent::Short(6)
        ))
    ));
    assert_eq!(
        *first.borrow(),
        [
            frame(LOCAL, 5, b"now"),
            frame(LOCAL, 6, b"torn")[..6].to_vec()
        ]
        .concat()
    );
    assert_eq!(link.queue(ONE, b"unused"), Err(SendRefusal::Disconnected));
    link.attach(ONE, Tape::new(&[]).writing(&resumed, &next), Instant::now())
        .unwrap();
    let mut sent = Vec::new();
    for _ in 0..3 {
        turn(&mut link, |e| {
            if let Event::Sent(t) = e {
                sent.push(t.id.serial);
            }
        });
    }
    assert!(
        sent.is_empty(),
        "neither refused immediate send waits for another turn"
    );
    assert_eq!(*next.borrow(), question(LOCAL, 7));
}

#[test]
fn a_blocked_immediate_send_is_not_queued() {
    let out = RefCell::new(Vec::new());
    let writes = [Err(ErrorKind::WouldBlock.into()), Ok(99)];
    let mut link = open(&[ONE], 1);
    routed(&mut link, ONE, Tape::new(&[]).writing(&writes, &out));
    let result = link.send_now(ONE, b"old", named);
    assert!(matches!(result, Err(NowError::Dropped(_, Unsent::Blocked))));
    turn(&mut link, |e| {
        if let Event::Sent(_) = e {
            panic!("a refused immediate send must not drain later");
        }
    });
    assert!(out.borrow().is_empty());
    let sent = link.send_now(ONE, b"new", named).unwrap();
    assert_eq!(sent.id.serial, 3);
    assert_eq!(*out.borrow(), frame(LOCAL, 3, b"new"));
}

#[test]
fn turns_allocate_nothing_behind_the_open() {
    let good = frame(ONE, 91, OPAQUE);
    let mut damaged = frame(ONE, 92, b"bad");
    damaged[47] ^= 1;
    let steps = [
        In::Bytes(&good[..4]),
        In::Bytes(&good[4..]),
        In::Pending,
        In::Bytes(&damaged),
    ];
    let out = RefCell::new(Vec::with_capacity(128));
    let beats = RefCell::new(Vec::with_capacity(128));
    let answer = answer(ONE, 5);
    let wait = In::Pending;
    let reads = [wait, wait, wait, In::Bytes(&answer)];
    let writes = [Ok(5), Err(io::ErrorKind::WouldBlock.into()), Ok(99)];
    let output = [Ok(6), Err(io::ErrorKind::WouldBlock.into()), Ok(99), Ok(99)];
    let mut link = open(&[ONE], 1);
    let before = allocations();
    routed(&mut link, ONE, Tape::new(&steps).writing(&output, &out));
    link.queue(ONE, OPAQUE).unwrap();
    link.queue(ONE, b"").unwrap();
    assert_eq!(link.queue(ONE, b"no"), Err(SendRefusal::Full));
    let (mut good_frames, mut rejects, mut sends, mut ends, mut returned) = (0, 0, 0, 0, 0);
    for _ in 0..4 {
        turn(&mut link, |e| match e {
            Event::Packet(_) => good_frames += 1,
            Event::Rejected(ONE, Reject::Seal) => rejects += 1,
            Event::Sent(_) => sends += 1,
            Event::SendsEnd(ONE, Fault::BadFrame) => ends += 1,
            Event::NotSent(_, 0, b"") => returned += 1,
            _ => {}
        });
    }
    let at = Instant::now();
    link.attach(ONE, Tape::new(&[]), at).unwrap();
    link.dialled(ONE, Tape::new(&reads).writing(&writes, &beats), b"beat", at)
        .unwrap();
    let mut moves = 0;
    for _ in 0..4 {
        turn(&mut link, |e| {
            moves += usize::from(matches!(e, Event::Promoted(ONE, RUN)))
        });
    }
    let delta = allocations() - before;
    assert_eq!(
        (good_frames, rejects, sends, ends, returned, moves),
        (1, 1, 1, 1, 1, 1)
    );
    assert_eq!(
        delta, 0,
        "accepted, rejected and dialled turns allocate nothing behind open"
    );
}

#[test]
fn a_tcp_stream_carries_the_proof_and_member_data() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut remote = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    remote
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut link = open(&[ONE], 2);
    link.attach(ONE, stream, Instant::now()).unwrap();
    turn(&mut link, |_| {});
    let mut control = [0; 47];
    remote.read_exact(&mut control).unwrap();
    assert_eq!(control, question(LOCAL, 1));
    let incoming = [beat(ONE, 99, OPAQUE), answer(ONE, 1).to_vec()].concat();
    remote.write_all(&incoming).unwrap();
    let (mut got, mut proved) = (false, false);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !(got && proved) && Instant::now() < deadline {
        turn(&mut link, |e| match e {
            Event::Packet(p) => {
                assert_eq!((p.from, p.id.serial, p.body), (ONE, 99, OPAQUE));
                got = true;
            }
            Event::Promoted(ONE, RUN) => proved = true,
            _ => (),
        });
        std::thread::yield_now();
    }
    assert!(
        got && proved,
        "a nonblocking TCP stream carries both proof and member data"
    );
    remote.read_exact(&mut control).unwrap();
    assert_eq!(control, answer(LOCAL, 99));
    let ticket = link.send_now(ONE, b"reply", named).unwrap();
    assert_eq!(ticket.id.serial, 2);
    let mut read = [0; 52];
    remote.read_exact(&mut read).unwrap();
    assert_eq!(read.as_slice(), frame(LOCAL, 2, b"reply"));
}

#[test]
fn an_expired_stream_returns_the_pending_ticket_alone() {
    let out = RefCell::new(Vec::new());
    let steps = [In::Pending, In::Error(ErrorKind::TimedOut)];
    let writes = [Ok(99)];
    let mut link = open(&[ONE], 1);
    routed(&mut link, ONE, Tape::new(&steps).writing(&writes, &out));
    let sent = link.queue(ONE, b"first").unwrap();
    let pending = link.queue(ONE, b"other").unwrap();
    let mut sent_ids = Vec::new();
    turn(&mut link, |e| {
        if let Event::Sent(id) = e {
            sent_ids.push(id);
        }
    });
    assert_eq!(sent_ids, [sent]);
    let mut expired = 0;
    let mut unsent = Vec::new();
    turn(&mut link, |e| match e {
        Event::SendsEnd(ONE, Fault::Read(err)) if err.kind() == ErrorKind::TimedOut => expired += 1,
        Event::NotSent(id, 0, b"other") => unsent.push(id),
        _ => {}
    });
    assert_eq!(
        (expired, unsent),
        (1, vec![pending]),
        "kernel acceptance stays distinct from delivery; only the pending ticket is returned"
    );
    assert_eq!(link.queue(ONE, b"offline"), Err(SendRefusal::Disconnected));
}

/// The run that ends leaves a route with a queued frame and the front of an input, and a dial on trial.
#[test]
fn a_restarted_link_keeps_its_memory_and_nothing_of_its_connections() {
    let at = Instant::now();
    let part = frame(ONE, 8, OPAQUE);
    let (front, whole) = ([In::Bytes(&part[..HEAD])], [In::Pending, In::Bytes(&part)]);
    let out = RefCell::new(Vec::with_capacity(4 * HEAD));
    let writes = [Ok(HEAD), Ok(HEAD)];
    let mut link = open(&[ONE], 1);
    let before = allocations();
    routed_at(&mut link, ONE, Tape::new(&front), at);
    link.queue(ONE, b"old").unwrap();
    link.dialled(ONE, Tape::new(&[]), b"b", at).unwrap();
    link.turn(at + Duration::from_millis(1), || at, |_| {});
    link.restart(0x77);
    assert_eq!(link.queue(ONE, b"new"), Err(SendRefusal::Disconnected));
    let next = Tape::new(&whole).writing(&writes, &out);
    link.attach(ONE, next, at).unwrap();
    let mut heard = 0;
    for turn in 0..3 {
        let said = link.turn(
            at + Duration::from_millis(1),
            || at,
            |e| match e {
                Event::Packet(p) => {
                    assert_eq!((p.id.serial, p.body), (8, OPAQUE));
                    heard += 1;
                }
                other => panic!("{other:?}"),
            },
        );
        assert_eq!(said.dial.contains(ONE), turn == 0, "one dial, and at once");
    }
    assert_eq!((heard, allocations() - before), (1, 0));
    // The ask alone went out: its run is the new one and its serial the first.
    let ask = out.borrow();
    assert_eq!((ask.len(), &ask[4..8]), (HEAD, &b"KSLQ"[..]));
    assert_eq!(
        ask[27..43],
        [&[0x77, 0, 0, 0, 0, 0, 0, 0, 1][..], &[0; 7]].concat()
    );
}

#[test]
fn a_refused_open_does_not_spend_its_booking() {
    let mut budget = EngineBudget::new(0);
    let before = allocations();
    let limits = limits(1);
    let refused = Link::<Tape<'_>>::open(VOLUME, LOCAL, RUN, &[ONE], limits, &mut budget);
    assert!(matches!(refused, Err(OpenError::Heap(_))));
    let repeated = Link::<Tape<'_>>::open(VOLUME, LOCAL, RUN, &[ONE, ONE], limits, &mut budget);
    assert!(matches!(repeated, Err(OpenError::Roster)));
    assert_eq!(budget.used(), 0);
    assert_eq!(allocations(), before);

    // The byte count fits usize but the first receive bank exceeds Vec's maximum byte layout.
    let mut budget = EngineBudget::unlimited();
    budget.charge(37).unwrap();
    let huge = Limits {
        frames_per_turn: isize::MAX as usize / (HEAD + limits.max_body as usize),
        ..limits
    };
    let before = crate::instrument::live_bytes();
    let refused = Link::<Tape<'_>>::open(VOLUME, LOCAL, RUN, &[ONE], huge, &mut budget);
    assert!(matches!(refused, Err(OpenError::Memory)));
    assert_eq!(
        (budget.used(), crate::instrument::live_bytes()),
        (37, before)
    );
}

#[test]
fn the_charge_names_the_two_trial_banks() {
    let limits = limits(1);
    let span = HEAD + 8;
    let stated = size_of::<Peer<Tape<'static>>>()
        + (limits.frames_per_turn + 1) * span
        + limits.queued * span
        + limits.queued * size_of::<Entry>()
        + 2 * (span + HEAD);
    let mut budget = EngineBudget::unlimited();
    let (_, bill, layouts) = crate::instrument::charged(&mut budget, |budget| {
        Link::<Tape<'_>>::open(VOLUME, LOCAL, RUN, &[ONE], limits, budget).unwrap()
    });
    assert_eq!((bill, layouts), (stated, stated));
    let mut exact = EngineBudget::new(stated);
    assert!(Link::<Tape<'_>>::open(VOLUME, LOCAL, RUN, &[ONE], limits, &mut exact).is_ok());
    let mut short = EngineBudget::new(stated - 1);
    assert!(matches!(
        Link::<Tape<'_>>::open(VOLUME, LOCAL, RUN, &[ONE], limits, &mut short),
        Err(OpenError::Heap(_))
    ));
}
#[test]
fn candidate_waits_for_late_buffered_frames() {
    let edge = Instant::now() + Duration::from_millis(10);
    let clock = Cell::new(edge - Duration::from_millis(1));
    let late = frame(ONE, 41, b"a");
    let old = [In::Cross(&late, &clock, edge + Duration::from_millis(1))];
    let member = frame(ONE, 42, b"b");
    let fresh = [In::Bytes(&member)];
    let mut link = open(&[ONE], 1);
    routed_at(&mut link, ONE, Tape::new(&old), clock.get());
    link.attach(ONE, Tape::new(&fresh), clock.get()).unwrap();
    let seen = RefCell::new(Vec::new());
    let take = |link: &mut Caller<Tape<'_>>, cutoff: Instant| {
        link.turn(
            cutoff,
            || clock.get(),
            |event| {
                if let Event::Packet(ref p) = event {
                    seen.borrow_mut().push(p.id.serial);
                }
            },
        );
    };
    take(&mut link, edge);
    clock.set(edge - Duration::from_millis(1));
    take(&mut link, edge);
    assert!(
        seen.borrow().is_empty(),
        "a frame on a trial waits behind a whole frame of the route buffered before it"
    );
    clock.set(edge + Duration::from_millis(2));
    for _ in 0..3 {
        take(&mut link, edge + Duration::from_millis(3));
    }
    assert_eq!(
        &*seen.borrow(),
        &[41, 42][..],
        "the route's late frame leaves first, the trial's behind it"
    );
}

/// A route that brings one byte a turn owes its whole frame all the while, and another
/// peer's frames pass beside it.
#[test]
fn one_byte_does_not_renew_progress_or_starve_a_peer() {
    let whole = frame(ONE, 10, b"12345678");
    let slow: Vec<_> = whole.chunks(1).map(In::Bytes).collect();
    let other: Vec<_> = (1..=whole.len())
        .map(|n| frame(TWO, n as u64, b"b"))
        .collect();
    let fast: Vec<_> = other.iter().map(|f| In::Bytes(f)).collect();
    let start = Instant::now();
    let mut link = open(&[ONE, TWO], 1);
    link.attach(ONE, Tape::new(&slow).proving(ONE), start)
        .unwrap();
    link.attach(TWO, Tape::new(&fast).proving(TWO), start)
        .unwrap();
    prove_tapes(&mut link, start);
    let (mut slow_count, mut fast_count, mut dial) = (0, 0, None);
    let before = allocations();
    for n in 0..slow.len() {
        let now = start + Duration::from_millis(3 * n as u64);
        let turn = link.turn(
            now + Duration::from_millis(1),
            || now,
            |e| {
                if let Event::Packet(p) = e {
                    if p.from == ONE {
                        slow_count += 1;
                        assert_eq!(n, 54, "the frame is there with its last byte");
                    } else {
                        fast_count += 1;
                        assert_eq!(p.id.serial, n as u64 + 1);
                    }
                }
            },
        );
        if turn.dial.contains(ONE) {
            assert!(dial.replace(n).is_none(), "one dial within the 55 turns");
        }
        assert!(!turn.dial.contains(TWO));
    }
    assert_eq!(
        (slow_count, fast_count, dial, allocations() - before),
        (1, 55, Some(41), 0),
        "the dial starts at the bound of 123 ms, in the turn at 3 ms times 41"
    );
}
