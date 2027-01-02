//! One bank, one queue and the controls of one stream, each alone. The counts of bytes are worked by hand from the 47 bytes of a header.

use super::caller::Fault;
use super::frame::{Ask, FAMILY, FrameId, HEADER};
use super::frame_tests::{HEAD, LOCAL, ONE, RUN, answer, format, frame, question};
use super::queue::{Control, Entry, Left, Pass, Receive, SendQueue};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// What stands at the far end of a [`Script`].
#[derive(Default)]
pub(super) struct Far {
    /// The bytes that a read finds. Behind them a read finds nothing.
    pub(super) sent: VecDeque<u8>,
    /// How many bytes each next write takes: 0 where it finds no room, `None` where it fails. A write behind them takes all.
    pub(super) takes: VecDeque<Option<usize>>,
    pub(super) got: Vec<u8>,
}

/// A stream whose far end the case holds.
#[derive(Clone, Default)]
pub(super) struct Script(pub(super) Rc<RefCell<Far>>);

impl Read for Script {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let sent = &mut self.0.borrow_mut().sent;
        if sent.is_empty() {
            return Err(ErrorKind::WouldBlock.into());
        }
        // One read takes all that has room, as a socket gives it.
        sent.make_contiguous();
        sent.read(out)
    }
}

impl Write for Script {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut far = self.0.borrow_mut();
        let n = match far.takes.pop_front() {
            None => bytes.len(),
            Some(None) => return Err(ErrorKind::BrokenPipe.into()),
            Some(Some(0)) => return Err(ErrorKind::WouldBlock.into()),
            Some(Some(n)) => n.min(bytes.len()),
        };
        far.got.extend(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn pass(cutoff: Instant) -> Pass {
    Pass {
        cutoff,
        owed: Duration::from_millis(1),
        open: true,
        asked: None,
        read: None,
        brought: false,
    }
}

/// Five empty frames are there. A read ends one byte ahead of the frame that would have no place.
#[test]
fn a_read_lets_no_more_frames_come_whole_than_have_a_place() {
    let at = Instant::now();
    for (room, whole, bytes) in [(0, 0, 46), (1, 1, 93), (2, 2, 140), (9, 5, 235)] {
        let mut stream = Script::default();
        for serial in 1..=5 {
            stream.0.borrow_mut().sent.extend(frame(ONE, serial, b""));
        }
        let mut bank = Receive::open(6 * (HEADER + 8)).unwrap();
        let mut pass = pass(at + Duration::from_millis(1));
        let left = bank.fill(&mut stream, room, &mut pass, &mut || at);
        assert!(matches!(left, Ok(Left::More)) && pass.brought);
        assert_eq!(bank.dry, None, "bytes came: {room} places");
        assert_eq!(bank.all().len(), bytes, "{room} places");
        assert_eq!(stream.0.borrow().sent.len(), 235 - bytes);
        let mut frames = 0;
        while let Some(n) = format(LOCAL).extent(bank.all()) {
            bank.start += n.unwrap();
            frames += 1;
        }
        assert_eq!(frames, whole, "{room} places");
        // What is left is the front of one frame, and without a place no byte that would end it.
        if room < 5 {
            let before = crate::instrument::allocations();
            let left = bank.fill(&mut stream, 0, &mut pass, &mut || at);
            assert_eq!(crate::instrument::allocations(), before, "tail read");
            assert!(matches!(left, Ok(Left::More)));
            assert_eq!(bank.all().len(), 46);
            assert_eq!(stream.0.borrow().sent.len(), 235 - bytes);
        }
    }
    // The bank has 55 bytes and reads end at 50, whatever room the caller gives.
    let mut stream = Script::default();
    for serial in 1..=5 {
        stream.0.borrow_mut().sent.extend(frame(ONE, serial, b""));
    }
    let mut bank = Receive::open(HEADER + 8).unwrap();
    bank.limit = 50;
    let mut pass = pass(at + Duration::from_millis(1));
    let before = crate::instrument::allocations();
    let left = bank.fill(&mut stream, 9, &mut pass, &mut || at);
    assert_eq!(crate::instrument::allocations(), before);
    assert!(matches!(left, Ok(Left::More)));
    assert_eq!((bank.all().len(), bank.bytes.len()), (50, 55));
    // Behind a consumed frame the next read moves the 3 bytes left to the front, within the bank.
    bank.start += HEAD;
    bank.fill(&mut stream, 1, &mut pass, &mut || at).unwrap();
    assert_eq!(crate::instrument::allocations(), before);
    assert_eq!((bank.all().len(), stream.0.borrow().sent.len()), (50, 138));
}

#[test]
fn a_read_observed_at_the_cutoff_waits_for_a_later_one_and_closes_the_stream_to_reads() {
    let (at, ns) = (Instant::now(), Duration::from_nanos(1));
    let cutoff = at + ns;
    let mut stream = Script::default();
    stream.0.borrow_mut().sent.extend(frame(ONE, 1, b"a"));
    let mut bank = Receive::open(2 * (HEADER + 8)).unwrap();
    let mut clock = [at, cutoff].into_iter();
    let left = bank.fill(&mut stream, 1, &mut pass(cutoff), &mut || {
        clock.next().unwrap()
    });
    assert!(matches!(left, Ok(Left::More)));
    stream.0.borrow_mut().sent.extend(frame(ONE, 2, b"b"));
    for (next, due) in [(cutoff, 0), (cutoff + ns, HEAD + 1)] {
        bank.release(next);
        assert_eq!((bank.due().len(), bank.all().len()), (due, HEAD + 1));
        let mut held = pass(next);
        held.open = due == 0;
        let left = bank.fill(&mut stream, 1, &mut held, &mut || at);
        assert!(matches!(left, Ok(Left::Unread)) && held.read.is_none());
    }
    assert_eq!(bank.due(), frame(ONE, 1, b"a"));
    assert_eq!(stream.0.borrow().sent.len(), HEAD + 1);
}

/// Each read is full, a third of the bound behind the last one, and the fourth ends a bound of them. A
/// read that finds nothing begins the count anew, and so does one that waited for the bound.
#[test]
fn full_reads_leave_something_there_until_they_last_for_the_bound() {
    let (at, us) = (Instant::now(), Duration::from_micros(1));
    let mut bank = Receive::open(2 * (HEADER + 8)).unwrap();
    let mut dry = Vec::new();
    let first = [0, 334, 668, 1002, 1336, 1670, 2004];
    for micros in first.into_iter().chain([3004, 3338, 3672, 4006]) {
        let mut stream = Script::default();
        if micros != 1336 {
            stream.0.borrow_mut().sent.extend(frame(ONE, 1, b""));
        }
        let when = at + us * micros;
        let left = bank.fill(&mut stream, 0, &mut pass(when + us), &mut || when);
        assert!(left.is_ok());
        if bank.dry == Some(when) {
            dry.push(micros);
        }
        bank.reset(&[]);
    }
    assert_eq!(dry, [1002, 1336, 4006]);
}

/// Each read finds one byte of more. It says neither that nothing is there nor that more is, and the
/// turn goes on to the next one. Behind an ask that has stood for the bound of 1 ms such reads count as
/// full ones do: a row that began with it ends at the first read a bound later.
#[test]
fn a_read_of_one_byte_is_no_empty_one_and_a_row_behind_a_late_answer_ends() {
    let (at, us) = (Instant::now(), Duration::from_micros(1));
    let mut bank = Receive::open(3 * (HEADER + 8)).unwrap();
    let mut dry = Vec::new();
    for micros in (0..=3000).step_by(300).chain([4000]) {
        let stream = &mut Script::default();
        stream.0.borrow_mut().sent.extend([0]);
        let when = at + us * micros;
        let mut pass = pass(when + us);
        pass.asked = Some(at + us * 200);
        let left = bank.fill(stream, 1, &mut pass, &mut || when);
        assert!(matches!(left, Ok(Left::More)));
        assert_eq!(bank.coming, Some(if micros == 4000 { when } else { at }));
        if bank.dry == Some(when) {
            dry.push(micros);
        }
    }
    assert_eq!(dry, [2400, 2700, 3000], "late from 1200 on");
}

#[test]
fn two_banks_trade_their_bytes_and_the_held_part_goes_with_them() {
    let (at, ms) = (Instant::now(), Duration::from_millis(1));
    let (part, whole) = (frame(ONE, 1, b"front"), frame(ONE, 2, b"held"));
    let mut own = Receive::open(3 * (HEADER + 8)).unwrap();
    let mut other = Receive::open(2 * HEADER + 8).unwrap();
    own.reset(&part[..HEAD + 1]);
    own.coming = Some(at);
    let mut stream = Script::default();
    stream.0.borrow_mut().sent.extend(&whole);
    let mut clock = [at, at + ms].into_iter();
    let read = other.fill(&mut stream, 1, &mut pass(at + ms), &mut || {
        clock.next().unwrap()
    });
    assert!(matches!(read, Ok(Left::More)));
    own.exchange(&mut other);
    assert_eq!((own.all(), own.due()), (&whole[..], &[][..]));
    assert_eq!((other.all(), other.due()), (&part[..48], &part[..48]));
    assert_eq!((own.seen, other.seen), (Some(at + ms), None));
    assert_eq!((own.coming, other.coming), (None, None));
    own.release(at + 2 * ms);
    assert_eq!(own.due(), whole);
    // The late byte starts behind a prefix in the long bank, but at zero when it leaves.
    own.reset(&part[..1]);
    other.reset(&[]);
    let cutoff = at + 3 * ms;
    let mut clock = [at + 2 * ms, cutoff].into_iter();
    let mut now = || clock.next().unwrap();
    let late = other.fill(&mut &whole[..1], 0, &mut pass(cutoff), &mut now);
    assert!(matches!(late, Ok(Left::More)));
    own.exchange(&mut other);
    own.exchange(&mut other);
    assert!(other.due().is_empty(), "the old route's byte was late");
    other.release(cutoff + ms);
    assert_eq!(other.due(), &whole[..1]);
}

/// Each bank has three full reads of its stream, a third of the bound of 1 ms apart, and from the
/// exchange on those of the other's. Reads of two streams are no row, so the bound of each new one
/// ends at the first full read that is a bound behind its own first, at 2004 us and not at 1002.
#[test]
fn a_row_of_full_reads_begins_anew_on_both_banks_of_an_exchange() {
    let (at, us) = (Instant::now(), Duration::from_micros(1));
    let [mut own, mut other] = [3, 2].map(|n| Receive::open(n * (HEADER + 8)).unwrap());
    let mut dry = [Vec::new(), Vec::new()];
    for micros in (0..=2004).step_by(334) {
        let when = at + us * micros;
        if micros == 1002 {
            own.exchange(&mut other);
        }
        for (bank, dry) in [&mut own, &mut other].into_iter().zip(&mut dry) {
            let mut stream = &[0; HEADER][..];
            let left = bank.fill(&mut stream, 0, &mut pass(when + us), &mut || when);
            assert!(matches!(left, Ok(Left::More)) && stream.len() == 1);
            bank.start += bank.all().len();
            if bank.dry == Some(when) {
                dry.push(micros);
            }
        }
    }
    assert_eq!(dry, [[2004], [2004]], "the route's bank, and the other");
}

#[test]
fn a_queue_keeps_its_order_and_its_bytes_around_its_end() {
    let span = HEADER + 8;
    let mut queue = SendQueue {
        bytes: vec![0; 2 * span],
        entries: vec![Entry::default(); 2],
        span,
        first: 0,
        count: 0,
        sent: 0,
    };
    let bodies = [&b"a"[..], b"12345678", b"", b"last"];
    let push = |queue: &mut SendQueue, serial: u64| {
        let (id, body) = (FrameId { run: RUN, serial }, bodies[serial as usize - 1]);
        queue.push(serial, format(LOCAL).header(FAMILY, id, body), body);
    };
    push(&mut queue, 1);
    for serial in 1..=3 {
        assert!(!queue.full());
        let before = crate::instrument::allocations();
        push(&mut queue, serial + 1);
        assert_eq!(crate::instrument::allocations(), before);
        assert!(queue.full());
        assert_eq!(
            queue.head(),
            frame(LOCAL, serial, bodies[serial as usize - 1])
        );
        queue.sent = 5;
        queue.pop();
        assert_eq!((queue.count, queue.sent), (1, 0));
    }
    assert_eq!(queue.head(), frame(LOCAL, 4, b"last"));
}

/// The first write takes five bytes of the ask, and later one takes five of an answer.
#[test]
fn a_control_that_is_half_written_ends_ahead_of_any_other_and_no_ask_is_answered_twice() {
    let mut stream = Script::default();
    stream.0.borrow_mut().takes = [Some(5), Some(0), Some(99), Some(99), Some(5)].into();
    let mut control = Control {
        ask: Some(Ask(3)),
        ..Control::default()
    };
    control.reply(Ask(9));
    let flush = |control: &mut Control, stream: &mut Script| {
        let whole: Result<Option<bool>, Fault> = control.flush(stream, format(LOCAL));
        whole.unwrap()
    };
    let asked: [Option<bool>; 4] = std::array::from_fn(|_| flush(&mut control, &mut stream));
    assert_eq!(
        asked,
        [None, None, Some(true), Some(false)],
        "the ask, and the answer"
    );
    for old in [9, 8] {
        control.reply(Ask(old));
        assert!(!control.pending(), "ask {old} has its answer");
    }
    control.reply(Ask(10));
    assert!(control.pending() && flush(&mut control, &mut stream).is_none());
    control.reply(Ask(11));
    let whole = flush(&mut control, &mut stream);
    assert_eq!((whole, control.pending()), (Some(false), false));
    // An ask that is booked behind five bytes of an answer waits for the rest of them.
    stream.0.borrow_mut().takes = [Some(5)].into();
    control.reply(Ask(12));
    assert!(flush(&mut control, &mut stream).is_none());
    control.ask = Some(Ask(4));
    let asked: [bool; 2] = std::array::from_fn(|_| flush(&mut control, &mut stream) == Some(true));
    assert_eq!(asked, [false, true], "the answer ends ahead of the ask");
    let sent = [
        question(LOCAL, 3),
        answer(LOCAL, 9),
        answer(LOCAL, 10),
        answer(LOCAL, 12),
        question(LOCAL, 4),
    ];
    assert_eq!(stream.0.borrow().got, sent.concat());
}
