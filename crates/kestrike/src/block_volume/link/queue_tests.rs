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
        let whole: Result<bool, Fault> = control.flush(stream, format(LOCAL));
        whole.unwrap()
    };
    let asked: [bool; 4] = std::array::from_fn(|_| flush(&mut control, &mut stream));
    assert_eq!(asked, [false, false, true, false], "the ask, once whole");
    for old in [9, 8] {
        control.reply(Ask(old));
        assert!(!control.pending(), "ask {old} has its answer");
    }
    control.reply(Ask(10));
    assert!(control.pending() && !flush(&mut control, &mut stream));
    control.reply(Ask(11));
    assert!(!flush(&mut control, &mut stream) && !control.pending());
    // An ask that is booked behind five bytes of an answer waits for the rest of them.
    stream.0.borrow_mut().takes = [Some(5)].into();
    control.reply(Ask(12));
    assert!(!flush(&mut control, &mut stream));
    control.ask = Some(Ask(4));
    let asked: [bool; 2] = std::array::from_fn(|_| flush(&mut control, &mut stream));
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
