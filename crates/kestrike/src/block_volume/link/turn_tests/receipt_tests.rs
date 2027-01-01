//! What the caller hears of whole frames, of its places and of names: frames in the order in
//! which reads brought them whole, none that has no place, and a packet's name ahead of its write.
//!
//! A [`Line`] is the stream under the link. It notes each frame of a caller at the read that
//! brings its last byte, so the order of receipt comes from outside the link.

use super::super::route_tests::Dice;
use super::*;
use std::collections::VecDeque;
use std::process::{Command, Stdio};
use std::rc::Rc;

/// The sending seat and the serial of a caller's frame.
type Name = (Seat, u64);
type Receipts = Rc<RefCell<Vec<Name>>>;
type Shared = Rc<RefCell<Inbox>>;

/// One connection of a peer: what it sent and the link has not read, and what the link did to it.
#[derive(Default)]
struct Inbox {
    bytes: VecDeque<u8>,
    /// Where each caller's frame ends, counted from the first byte of the connection.
    ends: VecDeque<(usize, u64)>,
    read: usize,
    /// No byte is there yet.
    shut: bool,
    /// The most bytes that a read brings, however many are there.
    most: Option<usize>,
    /// The next read finds this connection as it is, and then the bytes of these are there.
    opens: Vec<Shared>,
    closed: bool,
    broken: bool,
    /// The link has answered the peer's ask here.
    answered: bool,
    /// The bytes that still find room, where that is bounded, and the family of each write.
    room: Option<usize>,
    wrote: Vec<[u8; 4]>,
    /// Reads that the link made here, and whether it has closed its end.
    calls: usize,
    gone: bool,
}

impl Inbox {
    fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }

    fn send(&mut self, serial: u64, frame: &[u8]) {
        self.put(frame);
        self.ends.push_back((self.read + self.bytes.len(), serial));
    }
}

struct Line {
    from: Seat,
    inbox: Shared,
    receipts: Receipts,
}

impl Read for Line {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let mut inbox = self.inbox.borrow_mut();
        inbox.calls += 1;
        let there = if inbox.shut { 0 } else { inbox.bytes.len() };
        let n = there.min(dst.len()).min(inbox.most.unwrap_or(usize::MAX));
        for (to, byte) in dst.iter_mut().zip(inbox.bytes.drain(..n)) {
            *to = byte;
        }
        inbox.read += n;
        while let Some(&(end, serial)) = inbox.ends.front()
            && end <= inbox.read
        {
            self.receipts.borrow_mut().push((self.from, serial));
            inbox.ends.pop_front();
        }
        let blocks = n == 0 && (inbox.shut || !inbox.closed);
        while let Some(other) = inbox.opens.pop() {
            if Rc::ptr_eq(&other, &self.inbox) {
                inbox.shut = false;
            } else {
                other.borrow_mut().shut = false;
            }
        }
        if blocks {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(n)
    }
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.write_vectored(&[IoSlice::new(bytes)])
    }

    fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
        let mut inbox = self.inbox.borrow_mut();
        if inbox.broken {
            return Err(ErrorKind::BrokenPipe.into());
        }
        let whole = parts.iter().map(|part| part.len()).sum();
        if let Some(room) = &mut inbox.room {
            let Some(left) = room.checked_sub(whole) else {
                return Err(ErrorKind::WouldBlock.into());
            };
            *room = left;
            let family = parts[0][4..8].try_into().unwrap();
            inbox.wrote.push(family);
        }
        match &parts[0][4..8] {
            b"KSLQ" => {
                let serial = u64::from_le_bytes(parts[0][35..43].try_into().unwrap());
                let proof = unmeasured(|| answer(self.from, serial));
                inbox.put(&proof);
            }
            b"KSLA" => inbox.answered = true,
            _ => (),
        }
        Ok(whole)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Line {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.inbox.borrow_mut().gone = true;
    }
}

/// A connection with room for all that a case sends, so that only the link could allocate.
fn line(from: Seat, receipts: &Receipts) -> (Shared, Line) {
    let inbox = Rc::new(RefCell::new(Inbox {
        bytes: VecDeque::with_capacity(1 << 13),
        ends: VecDeque::with_capacity(1 << 8),
        ..Inbox::default()
    }));
    let line = Line {
        from,
        inbox: inbox.clone(),
        receipts: receipts.clone(),
    };
    (inbox, line)
}

fn receipts() -> Receipts {
    Rc::new(RefCell::new(Vec::with_capacity(1 << 10)))
}

/// A turn under a clock that stands still.
fn turn_at(link: &mut Caller<impl Stream>, at: Instant, hear: impl FnMut(Event<'_>)) -> Turn {
    link.turn(at + Duration::from_millis(1), || at, hear)
}

/// Gives each of `seats` a proved route.
fn routes<const N: usize>(
    link: &mut Caller<Line>,
    seats: [Seat; N],
    receipts: &Receipts,
    at: Instant,
) -> [Shared; N] {
    let inboxes = seats.map(|seat| {
        let (inbox, line) = line(seat, receipts);
        link.attach(seat, line, at).unwrap();
        inbox
    });
    for _ in 0..2 {
        turn_at(link, at, |_| {});
    }
    inboxes
}

/// B sends one frame more than `frames_per_turn` in one write, and one read brings them. The last
/// names B's new and empty life. C's vote, on which the caller could count B's older word, comes
/// whole behind them. B has the lower and then the higher seat.
#[test]
fn a_vote_waits_behind_the_new_life_that_came_whole_ahead_of_it() {
    let mut cost = 0;
    for (b, c) in [(ONE, TWO), (TWO, ONE)] {
        let (at, receipts) = (Instant::now(), receipts());
        let mut link = open(&[ONE, TWO], 2);
        let [from_b, from_c] = routes(&mut link, [b, c], &receipts, at);
        from_c.borrow_mut().shut = true;
        from_c.borrow_mut().send(21, &frame(c, 21, b"vote"));
        from_b.borrow_mut().opens.push(from_c);
        for (serial, body) in [(11, &b"proof"[..]), (12, b"proof"), (13, b"new life")] {
            from_b.borrow_mut().send(serial, &frame(b, serial, body));
        }
        let mut heard = Vec::with_capacity(4);
        let before = allocations();
        for _ in 0..3 {
            turn_at(&mut link, at, |event| {
                if let Event::Packet(p) = event {
                    heard.push((p.from, p.id.serial));
                }
            });
        }
        cost += allocations() - before;
        assert_eq!(
            *receipts.borrow(),
            [(b, 11), (b, 12), (b, 13), (c, 21)],
            "one read brings the three frames of B, and C's comes behind it"
        );
        assert_eq!(
            heard,
            *receipts.borrow(),
            "each frame is heard behind those that came whole ahead of it, with B at {b:?}"
        );
    }
    assert_eq!(cost, 0);
}

/// The lower seat has moved to its new dial. Its last two frames on the old one arrive right behind
/// this end's read of it, and ahead of the read that brings the first frame on the new one. That
/// one moves the route, and the caller has a place for one of the two. The other stays there to
/// be read in the next turn.
#[test]
fn a_route_that_is_replaced_is_read_out() {
    let (at, receipts) = (Instant::now(), receipts());
    let mut link = open_as(TWO, &[ONE], 2);
    let [old] = routes(&mut link, [ONE], &receipts, at);
    let (new, line) = line(ONE, &receipts);
    link.attach(ONE, line, at).unwrap();
    turn_at(&mut link, at, |_| {});
    for serial in [1, 2] {
        old.borrow_mut().send(serial, &frame(ONE, serial, b"last"));
    }
    new.borrow_mut().send(3, &frame(ONE, 3, b"first"));
    for inbox in [&old, &new] {
        inbox.borrow_mut().shut = true;
        old.borrow_mut().opens.push(inbox.clone());
    }
    let mut told = Vec::new();
    for _ in 0..3 {
        assert!(link.room(ONE, 2));
        turn_at(&mut link, at, |event| match event {
            Event::Packet(p) => told.push(p.id.serial),
            Event::Promoted(..) => told.push(0),
            _ => (),
        });
    }
    assert_eq!(told, [3, 0, 1, 2], "the route, and all frames");
    assert_eq!(*receipts.borrow(), [3, 1, 2].map(|serial| (ONE, serial)));
}

/// The higher seat's new dial is shown and waits for the end of the route. A read of the route
/// falls behind the cutoff, and the route's write fails in that turn.
#[test]
fn a_shown_dial_waits_behind_a_frame_that_a_cutoff_holds_back() {
    let (at, receipts) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(1);
    let mut link = open(&[ONE], 2);
    let [old] = routes(&mut link, [ONE], &receipts, at);
    let (_new, line) = line(ONE, &receipts);
    link.attach(ONE, line, at).unwrap();
    for _ in 0..2 {
        turn_at(&mut link, at, |_| {});
    }
    old.borrow_mut().send(1, &frame(ONE, 1, b"last"));
    old.borrow_mut().broken = true;
    link.queue(ONE, b"own").unwrap();
    let mut told = Vec::new();
    for cutoff in [edge, edge + Duration::from_millis(1)] {
        let now = || {
            if receipts.borrow().is_empty() {
                at
            } else {
                edge
            }
        };
        link.turn(cutoff, now, |event| match event {
            Event::Packet(p) => told.push(p.id.serial),
            Event::Promoted(..) => told.push(0),
            _ => (),
        });
    }
    assert_eq!(told, [1, 0], "the frame, and then the route");
}

/// A length over the limit comes behind the route's last frame, with more bytes than the dial's bank
/// has room for. The frame uses the time of the turn, and the route's write fails in it. The length
/// is told in the next turn, and then the dial has the route.
#[test]
fn a_shown_dial_waits_behind_a_length_over_the_limit() {
    let (at, receipts) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(1);
    let mut link = open(&[ONE], 4);
    let [old] = routes(&mut link, [ONE], &receipts, at);
    let (_new, line) = line(ONE, &receipts);
    link.attach(ONE, line, at).unwrap();
    for _ in 0..2 {
        turn_at(&mut link, at, |_| {});
    }
    old.borrow_mut().send(1, &frame(ONE, 1, b"last"));
    old.borrow_mut().put(&[9; 200]);
    old.borrow_mut().broken = true;
    link.queue(ONE, b"own").unwrap();
    let (mut told, clock) = (Vec::new(), Cell::new(at));
    for cutoff in [edge, edge + Duration::from_millis(1)] {
        link.turn(
            cutoff,
            || clock.get(),
            |event| match event {
                Event::Packet(p) => {
                    clock.set(edge);
                    told.push(p.id.serial);
                }
                Event::Rejected(ONE, Reject::OverLimit) => told.push(9),
                Event::Promoted(..) => told.push(0),
                _ => (),
            },
        );
    }
    assert_eq!(told, [1, 9, 0]);
}

/// The same dial has a frame of its own that the cutoff holds back, with an ask behind it, and all
/// but one byte of a frame is here from the route. The two do not fit into one bank, so the dial
/// takes the route behind its frame. The last byte is still read on the old path.
#[test]
fn a_shown_dial_takes_the_route_behind_its_own_held_frame() {
    let (at, receipts) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(1);
    let mut link = open(&[ONE], 1);
    let [old] = routes(&mut link, [ONE], &receipts, at);
    let (new, line) = line(ONE, &receipts);
    link.attach(ONE, line, at).unwrap();
    for _ in 0..2 {
        turn_at(&mut link, at, |_| {});
    }
    let last = frame(ONE, 1, b"the last");
    old.borrow_mut().put(&last[..HEAD + 7]);
    old.borrow_mut().broken = true;
    new.borrow_mut().send(2, &frame(ONE, 2, b"the next"));
    new.borrow_mut().put(&question(ONE, 3));
    link.queue(ONE, b"own").unwrap();
    let mut told = Vec::new();
    for cutoff in [edge, edge + Duration::from_millis(1)] {
        let now = || {
            if receipts.borrow().is_empty() {
                at
            } else {
                edge
            }
        };
        link.turn(cutoff, now, |event| match event {
            Event::Packet(p) => told.push(p.id.serial),
            Event::Promoted(..) => told.push(0),
            _ => (),
        });
        if cutoff == edge {
            old.borrow_mut().send(1, &last[HEAD + 7..]);
        }
    }
    assert_eq!(told, [2, 1, 0]);
}

/// A frame that does not fit comes in one read with the answer that shows its connection, and one
/// that fits behind it. The first is rejected alone.
#[test]
fn a_misfit_behind_the_answer_does_not_end_a_shown_connection() {
    let at = Instant::now();
    let bytes = [answer(ONE, 1).to_vec(), frame(TWO, 2, b"")].concat();
    let sound = frame(ONE, 3, b"sound");
    let steps = [In::Pending, In::Bytes(&bytes), In::Bytes(&sound)];
    let (out, writes) = (RefCell::new(Vec::new()), [Ok(99)]);
    let mut link = open(&[ONE], 2);
    let tape = Tape::new(&steps).writing(&writes, &out);
    link.attach(ONE, tape, at).unwrap();
    let mut told = Vec::new();
    for _ in 0..3 {
        turn_at(&mut link, at, |event| told.push(format!("{event:?}")));
    }
    assert_eq!(told.len(), 3, "{told:?}");
    assert_eq!(
        told[..2],
        ["Promoted(Seat(1), 24898)", "Rejected(Seat(1), Seat)"]
    );
    assert!(told[2].starts_with("Packet(") && told[2].contains("serial: 3"));
}

/// What the caller hears.
struct Told {
    heard: Vec<Name>,
    ended: usize,
    unsent: usize,
    sent: usize,
}

impl Told {
    fn new() -> Self {
        Self {
            heard: Vec::with_capacity(1 << 8),
            ended: 0,
            unsent: 0,
            sent: 0,
        }
    }

    fn note(&mut self, event: Event<'_>) {
        match event {
            Event::Packet(p) => self.heard.push((p.from, p.id.serial)),
            Event::SendsEnd(..) | Event::CandidateSendsEnd(..) => self.ended += 1,
            Event::NotSent(..) => self.unsent += 1,
            Event::Sent(_) => self.sent += 1,
            _ => (),
        }
    }

    fn of(&self, seat: Seat) -> Vec<u64> {
        self.heard
            .iter()
            .filter_map(|(from, serial)| (*from == seat).then_some(*serial))
            .collect()
    }
}

/// B has two places and sends five frames. The other three wait for longer than each bound of the
/// link, while C and D go on. B's connection then breaks under a write of this end, and B dials
/// anew. As its places come free one at a time, the two connections have them in turn, and all is
/// heard once.
#[test]
fn a_peer_without_a_place_waits_alone_and_loses_nothing() {
    let (half, ms) = (
        Duration::from_millis(OWED_MS.get().into()) / 2,
        Duration::from_millis(1),
    );
    let cost = Cell::new(0);
    for (b, c, d) in [(ONE, TWO, THREE), (THREE, ONE, TWO)] {
        let receipts = receipts();
        let mut link = open(&[ONE, TWO, THREE], 2);
        let since = Instant::now();
        let mut now = since;
        let [from_b, from_c, from_d] = routes(&mut link, [b, c, d], &receipts, now);
        for serial in 1..=5 {
            from_b.borrow_mut().send(serial, &frame(b, serial, b"b"));
        }
        let mut told = Told::new();
        let mut others = 20;
        // The time given goes by, C and D send a frame each, and a turn takes them. Gives the
        // number of B's frames that came, and whether the link asks for a dial to B.
        let mut step = |link: &mut Caller<Line>, told: &mut Told, time, places: Option<usize>| {
            others += 1;
            for (inbox, seat) in [(&from_c, c), (&from_d, d)] {
                let frame = frame(seat, others, b"o");
                inbox.borrow_mut().send(others, &frame);
            }
            now += time;
            let first = told.heard.len();
            let before = allocations();
            assert!(places.is_none_or(|places| link.room(b, places)));
            let turn = turn_at(link, now, |event| told.note(event));
            cost.set(cost.get() + allocations() - before);
            let new = &told.heard[first..];
            assert!(
                [c, d].iter().all(|seat| new.contains(&(*seat, others))),
                "a peer that has a place is heard in each turn"
            );
            (new.len() - 2, turn.dial.contains(b))
        };
        assert_eq!(step(&mut link, &mut told, ms, Some(2)), (2, false));
        link.queue(b, b"beat").unwrap();
        for _ in 0..6 {
            assert_eq!(
                step(&mut link, &mut told, half, None),
                (0, false),
                "without a place no frame comes, and a silence that B did not choose asks for no dial"
            );
        }
        assert_eq!(
            (told.sent, told.ended),
            (1, 0),
            "what goes to B goes on, and its connection stands"
        );
        from_b.borrow_mut().closed = true;
        from_b.borrow_mut().broken = true;
        link.queue(b, b"beat").unwrap();
        assert_eq!(step(&mut link, &mut told, half, None), (0, true));
        assert_eq!(
            (told.sent, told.ended, told.unsent),
            (1, 1, 1),
            "the end of the path and its unsent frame come back at once"
        );
        let (again, line) = line(b, &receipts);
        again.borrow_mut().send(6, &beat(b, 6, b"b"));
        link.attach(b, line, since + 8 * half).unwrap();
        for _ in 0..6 {
            assert_eq!(step(&mut link, &mut told, half, None).0, 0);
        }
        for _ in 0..8 {
            let (came, _) = step(&mut link, &mut told, ms, Some(1));
            assert!(came <= 1, "no frame comes without a place");
        }
        assert_eq!(told.ended, 1, "the new connection was not given up");
        again.borrow_mut().send(7, &frame(b, 7, b"b"));
        assert_eq!(step(&mut link, &mut told, ms, Some(1)), (1, false));
        link.queue(b, b"beat").unwrap();
        step(&mut link, &mut told, ms, Some(1));
        assert_eq!(told.sent, 2, "the new connection has the route");
        assert_eq!(
            told.of(b),
            [1, 2, 3, 6, 4, 5, 7],
            "each connection in its order, and once"
        );
        assert_eq!(told.heard, *receipts.borrow());
    }
    assert_eq!(cost.get(), 0);
}

/// The same over the kernel's own connections: B ends with bytes of this end unread, so the next
/// write to it fails, while three of its frames wait for a place.
#[test]
fn the_last_words_of_a_peer_that_ended_wait_in_the_kernel_for_a_place() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let connect = |link: &mut Caller, first: &[u8]| {
        let mut remote = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        remote
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        remote.write_all(first).unwrap();
        let (stream, _) = listener.accept().unwrap();
        link.attach(ONE, stream, Instant::now()).unwrap();
        turn(link, |event| {
            assert!(!matches!(event, Event::Packet(_)), "no place is free");
        });
        let mut ask = [0; HEAD];
        remote.read_exact(&mut ask).unwrap();
        let serial = u64::from_le_bytes(ask[35..43].try_into().unwrap());
        remote.write_all(&answer(ONE, serial)).unwrap();
        remote
    };
    // A bound that no stall of this host outlasts.
    let limits = Limits {
        owed_ms: NonZeroU32::new(60_000).unwrap(),
        ..limits(2)
    };
    let mut budget = EngineBudget::unlimited();
    let link = Link::open(VOLUME, LOCAL, RUN, &[ONE], limits, &mut budget).unwrap();
    let mut link = Caller {
        link,
        free: Vec::new(),
        places: 0,
    };
    let mut told = Told::new();
    let until = Instant::now() + Duration::from_secs(20);
    let hear = |link: &mut Caller, told: &mut Told, frames: usize| {
        while told.heard.len() != frames {
            assert!(Instant::now() < until, "heard {:?}", told.heard);
            assert!(link.room(ONE, frames - told.heard.len()));
            turn(link, |event| told.note(event));
            std::thread::yield_now();
        }
    };
    let mut remote = connect(&mut link, b"");
    for serial in 1..=5 {
        remote.write_all(&frame(ONE, serial, b"b")).unwrap();
    }
    hear(&mut link, &mut told, 2);
    link.send_now(ONE, b"unread", |_| {}).unwrap();
    remote.read_exact(&mut [0]).unwrap();
    drop(remote);
    while link
        .send_now(ONE, b"lost", |event| told.note(event))
        .is_ok()
    {
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
    assert_eq!(told.ended, 1);
    let _remote = connect(&mut link, &beat(ONE, 6, b"b"));
    for frames in 3..=6 {
        hear(&mut link, &mut told, frames);
    }
    assert_eq!(told.of(ONE), [1, 2, 3, 6, 4, 5], "the two in turn");
}

/// A cutoff holds a frame of C back, and nothing is read ahead of the next one, which comes late.
/// In that time B's last frame and its new connection wait for a place and then have one, for
/// longer than each bound of the link, and the link's write on the old connection fails.
#[test]
fn a_wait_for_a_place_outlasts_turns_that_read_nothing() {
    let (at, receipts) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(1);
    let clock = Cell::new(at);
    let mut link = open(&[ONE, TWO], 2);
    let [from_b, from_c] = routes(&mut link, [ONE, TWO], &receipts, at);
    let mut told = Told::new();
    let mut turn = |link: &mut Caller<Line>, cutoff| {
        let now = || {
            clock.get().max(if receipts.borrow().is_empty() {
                at
            } else {
                edge
            })
        };
        let dial = link.turn(cutoff, now, |event| told.note(event)).dial;
        clock.set(now() + 2 * Duration::from_millis(OWED_MS.get().into()));
        (told.heard.clone(), told.ended, dial.contains(ONE))
    };
    from_c.borrow_mut().send(1, &frame(TWO, 1, b"late"));
    turn(&mut link, edge);
    from_b.borrow_mut().send(2, &frame(ONE, 2, b"last"));
    let (again, line) = line(ONE, &receipts);
    again.borrow_mut().send(3, &beat(ONE, 3, b"new"));
    link.attach(ONE, line, clock.get()).unwrap();
    assert!(link.room(ONE, 0));
    assert_eq!(turn(&mut link, edge), (vec![], 0, false));
    assert!(link.room(ONE, 2));
    assert_eq!(turn(&mut link, edge), (vec![], 0, false));
    from_b.borrow_mut().broken = true;
    link.queue(ONE, b"own").unwrap();
    assert!(link.room(ONE, 2));
    assert_eq!(turn(&mut link, edge), (vec![], 1, true));
    let next = clock.get() + Duration::from_millis(1);
    assert!(link.room(ONE, 2));
    assert_eq!(
        turn(&mut link, next).0,
        [(TWO, 1), (ONE, 2), (ONE, 3)],
        "the frame and the new connection are still there to read"
    );
}

/// B's beat takes the only place of a turn just ahead of the bound, with the answer behind it. The
/// next turn comes at the bound and finds the answer there, which shows the connection.
#[test]
fn an_answer_that_had_no_place_is_read_at_the_bound() {
    let (start, received) = (Instant::now(), receipts());
    let owed = Duration::from_millis(OWED_MS.get().into());
    let mut link = open(&[ONE], 2);
    let (b, stream) = line(ONE, &received);
    b.borrow_mut().shut = true;
    b.borrow_mut().send(1, &beat(ONE, 1, b"new"));
    link.attach(ONE, stream, start).unwrap();
    turn_at(&mut link, start, |_| {});
    b.borrow_mut().shut = false;
    let mut told = Told::new();
    for at in [start + owed - Duration::from_millis(1), start + owed] {
        assert!(link.room(ONE, 1));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!((told.ended, told.of(ONE)), (0, vec![1]));
    assert!(link.queue(ONE, b"own").is_ok());
}

/// The bound of 123 ms is over, and each turn's read brings one byte: of the answer to this end's
/// ask, or of the first or second frame on the route. More is there, so that read neither ends the
/// trial nor asks for a dial beside the route, and the turn makes no second one. A later read
/// brings the rest, or it finds nothing and tells of the silence. Where single bytes come for one
/// bound more, the peer counts as silent all the same. Those that an older connection of the peer
/// had brought from 100 ms before on are none of the new one's.
#[test]
fn a_read_that_brings_one_byte_does_not_tell_of_silence() {
    // When each turn comes, behind the bound, and the most bytes that its read brings.
    let rest = [(0, 1), (1, 1), (2, HEAD)];
    let nothing = [(0, 1), (1, 1), (2, 0)];
    let trickle = [(0, 1), (1, 1), (122, 1), (123, 1)];
    let cases = [
        (&rest[..], None),
        (&nothing, Some(2)),
        (&trickle, Some(123)),
    ];
    for ((turns, silent), frames) in cases.iter().flat_map(|case| [0, 1, 2].map(|n| (*case, n))) {
        let (before, received, routed) = (Instant::now(), receipts(), frames != 0);
        let start = before + Duration::from_millis(100);
        let late = start + Duration::from_millis(OWED_MS.get().into());
        let mut link = open(&[ONE], 1);
        // Brings the connection to its last frame, or to the answer, which is still unread.
        let begin = |link: &mut Caller<Line>, at| {
            let (inbox, stream) = line(ONE, &received);
            link.attach(ONE, stream, at).unwrap();
            turn_at(link, at, |_| {});
            for serial in 1..=frames {
                turn_at(link, at, |_| {});
                inbox.borrow_mut().send(serial, &frame(ONE, serial, b""));
            }
            inbox
        };
        let old = begin(&mut link, before);
        old.borrow_mut().most = Some(1);
        turn_at(&mut link, before, |_| {});
        if routed {
            old.borrow_mut().broken = true;
            assert!(link.send_now(ONE, b"", |_| {}).is_err());
        }
        let new = begin(&mut link, start);
        let (mut told, mut found) = (Told::new(), None);
        for (ms, most) in turns {
            new.borrow_mut().most = Some(*most);
            let (at, calls) = (late + Duration::from_millis(*ms), new.borrow().calls);
            let dial = turn_at(&mut link, at, |e| told.note(e)).dial;
            if told.ended != 0 || routed && dial.contains(ONE) {
                found.get_or_insert(*ms);
            } else {
                assert_eq!(new.borrow().calls, calls + 1, "one read in a turn");
            }
        }
        assert_eq!(found, silent, "{frames} frames");
        let whole = silent.is_none();
        assert_eq!(link.queue(ONE, b"").is_ok(), routed || whole);
        assert_eq!(told.of(ONE), [frames][..usize::from(routed && whole)]);
    }
}

/// Each turn, 10 ms after the one before, finds a whole frame that is not the one owed: a damaged
/// one on the route, or a sound one on a trial whose answer does not come. No read finds nothing.
/// The first comes at 10 ms. The read at 140 ms is over the bound; where each read finishes at
/// the cutoff, only the next turn, at 150 ms, can tell what that read brought. A sound frame
/// ahead of each damaged one keeps the route even though the last frame of every read is bad.
#[test]
fn frames_that_are_not_the_one_owed_do_not_put_off_the_silence() {
    for (routed, held, mixed) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (true, false, true),
    ] {
        let (start, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE], 1);
        let (b, stream) = line(ONE, &received);
        link.attach(ONE, stream, start).unwrap();
        turn_at(&mut link, start, |_| {});
        if routed {
            turn_at(&mut link, start, |_| {});
        }
        b.borrow_mut().bytes.clear();
        let mut silent = None;
        let end = if held { 150 } else { 140 };
        for ms in (10..=end).step_by(10) {
            if mixed {
                b.borrow_mut().put(&frame(ONE, ms, b""));
            }
            let from = if routed { TWO } else { ONE };
            b.borrow_mut().put(&frame(from, ms, b""));
            let (at, mut told) = (start + Duration::from_millis(ms), Told::new());
            let (edge, before) = (at + Duration::from_millis(1), b.borrow().calls);
            let clock = || {
                if held && b.borrow().calls != before {
                    edge
                } else {
                    at
                }
            };
            let dial = link.turn(edge, clock, |e| told.note(e)).dial;
            assert_eq!(
                told.of(ONE).len(),
                usize::from((!routed || mixed) && (!held || ms > 10))
            );
            if told.ended != 0 || routed && dial.contains(ONE) {
                assert!(silent.replace(ms).is_none());
            }
        }
        assert_eq!(
            silent,
            (!mixed).then_some(end),
            "routed: {routed}, held: {held}"
        );
    }
}

/// The caller has one place in each turn, and the old connection has a frame for each. The new
/// one has every second turn: its beat goes first, so that its answer is read behind the bound of
/// 123 ms, at 200 ms. It is not given up for that.
#[test]
fn a_connection_that_finds_each_place_taken_is_not_given_up() {
    let (start, receipts) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 2);
    let [old] = routes(&mut link, [ONE], &receipts, start);
    let (new, line) = line(ONE, &receipts);
    new.borrow_mut().send(9, &beat(ONE, 9, b"new"));
    link.attach(ONE, line, start).unwrap();
    let mut told = Told::new();
    for serial in 1..=5 {
        if serial < 5 {
            old.borrow_mut().send(serial, &frame(ONE, serial, b"old"));
        }
        assert!(link.room(ONE, 1));
        let at = start + Duration::from_millis(50 * serial);
        turn_at(&mut link, at, |event| told.note(event));
    }
    assert_eq!((told.of(ONE), told.ended), (vec![1, 9, 2, 3], 0));
}

/// B's new connection brings its new life right at the cutoff, and this end's ask on it fails in
/// that turn. The frame is held for the next cutoff and goes ahead of C's vote.
#[test]
fn a_trial_whose_ask_fails_keeps_what_came_whole_on_it() {
    let at = Instant::now();
    let edge = at + Duration::from_millis(1);
    let received = receipts();
    let mut link = open(&[ONE, TWO], 2);
    let [c] = routes(&mut link, [TWO], &received, at);
    let (b, stream) = line(ONE, &received);
    b.borrow_mut().send(11, &beat(ONE, 11, b"new life"));
    b.borrow_mut().broken = true;
    link.attach(ONE, stream, at).unwrap();
    assert!(link.room(ONE, 1) && link.room(TWO, 1));
    let mut told = Told::new();
    let turn = link.turn(
        edge,
        || {
            if received.borrow().is_empty() {
                at
            } else {
                edge
            }
        },
        |e| told.note(e),
    );
    let waiting = turn.waiting.contains(ONE);
    assert!(told.heard.is_empty());
    c.borrow_mut().send(21, &frame(TWO, 21, b"vote"));
    assert!(link.room(ONE, 1) && link.room(TWO, 1));
    turn_at(&mut link, edge, |e| told.note(e));
    assert_eq!(*received.borrow(), [(ONE, 11), (TWO, 21)]);
    assert_eq!(
        (waiting, told.heard),
        (true, received.borrow().clone()),
        "the frame of the ended trial waits for the cutoff, and is heard first"
    );
}

/// The higher seat's own dial is answered while the lower seat's stands, so it ends as redundant.
/// One read brings that answer and a frame behind it.
#[test]
fn a_frame_behind_a_redundant_answer_is_heard() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open_as(TWO, &[ONE], 2);
    let [_old] = routes(&mut link, [ONE], &received, at);
    let (new, stream) = line(ONE, &received);
    let dial = link.dialled(ONE, stream, b"dial", at).unwrap();
    turn_at(&mut link, at, |_| {});
    new.borrow_mut().put(&answer(ONE, dial.id.serial));
    new.borrow_mut().send(31, &frame(ONE, 31, b"news"));
    assert!(link.room(ONE, 2));
    let mut told = Told::new();
    let mut receipt_at_end = None;
    turn_at(&mut link, at, |e| {
        if matches!(e, Event::CandidateSendsEnd(ONE, Fault::Superseded)) {
            receipt_at_end = received.borrow().last().copied();
        }
        told.note(e);
    });
    assert_eq!(receipt_at_end, Some((ONE, 31)));
    assert_eq!(*received.borrow(), [(ONE, 31)]);
    assert_eq!((told.ended, told.of(ONE)), (1, vec![31]));
}

/// A frame that does not fit ends a trial. Where its seal holds, its length does too, so the frame
/// that one read brought behind it is known to be whole and is heard. Where the seal fails, no
/// boundary behind it is known.
#[test]
fn a_frame_behind_a_misfit_on_a_trial_is_heard_and_behind_a_failed_seal_is_not() {
    let mut damaged = frame(ONE, 3, b"");
    damaged[HEAD - 1] ^= 1;
    for (bad, why, behind) in [
        (frame(TWO, 3, b""), Reject::Seat, vec![4]),
        (damaged, Reject::Seal, vec![]),
    ] {
        let (at, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE], 2);
        let (new, stream) = line(ONE, &received);
        new.borrow_mut().put(&bad);
        new.borrow_mut().send(4, &beat(ONE, 4, b""));
        link.attach(ONE, stream, at).unwrap();
        let (mut rejects, mut told) = (Vec::new(), Told::new());
        turn_at(&mut link, at, |e| match e {
            Event::Rejected(ONE, why) => rejects.push(why),
            e => told.note(e),
        });
        assert_eq!(*received.borrow(), [(ONE, 4)]);
        assert_eq!((rejects, told.ended, told.of(ONE)), (vec![why], 1, behind));
    }
}

/// The first connection of a peer finds no place for two bounds, with its beat and its answer
/// there to read. The next turn with places hears it and proves it.
#[test]
fn a_wait_for_a_place_costs_a_trial_no_time() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 2);
    let (b, stream) = line(ONE, &received);
    b.borrow_mut().send(41, &beat(ONE, 41, b"wait"));
    link.attach(ONE, stream, at).unwrap();
    let mut told = Told::new();
    assert!(link.room(ONE, 0));
    turn_at(&mut link, at, |e| told.note(e));
    assert!(received.borrow().is_empty());
    let back = at + 2 * Duration::from_millis(OWED_MS.get().into());
    assert!(link.room(ONE, 2));
    turn_at(&mut link, back, |e| told.note(e));
    assert_eq!((told.ended, told.of(ONE)), (0, vec![41]));
    assert!(link.queue(ONE, b"alive").is_ok());
}

/// The peer asks on the route in three turns, and the first time this end asks back. Its stream finds
/// no room in the first turn and takes all from the second on. The ask and the newest answer go
/// ahead of the frames of the caller, those that wait and those that it sends at once, and one that
/// waits goes out behind the controls of each turn.
#[test]
fn a_control_that_waits_goes_ahead_of_each_frame_and_holds_up_none_behind_it() {
    let at = Instant::now();
    let asks = [9, 10, 11].map(|serial| question(ONE, serial));
    let input = asks.each_ref().map(|ask| In::Bytes(ask));
    let writes: Vec<_> = [Err(ErrorKind::WouldBlock.into())]
        .into_iter()
        .chain([99; 7].map(Ok))
        .collect();
    let out = RefCell::new(Vec::new());
    let mut link = open(&[ONE], 2);
    routed_at(&mut link, ONE, Tape::new(&input).writing(&writes, &out), at);
    let waiting = [b"first", b"later"].map(|body| link.queue(ONE, body).unwrap().id.serial);
    turn_at(&mut link, at, |e| panic!("{e:?}"));
    let refused = link.send_now(ONE, b"at once", named);
    assert!(matches!(
        refused,
        Err(NowError::Dropped(_, Unsent::InProgress))
    ));
    assert!(out.borrow().is_empty(), "the next room is the ask's");
    let mut sent = Vec::new();
    for _ in 0..2 {
        turn_at(&mut link, at, |e| match e {
            Event::Sent(ticket) => sent.push(ticket.id.serial),
            e => panic!("{e:?}"),
        });
    }
    assert_eq!(sent, waiting);
    let last = link.send_now(ONE, b"at once", named).unwrap().id.serial;
    let ask = waiting[1] + 1;
    let wanted = [
        &question(LOCAL, ask)[..],
        &answer(LOCAL, 10),
        &frame(LOCAL, waiting[0], b"first"),
        &answer(LOCAL, 11),
        &frame(LOCAL, waiting[1], b"later"),
        &frame(LOCAL, last, b"at once"),
    ];
    assert_eq!(*out.borrow(), wanted.concat());
}

/// The peer asks anew ahead of each turn, and this end asks back. The stream has room for 47 bytes in
/// a turn: one control, or one frame without a body. Two such frames wait at all times. Of each three
/// windows the ask has the first, the newest answer the second and a frame the third, so none of the
/// three waits for longer than two windows. A send at once would take the room of the frame that waits
/// in the queue, and comes back as long as a control waits too.
#[test]
fn a_peer_that_asks_without_end_leaves_each_third_window_to_a_frame() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 2);
    let [b] = routes(&mut link, [ONE], &received, at);
    let mut sent = 0;
    for window in 1..=63 {
        while link.queue(ONE, b"").is_ok() {}
        b.borrow_mut().room = Some(0);
        b.borrow_mut().put(&question(ONE, 10 + window));
        turn_at(&mut link, at, |e| panic!("{e:?}"));
        b.borrow_mut().room = Some(HEAD);
        let now = link.send_now(ONE, b"", |_| {});
        assert!(matches!(now, Err(NowError::Dropped(_, Unsent::InProgress))));
        turn_at(&mut link, at, |e| {
            sent += usize::from(matches!(e, Event::Sent(_)))
        });
    }
    assert_eq!(b.borrow().wrote, [*b"KSLQ", *b"KSLA", *b"KSLK"].repeat(21));
    assert_eq!(sent, 21);
}

/// The peer asks at the start of each bound of 12 slots, and this end asks back. The stream takes a frame
/// whole or not at all, and has room for 149 bytes in each bound: an ask, an answer and a frame with the
/// longest body, which is 8 bytes here. The room comes in the seventh slot, or 12 and 13 bytes in each
/// one. So each bound carries the ask, then the answer, and one frame, and has nothing left. A frame waits
/// in the queue, or one is offered at once in each slot, or two are, by turns, until each went, which takes
/// two bounds. An offer that came back and is given up changes nothing: an answer that goes ahead of the ask
/// makes the peer ask anew. The caller offers ahead of each turn or behind it. With 51 bytes more no kind
/// goes less often.
#[test]
fn a_bound_with_room_for_one_of_each_carries_one_of_each() {
    const ROOM: usize = 47 + 47 + 47 + 8;
    let offers = ["queued", "at once", "by turns", "given up"];
    for (name, n) in offers
        .into_iter()
        .flat_map(|name| (0..8).map(move |n| (name, n)))
    {
        // The frames at once, whether each is offered again behind its going and behind a control that
        // waits, and the frames of the first bound, the second one and each later one.
        let (mut waits, again, frames) = match name {
            "queued" => (vec![], [false; 2], [1; 3]),
            "at once" => (vec![b"the body"], [true; 2], [1; 3]),
            "by turns" => (vec![b"1st body", b"2nd body"], [false, true], [1, 1, 0]),
            _ => (vec![b"the body"], [false; 2], [0; 3]),
        };
        let (room, ahead, spread) = (ROOM + n / 4 * 51, n & 1 != 0, n & 2 != 0);
        let (start, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE], 2);
        let [b] = routes(&mut link, [ONE], &received, start);
        b.borrow_mut().room = Some(0);
        let mut offer = |link: &mut Caller<Line>| {
            while name == "queued" && link.queue(ONE, b"the body").is_ok() {}
            waits.reverse();
            waits.retain(|body| match link.send_now(ONE, *body, |_| {}) {
                Ok(_) => again[0],
                Err(NowError::Dropped(_, Unsent::InProgress)) => again[1],
                Err(_) => true,
            });
        };
        for bound in 0..32 {
            b.borrow_mut().put(&question(ONE, 10 + bound));
            for slot in 0..12 {
                let more = match spread {
                    true => room * (slot + 1) / 12 - room * slot / 12,
                    false => room * usize::from(slot == 6),
                };
                *b.borrow_mut().room.as_mut().unwrap() += more;
                if ahead {
                    offer(&mut link);
                }
                let at = start + Duration::from_millis(120 * bound + 10 * slot as u64);
                turn_at(&mut link, at, |_| {});
                if !ahead {
                    offer(&mut link);
                }
            }
            let wrote = std::mem::take(&mut b.borrow_mut().wrote);
            let controls = wrote.iter().filter(|kind| *kind != b"KSLK");
            assert_eq!(
                Vec::from_iter(controls),
                [b"KSLQ", b"KSLA"],
                "{name}, {n}, {bound}"
            );
            let (went, least) = (wrote.len() - 2, frames[2.min(bound as usize)]);
            let right = went == least || room > ROOM && went > least;
            assert!(right, "{name}, {n}, bound {bound}: {wrote:?}");
        }
    }
}

/// One byte of the answer to this end's ask is read. For 369 ms the caller has no place, and then one
/// byte more is read. Nobody looked in between, so the peer was not silent for the bound of 123 ms.
#[test]
fn a_gap_between_two_reads_is_no_silence() {
    let (start, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 1);
    let [b] = routes(&mut link, [ONE], &received, start);
    b.borrow_mut().put(&question(ONE, 9));
    turn_at(&mut link, start, |_| {});
    b.borrow_mut().most = Some(1);
    for ms in 1..=370 {
        assert!(link.room(ONE, usize::from(ms == 1 || ms == 370)));
        let at = start + Duration::from_millis(ms);
        assert!(!turn_at(&mut link, at, |_| {}).dial.contains(ONE), "{ms}");
    }
    // The first turn read one byte, and the last one three, since the answer was late.
    assert_eq!(b.borrow().bytes.len(), HEAD - 4);
}

/// The host stands still between a read of one byte and the look at its clock behind it, until 370 ms.
/// The read at 371 ms is the second of the row and comes three bounds behind the first, so nobody looked
/// in between. The answer is late, and the two reads that a turn makes for it bring a byte each.
#[test]
fn a_pause_behind_a_read_of_the_route_is_no_silence() {
    let (start, received) = (Instant::now(), receipts());
    let ms = |n| start + Duration::from_millis(n);
    let mut link = open(&[ONE], 1);
    let [b] = routes(&mut link, [ONE], &received, start);
    b.borrow_mut().put(&question(ONE, 9));
    turn_at(&mut link, start, |_| {});
    b.borrow_mut().most = Some(1);
    let calls = b.borrow().calls;
    let clock = || ms(if b.borrow().calls == calls { 1 } else { 370 });
    let first = link.turn(ms(2), clock, |_| {});
    assert_eq!(b.borrow().calls, calls + 1);
    let next = turn_at(&mut link, ms(371), |_| {});
    assert!(!first.dial.contains(ONE) && !next.dial.contains(ONE));
    assert_eq!(b.borrow().bytes.len(), HEAD - 4);
}

/// The reads of a dial of the peer bring one byte each, of an answer that is on its way. Each pair is a
/// read and the first look at the clock behind it. A row of reads has the bound of 123 ms from the start
/// of its first one: the read at 124 ms comes a bound behind the start of the one ahead, so the row
/// begins there and is over at 247. Two reads 400 ms apart are no row at all.
#[test]
fn a_pause_behind_a_read_does_not_end_a_trial() {
    let row = [(1, 60), (124, 124), (185, 185), (247, 247)];
    for (reads, end) in [(&row[..], Some(247)), (&[(1, 400), (401, 401)], None)] {
        let (start, received) = (Instant::now(), receipts());
        let ms = |n| start + Duration::from_millis(n);
        let mut link = open(&[ONE], 1);
        let (b, stream) = line(ONE, &received);
        link.attach(ONE, stream, start).unwrap();
        turn_at(&mut link, start, |_| {});
        assert_eq!(b.borrow().bytes, answer(ONE, 1));
        b.borrow_mut().most = Some(1);
        let mut ends = Vec::new();
        for &(read, look) in reads {
            let calls = b.borrow().calls;
            let clock = || {
                ms(if b.borrow().calls == calls {
                    read
                } else {
                    look
                })
            };
            link.turn(ms(look + 1), clock, |e| {
                if matches!(e, Event::CandidateSendsEnd(ONE, Fault::Unanswered)) {
                    ends.push(read);
                }
            });
        }
        assert_eq!(ends, Vec::from_iter(end));
    }
}

/// The answer to the ask of this end is lost, and the peer's frames of 47 bytes go on, one for each read.
/// A read has room for one frame and 46 bytes more, so each is full and none finds nothing. A row of full
/// reads that lasts for the bound counts as one that did: with 10 ms between two reads and a bound of 120
/// that is the 12th, and with 120 ms and a bound of 121 the second. With a bound of 120 each read comes a
/// bound behind the one ahead and begins a new row. The answer is never missed, so a caller's bound has
/// to be longer than the longest time between two reads of one connection.
#[test]
fn full_reads_miss_an_answer_only_where_two_of_them_lie_within_the_bound() {
    for (step, bound, dial) in [(10, 120, Some(12)), (120, 121, Some(2)), (120, 120, None)] {
        let (start, received) = (Instant::now(), receipts());
        let limits = Limits {
            owed_ms: NonZeroU32::new(bound).unwrap(),
            ..limits(1)
        };
        let budget = &mut EngineBudget::unlimited();
        let link = Link::open(VOLUME, LOCAL, RUN, &[ONE], limits, budget);
        let mut link = Caller::new(link.unwrap());
        let [b] = routes(&mut link, [ONE], &received, start);
        b.borrow_mut().put(&question(ONE, 9));
        for serial in 20..23 {
            b.borrow_mut().put(&frame(ONE, serial, b""));
        }
        assert!(link.room(ONE, 1));
        turn_at(&mut link, start, |_| {});
        let frames = b.borrow().bytes.len() - HEAD;
        b.borrow_mut().bytes.truncate(frames);
        let mut heard = 0;
        let first = (1..=64).find(|n| {
            b.borrow_mut().put(&frame(ONE, 22 + n, b""));
            let read = b.borrow().read;
            assert!(link.room(ONE, 1));
            let at = start + Duration::from_millis(step * n);
            let turn = turn_at(&mut link, at, |e| {
                heard += u64::from(matches!(e, Event::Packet(_)));
            });
            assert_eq!(b.borrow().read - read, HEAD);
            turn.dial.contains(ONE)
        });
        assert_eq!((first, heard), (dial, dial.unwrap_or(64)));
    }
}

/// A read of the route brings a frame and all of the answer but its last byte. Three bounds later the
/// one place goes to a dial of the peer. The route has room for no byte then, so nothing is read there,
/// and what the read of the other connection found says nothing of it.
#[test]
fn a_look_without_room_for_a_byte_says_nothing_of_its_connection() {
    let (start, received) = (Instant::now(), receipts());
    let ms = Duration::from_millis(1);
    let mut link = open(&[ONE], 2);
    let [route] = routes(&mut link, [ONE], &received, start);
    route.borrow_mut().put(&question(ONE, 9));
    turn_at(&mut link, start, |_| {});
    let late = std::mem::take(&mut route.borrow_mut().bytes);
    route.borrow_mut().put(&frame(ONE, 11, b""));
    route.borrow_mut().bytes.extend(late);
    let (dial, stream) = line(ONE, &received);
    link.attach(ONE, stream, start + ms).unwrap();
    assert!(link.room(ONE, 1));
    turn_at(&mut link, start + ms, |_| {});
    assert_eq!(route.borrow().bytes.len(), 1);
    dial.borrow_mut().bytes.clear();
    dial.borrow_mut().put(&frame(ONE, 12, b"next"));
    let calls = route.borrow().calls;
    assert!(link.room(ONE, 1));
    let turn = turn_at(&mut link, start + 370 * ms, |_| {});
    assert_eq!(route.borrow().calls, calls);
    assert!(!turn.dial.contains(ONE));
}

/// Four frames stand ahead of the answer, which is late, and each read brings one byte. The bank has
/// room for two of the longest frames, so a turn reads the route twice behind its first read, however
/// many places the caller names.
#[test]
fn the_reads_for_a_late_answer_do_not_grow_with_the_places() {
    for places in [4, 32, 64] {
        let (start, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE], 1);
        let [b] = routes(&mut link, [ONE], &received, start);
        b.borrow_mut().put(&question(ONE, 9));
        turn_at(&mut link, start, |_| {});
        let late = std::mem::take(&mut b.borrow_mut().bytes);
        for serial in 20..24 {
            b.borrow_mut().put(&frame(ONE, serial, b"progress"));
        }
        b.borrow_mut().bytes.extend(late);
        b.borrow_mut().most = Some(1);
        let calls = b.borrow().calls;
        assert!(link.room(ONE, places));
        turn_at(&mut link, start + Duration::from_secs(1), |_| {});
        assert_eq!(b.borrow().calls - calls, 3, "{places} places");
    }
}

/// The peer asks on the route and this end asks back. The caller has no place for three bounds. Then
/// a turn comes every 2 ms with one place, and each read brings one byte: of the answer, of a frame
/// behind an answer that was lost, or of frames that do not end. A turn reads three times where the
/// answer is late. So the answer is whole in the 16th turn, and behind it each turn reads once. The
/// five bytes of a frame are followed by nothing in the second turn. Bytes that go on for the bound of
/// 123 ms, which is over in the 62nd turn behind the first, bring no answer any more.
#[test]
fn a_read_that_brings_one_byte_does_not_miss_an_answer() {
    for (behind, dial) in [(None, None), (Some(5), Some(2)), (Some(400), Some(63))] {
        let (start, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE], 2);
        let [b] = routes(&mut link, [ONE], &received, start);
        b.borrow_mut().put(&question(ONE, 9));
        assert!(link.room(ONE, 1));
        turn_at(&mut link, start, |_| {});
        assert_eq!(b.borrow().bytes, answer(ONE, 2));
        if let Some(bytes) = behind {
            b.borrow_mut().bytes.clear();
            let frames = frame(ONE, 11, b"on").repeat(9);
            b.borrow_mut().put(&frames[..bytes]);
        }
        b.borrow_mut().most = Some(1);
        let (mut first, calls) = (None, b.borrow().calls);
        for turn in 1..=76 {
            assert!(link.room(ONE, 1));
            let at = start + Duration::from_millis(3 * u64::from(OWED_MS.get()) + 2 * turn);
            if turn_at(&mut link, at, |_| {}).dial.contains(ONE) {
                first.get_or_insert(turn);
            }
        }
        assert_eq!(first, dial, "{behind:?}");
        if behind.is_none() {
            assert_eq!(b.borrow().calls - calls, 47 + 60);
        }
    }
}

/// The answer to the first ask is lost. The peer goes on, this end asks again with its dial, which
/// does not stand, and that ask is answered.
#[test]
fn the_answer_to_a_later_ask_settles_the_earlier_one() {
    let (mut link, received, start) = (open(&[ONE], 2), receipts(), Instant::now());
    let [b] = routes(&mut link, [ONE], &received, start);
    b.borrow_mut().put(&question(ONE, 9));
    turn_at(&mut link, start, |_| {});
    b.borrow_mut().bytes.clear();
    let (step, mut dials) = (u64::from(OWED_MS.get()), Vec::new());
    for turn in 1..=3 {
        b.borrow_mut().put(&frame(ONE, 11 + turn, b"on"));
        // The ask that goes out in a turn is answered ahead of the next one.
        for ms in 0..2 {
            let at = start + Duration::from_millis(step * turn + ms);
            if turn_at(&mut link, at, |_| {}).dial.contains(ONE) {
                dials.push((turn, ms));
            }
        }
    }
    assert_eq!(dials, [(1, 0)]);
}

/// A new dial of the lower seat takes the route, and each read of the old path brings one frame: a
/// sound one, a damaged one, and one more. Nobody knows where that one begins, and the route goes on.
#[test]
fn a_failed_seal_ends_the_reads_of_a_path_that_is_left() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open_as(TWO, &[ONE], 2);
    let [old] = routes(&mut link, [ONE], &received, at);
    let (new, stream) = line(ONE, &received);
    link.attach(ONE, stream, at).unwrap();
    turn_at(&mut link, at, |_| {});
    let mut frames =
        [(1, b"more"), (2, b"torn"), (3, b"lost")].map(|(n, body)| frame(ONE, n, body));
    frames[1][HEAD] ^= 1;
    old.borrow_mut().most = Some(frames[0].len());
    old.borrow_mut().put(&frames.concat());
    new.borrow_mut().put(&frame(ONE, 81, b"first"));
    let (mut told, mut rejects) = (Told::new(), Vec::new());
    for turn in 0..4 {
        if turn == 3 {
            new.borrow_mut().put(&frame(ONE, 82, b"next"));
        }
        turn_at(&mut link, at, |e| match e {
            Event::Rejected(ONE, why) => rejects.push(why),
            e => told.note(e),
        });
    }
    assert_eq!(
        (told.of(ONE), rejects),
        (vec![1, 81, 82], vec![Reject::Seal])
    );
    assert!(old.borrow().gone && link.queue(ONE, b"on").is_ok());
}

/// Two of three frames have a place and come whole at the cutoff. The caller names the same two
/// places again and again while they are held, and that lets no third frame in.
#[test]
fn places_told_twice_are_the_same_places() {
    let (at, received) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(1);
    let mut link = open(&[ONE], 2);
    let [b] = routes(&mut link, [ONE], &received, at);
    for serial in 1..=4 {
        b.borrow_mut().send(serial, &beat(ONE, serial, b""));
    }
    assert!(link.room(ONE, 2));
    let mut told = Told::new();
    let clock = || {
        if received.borrow().is_empty() {
            at
        } else {
            edge
        }
    };
    let held = link.turn(edge, clock, |e| told.note(e));
    assert!(held.waiting.contains(ONE) && held.due.is_empty());
    assert_eq!(*received.borrow(), [(ONE, 1), (ONE, 2)]);
    assert!(link.room(ONE, 2) && link.room(ONE, 2));
    let held = link.turn(edge, clock, |e| told.note(e));
    assert!(
        told.heard.is_empty() && held.due.is_empty(),
        "a read at the cutoff is behind it"
    );
    for _ in 0..2 {
        turn_at(&mut link, edge, |e| told.note(e));
    }
    assert_eq!(told.of(ONE), [1, 2]);
    assert_eq!(*received.borrow(), [(ONE, 1), (ONE, 2)]);
    assert!(link.room(ONE, 1) && link.room(ONE, 1));
    turn_at(&mut link, edge, |e| told.note(e));
    assert_eq!(told.of(ONE), [1, 2, 3]);
}

/// The old connection ends inside a frame, and the new one brings its answer with the first bytes
/// of another. Each connection's part stays its own.
#[test]
fn a_new_connection_keeps_its_first_bytes_and_none_of_the_old_ones() {
    let at = Instant::now();
    let old = frame(ONE, 51, b"retired");
    let new = frame(ONE, 52, b"current");
    let first = [In::Bytes(&old[..17]), In::Eof];
    let mut link = open(&[ONE], 2);
    routed_at(&mut link, ONE, Tape::new(&first), at);
    let mut torn = Vec::new();
    for _ in 0..2 {
        turn_at(&mut link, at, |e| {
            if let Event::PartialInput(ONE, n) = e {
                torn.push(n)
            }
        });
    }
    assert_eq!(torn, [17]);
    let head = [answer(ONE, 2).as_slice(), &new[..13]].concat();
    let steps = [In::Pending, In::Bytes(&head), In::Bytes(&new[13..])];
    let (writes, out) = ([Ok(99)], RefCell::new(Vec::new()));
    link.attach(ONE, Tape::new(&steps).writing(&writes, &out), at)
        .unwrap();
    let mut told = Told::new();
    for _ in 0..3 {
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!(told.of(ONE), [52]);
}

/// The first frame on the lower seat's new connection moves the route, and the clock to the
/// cutoff, so the old path is not read behind it in that turn. It is read in the next one.
#[test]
fn a_replaced_path_that_the_cutoff_kept_unread_is_read() {
    let (at, received) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(2);
    let mut link = open_as(TWO, &[ONE], 2);
    let [old] = routes(&mut link, [ONE], &received, at);
    let (new, stream) = line(ONE, &received);
    link.attach(ONE, stream, at).unwrap();
    turn_at(&mut link, at, |_| {});
    old.borrow_mut().shut = true;
    old.borrow_mut().opens.push(old.clone());
    old.borrow_mut().send(61, &frame(ONE, 61, b"last"));
    new.borrow_mut().send(62, &frame(ONE, 62, b"first"));
    let clock = Cell::new(at);
    let mut told = Vec::new();
    let mut hear = |e: Event<'_>| match e {
        Event::Packet(p) => {
            told.push(p.id.serial);
            clock.set(edge);
        }
        Event::Promoted(..) => told.push(0),
        _ => (),
    };
    link.turn(edge, || clock.get(), &mut hear);
    turn_at(&mut link, edge, &mut hear);
    assert_eq!(told, [62, 0, 61]);
}

/// The route fails on a write while its peer waits for a place. Its last frame is there in two
/// parts, and a read brings the first part alone: less than it had room for, and not the end.
#[test]
fn a_path_that_fails_in_a_wait_is_read_until_it_is_empty() {
    let at = Instant::now();
    let old = frame(ONE, 71, b"last");
    let parts = [In::Bytes(&old[..1]), In::Bytes(&old[1..]), In::Eof];
    let (writes, out) = (
        [Err(ErrorKind::BrokenPipe.into())],
        RefCell::new(Vec::new()),
    );
    let next = beat(ONE, 72, b"new");
    let offer = [In::Bytes(&next)];
    let mut link = open(&[ONE], 2);
    routed_at(&mut link, ONE, Tape::new(&parts).writing(&writes, &out), at);
    assert!(link.room(ONE, 0));
    assert!(matches!(
        link.send_now(ONE, b"x", |_| {}),
        Err(NowError::Dropped(_, Unsent::Stream(_)))
    ));
    link.attach(ONE, Tape::new(&offer), at).unwrap();
    let mut told = Told::new();
    for _ in 0..4 {
        assert!(link.room(ONE, 2));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!(told.of(ONE), [72, 71], "in the order of their last bytes");
}

/// The lower seat's new dial takes the route from a path that stands and still has a frame, which
/// two reads of a byte each do not bring whole. That path brings bytes, so it is the first frame on
/// the dial that moves the route, and not the answer. Places are free all the while.
#[test]
fn a_replaced_path_is_read_until_it_is_empty() {
    let at = Instant::now();
    let old = frame(ONE, 81, b"last");
    let parts = [
        In::Bytes(&old[..1]),
        In::Bytes(&old[1..2]),
        In::Bytes(&old[2..]),
        In::Eof,
    ];
    let offer = [answer(ONE, 2).as_slice(), &frame(ONE, 82, b"first")].concat();
    let new = [In::Bytes(&offer)];
    let (writes, out) = ([Ok(99)], RefCell::new(Vec::new()));
    let mut link = open_as(TWO, &[ONE], 2);
    routed_at(&mut link, ONE, Tape::new(&parts), at);
    assert!(link.room(ONE, 0));
    link.attach(ONE, Tape::new(&new).writing(&writes, &out), at)
        .unwrap();
    let mut told = Vec::new();
    let mut hear = |e: Event<'_>| match e {
        Event::Packet(p) => told.push(p.id.serial),
        Event::Promoted(..) => told.push(0),
        _ => (),
    };
    turn_at(&mut link, at, &mut hear);
    let back = at + 2 * Duration::from_millis(OWED_MS.get().into());
    for _ in 0..5 {
        assert!(link.room(ONE, 4));
        turn_at(&mut link, back, &mut hear);
    }
    assert_eq!(told, [82, 0, 81], "the route, and both frames");
}

/// A write on the route fails behind the turn's read, and a frame arrived between the two. A
/// second frame arrives behind each turn, as from a peer that does not know of the end yet. All
/// are heard, and the new connection has the route in its second turn all the same.
#[test]
fn a_failed_path_is_read_out_and_does_not_hold_its_peer() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 2);
    let [old] = routes(&mut link, [ONE], &received, at);
    old.borrow_mut().shut = true;
    old.borrow_mut().opens.push(old.clone());
    old.borrow_mut().send(1, &frame(ONE, 1, b"last"));
    old.borrow_mut().broken = true;
    link.queue(ONE, b"own").unwrap();
    let mut told = Vec::new();
    for serial in 2..=4 {
        turn_at(&mut link, at, |e| match e {
            Event::Packet(p) => told.push(p.id.serial),
            Event::Promoted(..) => told.push(0),
            _ => (),
        });
        if serial == 2 {
            let (new, stream) = line(ONE, &received);
            new.borrow_mut().put(&answer(ONE, 3));
            link.attach(ONE, stream, at).unwrap();
        }
        old.borrow_mut().send(serial, &frame(ONE, serial, b"more"));
    }
    assert_eq!(
        told,
        [1, 2, 3, 0],
        "each frame of the old path, and the move"
    );
}

/// The higher seat's own dial is answered while the lower seat's stands, and a frame behind that
/// answer comes with the next read alone. Then a turn that comes a bound late finds a beat on a
/// connection whose time is over, and the next one nothing: the beat is heard, and the answer that
/// comes behind that shows nothing.
#[test]
fn a_redundant_or_late_trial_is_read_out_and_takes_no_route() {
    let at = Instant::now();
    let late = at + Duration::from_millis(OWED_MS.get().into());
    let mut link = open_as(TWO, &[ONE], 2);
    let idle = [];
    routed_at(&mut link, ONE, Tape::new(&idle), at);
    let (writes, out) = ([Ok(99)], RefCell::new(Vec::new()));
    let (word, news) = (answer(ONE, 2), frame(ONE, 31, b"news"));
    let steps = [In::Pending, In::Bytes(&word), In::Bytes(&news)];
    link.dialled(ONE, Tape::new(&steps).writing(&writes, &out), b"dial", at)
        .unwrap();
    let mut told = Told::new();
    for _ in 0..2 {
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!((told.ended, told.of(ONE)), (1, vec![31]));

    let mut link = open(&[ONE], 2);
    let (beat, word) = (beat(ONE, 32, b"late"), answer(ONE, 1));
    let steps = [In::Pending, In::Bytes(&beat), In::Pending, In::Bytes(&word)];
    link.attach(ONE, Tape::new(&steps).writing(&writes, &out), at)
        .unwrap();
    let mut told = Told::new();
    turn_at(&mut link, at, |e| told.note(e));
    for _ in 0..2 {
        turn_at(&mut link, late, |e| told.note(e));
    }
    assert_eq!((told.ended, told.of(ONE)), (1, vec![32]));
    assert_eq!(link.queue(ONE, b"own"), Err(SendRefusal::Disconnected));
}

/// This host's dial takes five bytes of the longest beat and then no more, so its bank has room for
/// a bare header alone. The peer's ask comes twice. Where the first one is damaged and names a body
/// of one byte, that byte has no room: the beat goes back to the caller, and the second ask is read
/// in the same turn. Where it is sound the dial goes on, and the next turn reads the second one.
#[test]
fn a_damaged_ask_ahead_of_the_longest_beat_does_not_end_the_reads() {
    for damaged in [true, false] {
        let at = Instant::now();
        let (seen, second) = (Cell::new(at), at + Duration::from_millis(1));
        let ask = question(ONE, 17);
        let mut first = ask;
        first[0] = u8::from(damaged);
        let steps = [
            In::Pending,
            In::Bytes(&first),
            In::Cross(&ask, &seen, second),
        ];
        let (writes, out) = ([Ok(5)], RefCell::new(Vec::new()));
        let mut link = open(&[ONE], 1);
        let dial = Tape::new(&steps).writing(&writes, &out);
        let ticket = link.dialled(ONE, dial, &[7; 8], at).unwrap();
        let (mut read, mut back) = (Vec::new(), Vec::new());
        for turn in 1..=4 {
            turn_at(&mut link, at, |e| {
                if let Event::NotSent(id, n, beat) = e {
                    back.push((turn, id, n, beat.to_vec()));
                }
            });
            if seen.replace(at) == second {
                read.push(turn);
            }
        }
        if damaged {
            assert_eq!((read, back), (vec![2], vec![(2, ticket, 5, vec![7; 8])]));
        } else {
            assert_eq!((read, back), (vec![3], vec![]));
        }
    }
}

/// The peer goes on to send on a redundant dial, a frame behind each turn, so that each turn
/// finds one there. The connection closes all the same and makes room for the next dial.
#[test]
fn a_peer_that_still_sends_does_not_hold_a_given_up_trial() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open_as(TWO, &[ONE], 2);
    let [_old] = routes(&mut link, [ONE], &received, at);
    let (new, stream) = line(ONE, &received);
    let dial = link.dialled(ONE, stream, b"dial", at).unwrap();
    turn_at(&mut link, at, |_| {});
    new.borrow_mut().put(&answer(ONE, dial.id.serial));
    new.borrow_mut().send(31, &frame(ONE, 31, b"news"));
    let (mut told, mut last) = (Told::new(), 31);
    while Rc::strong_count(&new) != 1 {
        last += 1;
        assert!(last < 40, "the connection is still open: {:?}", told.heard);
        new.borrow_mut().send(last, &frame(ONE, last, b"more"));
        assert!(link.room(ONE, 2));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!(told.ended, 1);
    assert_eq!(told.heard, *received.borrow());
    assert!(told.of(ONE).into_iter().eq(31..=last), "none is lost");
    let (_next, stream) = line(ONE, &received);
    assert!(link.dialled(ONE, stream, b"dial", at).is_ok());
}

/// This end's ask on a new connection fails while its peer waits for a place. The end comes back
/// at once and the beat that is there to read is heard when a place is free.
#[test]
fn a_trial_that_is_given_up_is_read_until_it_is_empty() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 1);
    let (b, stream) = line(ONE, &received);
    b.borrow_mut().send(91, &beat(ONE, 91, b"wait"));
    b.borrow_mut().broken = true;
    b.borrow_mut().closed = true;
    link.attach(ONE, stream, at).unwrap();
    assert!(link.room(ONE, 0));
    let mut told = Told::new();
    turn_at(&mut link, at, |e| told.note(e));
    assert!(received.borrow().is_empty());
    assert_eq!(told.ended, 1);
    for _ in 0..2 {
        assert!(link.room(ONE, 1));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!((told.ended, told.of(ONE)), (1, vec![91]));
}

/// The caller has named no places for its peer, whose first frames are there to read. Nothing of
/// it is read, and no route comes about, until the caller does.
#[test]
fn a_peer_whose_places_were_never_named_is_not_read() {
    let (at, received) = (Instant::now(), receipts());
    let mut budget = EngineBudget::unlimited();
    let link = Link::open(VOLUME, LOCAL, RUN, &[ONE], limits(2), &mut budget).unwrap();
    let mut link = Caller {
        link,
        free: Vec::new(),
        places: 0,
    };
    let (b, stream) = line(ONE, &received);
    b.borrow_mut().send(1, &beat(ONE, 1, b"new"));
    link.attach(ONE, stream, at).unwrap();
    let mut told = Told::new();
    for _ in 0..3 {
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!((b.borrow().read, told.ended), (0, 0), "no byte is read");
    assert_eq!(link.queue(ONE, b"own"), Err(SendRefusal::Disconnected));
    assert!(link.room(ONE, 2));
    turn_at(&mut link, at, |e| told.note(e));
    assert_eq!(told.of(ONE), [1]);
    assert!(link.queue(ONE, b"own").is_ok());
}

/// A peer floods its route and its connections on trial with the smallest frames: packets, asks
/// and damaged ones, each alone and in turn. While the route is silent both trials are read in
/// one turn. The reads of a turn bring as many frames whole as the caller named places, over all
/// connections together and whatever the frames are.
#[test]
fn a_flood_brings_as_many_frames_in_a_turn_as_there_are_places() {
    let kinds = [
        frame(ONE, 9, b"").as_slice(),
        &question(ONE, 9),
        &frame(TWO, 9, b""),
    ]
    .concat();
    let kinds = [
        &kinds[..HEAD],
        &kinds[HEAD..2 * HEAD],
        &kinds[2 * HEAD..],
        &kinds,
    ];
    for (kind, silent) in (0..kinds.len()).flat_map(|kind| [(kind, 0), (kind, 1)]) {
        let (at, received) = (Instant::now(), receipts());
        // One read of the route has room for 80 of them.
        let mut link = open(&[ONE], 67);
        let [route] = routes(&mut link, [ONE], &received, at);
        let (theirs, stream) = line(ONE, &received);
        link.attach(ONE, stream, at).unwrap();
        let (mine, stream) = line(ONE, &received);
        link.dialled(ONE, stream, b"", at).unwrap();
        for _ in 0..2 {
            turn_at(&mut link, at, |_| {});
        }
        let paths = [route, theirs, mine];
        for path in &paths[silent..] {
            path.borrow_mut().put(&kinds[kind].repeat(120));
        }
        // Every frame here is a header alone, from the first byte of each connection on.
        let whole = || {
            paths
                .iter()
                .map(|path| path.borrow().read / HEAD)
                .sum::<usize>()
        };
        for places in [1, 2] {
            let (before, mut told) = (whole(), 0);
            assert!(link.room(ONE, places));
            turn_at(&mut link, at, |e| {
                told += usize::from(matches!(e, Event::Packet(_) | Event::Rejected(..)));
            });
            let came = whole() - before;
            assert!(
                came == places && told <= places,
                "{places} places, and {came} frames of kind {kind} with {silent} silent: {told}"
            );
        }
    }
}

/// The first write of this host's own dial fails, with the peer's ask there to read, while the
/// peer has no place. The beat comes back at once, and the ask is read when a place is free.
#[test]
fn a_dial_whose_beat_fails_is_still_read_out() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 1);
    let (dial, stream) = line(ONE, &received);
    dial.borrow_mut().put(&question(ONE, 5));
    dial.borrow_mut().broken = true;
    link.dialled(ONE, stream, b"d", at).unwrap();
    let mut told = Told::new();
    for places in [0, 1, 1] {
        link.room(ONE, places);
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!((told.ended, told.unsent), (1, 1));
    assert_eq!(dial.borrow().read, HEAD, "the ask is read");
}

/// This host's own dial fails on the answer to the peer's ask, with a frame of the peer behind
/// that ask. No new dial is asked for or taken before the frame is heard and the dial is closed:
/// the two would share a bank.
#[test]
fn a_dial_that_is_given_up_is_read_out_ahead_of_the_next_one() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 1);
    let (b, stream) = line(ONE, &received);
    link.dialled(ONE, stream, b"dial", at).unwrap();
    turn_at(&mut link, at, |_| {});
    b.borrow_mut().put(&question(ONE, 5));
    b.borrow_mut().send(91, &frame(ONE, 91, b"news"));
    b.borrow_mut().broken = true;
    b.borrow_mut().closed = true;
    let mut told = Told::new();
    let mut steps = Vec::new();
    for _ in 0..2 {
        assert!(link.room(ONE, 1));
        let asks = turn_at(&mut link, at, |e| told.note(e)).dial.contains(ONE);
        let (_next, stream) = line(ONE, &received);
        let busy = !asks
            && matches!(
                link.dialled(ONE, stream, b"more", at),
                Err(AttachError::CandidateBusy)
            );
        steps.push((told.ended, told.heard.len(), asks, busy));
    }
    assert_eq!(
        steps,
        [(1, 0, false, true), (1, 1, true, false)],
        "the end, and then the frame and the next dial"
    );
}

/// The peer's last frame is read at 10 ms, behind the cutoff, and handed out at 100 ms. Its silence
/// began with the read, so the dial is asked for at 133 ms, one bound of 123 ms later. Or a longer
/// frame is there by then and waits for a place until 140 ms. The read that finds the place brings
/// a part of it alone, which is no silence, and the next one the rest.
#[test]
fn a_peer_is_silent_from_the_read_of_its_last_frame_on() {
    for more in [false, true] {
        let (start, received) = (Instant::now(), receipts());
        let at = |ms| start + Duration::from_millis(ms);
        let limits = Limits {
            max_body: 100,
            ..limits(1)
        };
        let mut budget = EngineBudget::unlimited();
        let link = Link::open(VOLUME, LOCAL, RUN, &[ONE], limits, &mut budget).unwrap();
        let mut link = Caller::new(link);
        let [b] = routes(&mut link, [ONE], &received, start);
        b.borrow_mut().send(1, &frame(ONE, 1, b"last"));
        let clock = || at(10 * u64::from(!received.borrow().is_empty()));
        assert!(link.turn(at(10), clock, |_| {}).waiting.contains(ONE));
        let (mut told, mut dials) = (Told::new(), Vec::new());
        for (ms, places) in [
            (100, 1),
            (132, 1),
            (133, usize::from(!more)),
            (140, 1),
            (141, 1),
        ] {
            if more && ms == 133 {
                b.borrow_mut().send(2, &frame(ONE, 2, &[b'm'; 100]));
            }
            assert!(link.room(ONE, places));
            if turn_at(&mut link, at(ms), |e| told.note(e))
                .dial
                .contains(ONE)
            {
                dials.push(ms);
            }
        }
        let expected = if more {
            (vec![1, 2], vec![])
        } else {
            (vec![1], vec![133])
        };
        assert_eq!((told.of(ONE), dials), expected);
    }
}

/// The route is silent, and the higher seat's frames come on its new dial. Each takes the one
/// place that the caller names for a turn. Once the old path has been silent for a bound the dial
/// takes the route in that turn, since the last look at an empty path needs no place. Places that
/// frames took are no wait for a place, which would excuse the silence.
#[test]
fn a_trial_that_takes_each_place_does_not_keep_a_silent_route() {
    let (start, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 2);
    let [_old] = routes(&mut link, [ONE], &received, start);
    let (new, stream) = line(ONE, &received);
    link.attach(ONE, stream, start).unwrap();
    let mut moved = None;
    for ms in (0..300).step_by(50) {
        let at = start + Duration::from_millis(ms);
        assert!(link.room(ONE, 1));
        turn_at(&mut link, at, |e| {
            if matches!(e, Event::Promoted(..)) {
                moved = Some(ms);
            }
        });
        new.borrow_mut().send(ms, &frame(ONE, ms, b"routed"));
    }
    assert_eq!(
        moved,
        Some(150),
        "the first turn behind the bound of 123 ms"
    );
}

/// B's one frame uses the time of each turn, whether it fits or not, and B always has the next one. C's
/// frame is there from the start. C has the second turn.
#[test]
fn a_turn_whose_time_is_used_at_one_peer_is_followed_by_one_at_the_next() {
    for misfit in [false, true] {
        let at = Instant::now();
        let flood = frame(if misfit { TWO } else { ONE }, 11, b"");
        let vote = frame(TWO, 21, b"vote");
        let (first, other) = ([In::Bytes(&flood); 8], [In::Bytes(&vote)]);
        let mut link = open(&[ONE, TWO], 1);
        link.attach(ONE, Tape::new(&first).proving(ONE), at)
            .unwrap();
        link.attach(TWO, Tape::new(&other).proving(TWO), at)
            .unwrap();
        prove_tapes(&mut link, at);
        let mut heard = Vec::new();
        for slot in 1..=4 {
            let edge = at + Duration::from_millis(50 * slot);
            let clock = Cell::new(at);
            assert!(link.room(ONE, 1) && link.room(TWO, 1));
            link.turn(
                edge,
                || clock.get(),
                |e| {
                    if let Event::Rejected(from, _) | Event::Packet(Packet { from, .. }) = e {
                        clock.set(edge);
                        heard.push(from);
                    }
                },
            );
        }
        assert_eq!(heard, [ONE, TWO, ONE, ONE], "misfit: {misfit}");
    }
}

/// B, C and D have a frame for each turn, and each frame uses the time of one. C and D always have
/// a place, and B in every second turn. B keeps its turn while it has no place, so it is read in
/// every second one of those that give it one.
#[test]
fn a_peer_with_a_place_in_every_second_turn_has_its_reads() {
    let (at, received) = (Instant::now(), receipts());
    let (edge, seats) = (at + Duration::from_millis(1), [ONE, TWO, THREE]);
    let mut link = open(&seats, 1);
    for (inbox, seat) in routes(&mut link, seats, &received, at).iter().zip(seats) {
        for serial in 1..=10 {
            inbox.borrow_mut().send(serial, &frame(seat, serial, b""));
        }
    }
    let mut heard = Vec::new();
    for turn in 0..10 {
        let clock = Cell::new(at);
        assert!(link.room(ONE, turn % 2) && link.room(TWO, 1) && link.room(THREE, 1));
        link.turn(
            edge,
            || clock.get(),
            |e| {
                if let Event::Packet(p) = e {
                    clock.set(edge);
                    heard.push(p.from);
                }
            },
        );
    }
    let [b, c, d] = seats;
    assert_eq!(heard, [c, b, d, c, d, b, c, d, c, b]);
}

/// Three peers flood, and each frame uses the time of a turn, so that a fourth peer is read each
/// 260 ms, and its new connection first behind 195 ms. The bound of 123 ms does not end that one
/// unread, and it has the route. Then its frames wait for the turns, so no dial is asked for.
/// Where the connection brings nothing at all, the first read ends it.
#[test]
fn a_connection_that_waits_for_the_turns_keeps_its_time() {
    let four = Seat(4);
    for silent in [false, true] {
        let (start, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE, TWO, THREE, four], 1);
        let floods = routes(&mut link, [ONE, TWO, THREE], &received, start);
        let (last, stream) = line(four, &received);
        last.borrow_mut().shut = silent;
        last.borrow_mut().send(1, &beat(four, 1, b"new"));
        let mut stream = Some(stream);
        let (mut routed, mut ends, mut dials) = (None, Vec::new(), 0);
        let mut told = Told::new();
        for turn in 1..=24 {
            let at = start + Duration::from_millis(65 * turn);
            let edge = at + Duration::from_millis(1);
            let clock = Cell::new(at);
            for (inbox, seat) in floods.iter().zip([ONE, TWO, THREE]) {
                let serial = 100 + turn;
                inbox.borrow_mut().send(serial, &frame(seat, serial, b"f"));
            }
            for seat in [ONE, TWO, THREE, four] {
                assert!(link.room(seat, 1));
            }
            let dial = link.turn(
                edge,
                || clock.get(),
                |e| {
                    match e {
                        Event::Packet(_) => clock.set(edge),
                        Event::Promoted(..) => routed = Some(turn),
                        Event::CandidateSendsEnd(_, Fault::Unanswered) => ends.push(turn),
                        _ => (),
                    }
                    told.note(e);
                },
            );
            if let Some(stream) = stream.take() {
                link.attach(four, stream, at).unwrap();
            }
            if routed.is_some_and(|routed| turn > routed) {
                dials += usize::from(dial.dial.contains(four));
                if last.borrow().bytes.is_empty() {
                    last.borrow_mut().send(turn, &frame(four, turn, b"own"));
                }
            }
        }
        assert_eq!(told.heard, *received.borrow());
        if silent {
            assert_eq!((routed, ends), (None, vec![4]), "one read behind 195 ms");
        } else {
            assert_eq!(
                (routed, ends, dials),
                (Some(8), vec![], 0),
                "the beat in the fourth turn, the answer in the eighth"
            );
            // The answer uses no time, so the eighth turn reads one flood behind it.
            assert_eq!(told.of(four), [1, 9, 11, 15, 19]);
        }
    }
}

/// The caller has one place in each turn, and two frames on the old path are there ahead of each.
/// The path has failed on a short write, or it stands and the lower seat replaces it. The newer
/// connection is read in the second turn and each second one from there. It has the route with the
/// answer in the fourth turn, or with the peer's first routed frame in the sixth, behind which the
/// peer sends one for each of its turns. All that reads brought whole is heard, and the old path
/// is read on.
#[test]
fn an_old_path_that_still_brings_frames_gives_way() {
    let left = [1, 81, 2, 3, 4, 5, 6, 7, 8, 9];
    let replaced = [1, 81, 2, 3, 82, 4, 82, 5, 82, 6];
    for (local, failed, turns, first) in [
        (LOCAL, true, 4, left),
        (TWO, true, 4, left),
        (TWO, false, 6, replaced),
    ] {
        let (at, received) = (Instant::now(), receipts());
        let mut link = open_as(local, &[ONE], 1);
        let [old] = routes(&mut link, [ONE], &received, at);
        if failed {
            old.borrow_mut().broken = true;
            let sent = link.send_now(ONE, b"x", |_| {});
            assert!(matches!(sent, Err(NowError::Dropped(_, Unsent::Stream(_)))));
        }
        let (new, stream) = line(ONE, &received);
        new.borrow_mut().send(81, &beat(ONE, 81, b""));
        link.attach(ONE, stream, at).unwrap();
        old.borrow_mut().send(1, &frame(ONE, 1, b""));
        let (mut told, mut moved) = (Told::new(), None);
        for turn in 1..=32 {
            old.borrow_mut().send(turn + 1, &frame(ONE, turn + 1, b""));
            if !failed && new.borrow().answered && new.borrow().ends.is_empty() {
                // The peer routes its frames where its ask was answered.
                new.borrow_mut().send(82, &frame(ONE, 82, b""));
            }
            assert!(link.room(ONE, 1));
            turn_at(&mut link, at, |e| {
                if matches!(e, Event::Promoted(..)) {
                    moved = Some(turn);
                }
                told.note(e);
            });
        }
        assert_eq!(moved, Some(turns), "failed: {failed}");
        assert!(link.queue(ONE, b"own").is_ok() && !old.borrow().gone);
        assert_eq!(told.heard, *received.borrow());
        assert_eq!(told.of(ONE)[..10], first);
    }
}

/// Each read of the old path brings one frame and leaves places free, so no read finds the path
/// empty. The lower seat's new connection has shown itself and has the route in the first turn.
/// The old path stays beside it, since nothing else wants its place, and brings two frames in
/// each turn.
#[test]
fn an_old_path_that_is_never_empty_gives_way() {
    let at = Instant::now();
    let more = frame(ONE, 1, b"more");
    let old = [In::Bytes(&more); 64];
    let offer = [answer(ONE, 2).as_slice(), &frame(ONE, 82, b"first")].concat();
    let new = [In::Bytes(&offer)];
    let (writes, out) = ([Ok(99)], RefCell::new(Vec::new()));
    let mut link = open_as(TWO, &[ONE], 2);
    routed_at(&mut link, ONE, Tape::new(&old), at);
    assert!(link.room(ONE, 0));
    link.attach(ONE, Tape::new(&new).writing(&writes, &out), at)
        .unwrap();
    turn_at(&mut link, at, |_| {});
    let (mut moved, mut told) = (None, Told::new());
    for turn in 1..=16 {
        assert!(link.room(ONE, 4));
        turn_at(&mut link, at, |e| {
            if matches!(e, Event::Promoted(..)) {
                moved = Some(turn);
            }
            told.note(e);
        });
    }
    let more = told.of(ONE).iter().filter(|serial| **serial == 1).count();
    assert_eq!((moved, more), (Some(1), 32));
}

/// The eighth turn of a replaced path brings two frames, and the first one uses the time. The next
/// turn starts too late to hand out the other one. The peer's next connection and this host's own
/// dial want the place of that path then, and neither has it before the frame is heard.
#[test]
fn a_path_is_not_closed_with_a_whole_frame_of_it_here() {
    let at = Instant::now();
    let edge = at + Duration::from_millis(1);
    let more = frame(ONE, 1, b"more");
    let last = [frame(ONE, 2, b"last"), frame(ONE, 3, b"kept")].concat();
    // Two reads in the turn that moves the route and in each of the seven behind it.
    let mut old = vec![In::Bytes(&more); 16];
    old.extend([In::Bytes(&last), In::Pending]);
    let offer = [answer(ONE, 2).as_slice(), &frame(ONE, 82, b"first")].concat();
    let new = [In::Bytes(&offer)];
    let (writes, out) = ([Ok(99)], RefCell::new(Vec::new()));
    let mut link = open_as(TWO, &[ONE], 2);
    routed_at(&mut link, ONE, Tape::new(&old), at);
    assert!(link.room(ONE, 0));
    link.attach(ONE, Tape::new(&new).writing(&writes, &out), at)
        .unwrap();
    turn_at(&mut link, at, |_| {});
    let (clock, mut told) = (Cell::new(at), Vec::new());
    let silent = [];
    for turn in 1..=11 {
        assert!(link.room(ONE, 4));
        if turn == 10 {
            link.attach(ONE, Tape::new(&silent), at).unwrap();
            let own = link.dialled(ONE, Tape::new(&silent), b"", at);
            assert!(matches!(own, Err(AttachError::CandidateBusy)));
        }
        clock.set(if turn == 10 { edge } else { at });
        link.turn(
            edge,
            || clock.get(),
            |e| match e {
                Event::Packet(p) => {
                    if p.id.serial == 2 {
                        clock.set(edge);
                    }
                    told.push(p.id.serial);
                }
                Event::Promoted(..) => told.push(0),
                _ => (),
            },
        );
    }
    assert_eq!(told[..3], [1, 82, 0]);
    assert_eq!(told[told.len() - 3..], [1, 2, 3], "{told:?}");
    assert!(link.dialled(ONE, Tape::new(&silent), b"", at).is_ok());
}

/// The route has a frame for the one place of each turn. The peer hears no answer on its new
/// connection, gives it up behind four turns and dials anew. The beat and the answer of each one
/// have a turn between two of the route.
#[test]
fn a_peer_that_dials_again_does_not_wait_anew() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 1);
    let [old] = routes(&mut link, [ONE], &received, at);
    let mut told = Told::new();
    for turn in 1..=9 {
        if turn % 4 == 1 {
            let (new, stream) = line(ONE, &received);
            new.borrow_mut().send(80 + turn, &beat(ONE, 80 + turn, b""));
            link.attach(ONE, stream, at).unwrap();
        }
        old.borrow_mut().send(turn, &frame(ONE, turn, b""));
        assert!(link.room(ONE, 1));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!(told.of(ONE), [1, 81, 2, 3, 85, 4, 5]);
}

/// A new connection ends behind its beat, and the route goes on to take the one place of each
/// turn. The end takes no place, and the next connection is read in its second turn.
#[test]
fn a_connection_that_ends_leaves_its_turn_to_the_next_one() {
    let at = Instant::now();
    let more = frame(ONE, 1, b"");
    let old = [In::Bytes(&more); 16];
    let beats = [81, 82].map(|serial| beat(ONE, serial, b""));
    let first = [In::Bytes(&beats[0]), In::Eof];
    let next = [In::Bytes(&beats[1])];
    let mut link = open(&[ONE], 1);
    routed_at(&mut link, ONE, Tape::new(&old), at);
    let mut told = Told::new();
    for turn in 1..=13 {
        if let Some(tape) = [(1, &first[..]), (12, &next)]
            .iter()
            .find(|(t, _)| *t == turn)
        {
            link.attach(ONE, Tape::new(tape.1), at).unwrap();
        }
        assert!(link.room(ONE, 1));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!(told.ended, 1);
    assert_eq!(told.of(ONE), [1, 81, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 82]);
}

/// This host's own dial ends as redundant. A frame there takes the one place of each turn, with
/// the next one behind it, and the dial keeps its place for eight turns. Or the frames of the
/// route take it, and the only frame on the dial has the second turn, which closes the dial behind
/// it. Then the next dial has its place.
#[test]
fn a_dial_that_is_given_up_makes_room_for_the_next_one_in_time() {
    let alone = [1, 2, 3, 4, 5, 6, 7, 8];
    let behind = [1, 31];
    for (busy, heard) in [(false, &alone[..]), (true, &behind)] {
        let (at, received) = (Instant::now(), receipts());
        let mut link = open_as(TWO, &[ONE], 1);
        let [route] = routes(&mut link, [ONE], &received, at);
        let (dial, stream) = line(ONE, &received);
        let id = link.dialled(ONE, stream, b"d", at).unwrap();
        turn_at(&mut link, at, |_| {});
        dial.borrow_mut().put(&answer(ONE, id.id.serial));
        let first = if busy { 31 } else { 1 };
        dial.borrow_mut().send(first, &frame(ONE, first, b""));
        let mut told = Told::new();
        assert!(link.room(ONE, 1));
        turn_at(&mut link, at, |e| told.note(e));
        assert_eq!(told.ended, 1);
        let (from, ahead) = if busy { (&route, 0) } else { (&dial, 1) };
        for serial in 1..=heard.len() as u64 {
            assert!(!dial.borrow().gone, "{serial}: {:?}", told.heard);
            let (_next, stream) = line(ONE, &received);
            let next = link.dialled(ONE, stream, b"n", at);
            assert!(matches!(next, Err(AttachError::CandidateBusy)));
            from.borrow_mut()
                .send(serial + ahead, &frame(ONE, serial + ahead, b""));
            assert!(link.room(ONE, 1));
            turn_at(&mut link, at, |e| told.note(e));
        }
        assert_eq!(told.of(ONE), heard);
        assert_eq!(dial.borrow().gone, busy);
        let (_next, stream) = line(ONE, &received);
        assert!(link.dialled(ONE, stream, b"n", at).is_ok());
        assert!(dial.borrow().gone, "busy route: {busy}");
    }
}

/// Two places are named, one frame comes, and the caller names none ahead of the next turn.
#[test]
fn places_end_with_the_turn_that_they_were_named_for() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE], 1);
    let [b] = routes(&mut link, [ONE], &received, at);
    let mut told = Told::new();
    assert!(link.room(ONE, 2));
    for serial in [10, 11] {
        b.borrow_mut().send(serial, &frame(ONE, serial, b""));
        turn_at(&mut link, at, |e| told.note(e));
    }
    assert_eq!(b.borrow().read, 2 * HEAD, "the answer and one frame");
    assert_eq!(told.of(ONE), [10]);
}

/// One read brings three frames of B on its route, or two on a new connection, and each uses the
/// time of a turn. C's frame is there all the while and is read behind them.
#[test]
fn what_a_turn_has_no_time_for_stays_in_its_order() {
    for new in [false, true] {
        let (at, received) = (Instant::now(), receipts());
        let mut link = open(&[ONE, TWO], 3);
        let [c] = routes(&mut link, [TWO], &received, at);
        let (b, stream) = line(ONE, &received);
        link.attach(ONE, stream, at).unwrap();
        if !new {
            for _ in 0..2 {
                turn_at(&mut link, at, |_| {});
            }
        }
        let frames = if new { 2 } else { 3 };
        for serial in 1..=frames {
            b.borrow_mut().send(serial, &beat(ONE, serial, b""));
        }
        c.borrow_mut().send(21, &frame(TWO, 21, b"vote"));
        let mut told = Told::new();
        let mut left = Vec::new();
        for slot in 1..=frames + 1 {
            let edge = at + Duration::from_millis(50 * slot);
            let clock = Cell::new(at);
            let turn = link.turn(
                edge,
                || clock.get(),
                |e| {
                    if matches!(e, Event::Packet(_)) {
                        clock.set(edge);
                    }
                    told.note(e);
                },
            );
            assert_eq!(told.heard.len() as u64, slot, "new: {new}");
            left.push((turn.due.contains(ONE), turn.waiting.contains(ONE)));
        }
        let own = (1..=frames).map(|serial| (ONE, serial));
        assert!(told.heard.iter().copied().eq(own.chain([(TWO, 21)])));
        assert_eq!(told.heard, *received.borrow());
        let (more, none) = ((true, true), (false, false));
        assert_eq!(left, [more, more, none, none][4 - left.len()..]);
    }
}

/// This host's own dial ends on a frame that does not fit and uses the time of the turn. A sound frame is
/// here behind it, and no next dial is asked for or takes its bank before it is heard.
#[test]
fn a_frame_that_an_ended_dial_left_keeps_its_bank() {
    let (at, received) = (Instant::now(), receipts());
    let edge = at + Duration::from_millis(1);
    let mut link = open(&[ONE], 2);
    let (dial, stream) = line(ONE, &received);
    link.dialled(ONE, stream, b"d", at).unwrap();
    turn_at(&mut link, at, |_| {});
    dial.borrow_mut().put(&frame(TWO, 3, b""));
    dial.borrow_mut().send(4, &frame(ONE, 4, b"left"));
    let (mut told, clock) = (Told::new(), Cell::new(at));
    let turn = link.turn(
        edge,
        || clock.get(),
        |e| {
            if matches!(e, Event::Rejected(..)) {
                clock.set(edge);
            }
            told.note(e);
        },
    );
    assert_eq!((told.ended, told.heard.len()), (1, 0));
    assert!(turn.due.contains(ONE) && !turn.dial.contains(ONE));
    let (_next, stream) = line(ONE, &received);
    let next = link.dialled(ONE, stream, b"n", at);
    assert!(matches!(next, Err(AttachError::CandidateBusy)));
    assert!(turn_at(&mut link, at, |e| told.note(e)).dial.contains(ONE));
    assert_eq!(told.of(ONE), [4]);
}

/// A frame and a length over the limit come in one read, and the caller has one place. The length
/// is told once there is a place for it, and until then it holds no other peer back.
#[test]
fn a_length_over_the_limit_takes_a_place_too() {
    let (at, received) = (Instant::now(), receipts());
    let mut link = open(&[ONE, TWO], 1);
    let [b, c] = routes(&mut link, [ONE, TWO], &received, at);
    b.borrow_mut().put(&frame(ONE, 1, b""));
    b.borrow_mut().put(&9_u32.to_le_bytes());
    let mut told = Vec::new();
    for (turn, places) in [1, 0, 1].into_iter().enumerate() {
        c.borrow_mut().send(21, &frame(TWO, 21, b"vote"));
        assert!(link.room(ONE, places));
        turn_at(&mut link, at, |e| match e {
            Event::Packet(p) => told.push((turn, p.id.serial)),
            Event::Rejected(ONE, Reject::OverLimit) => told.push((turn, 9)),
            Event::SendsEnd(ONE, Fault::BadFrame) => told.push((turn, 0)),
            _ => (),
        });
    }
    let first = [(0, 1), (0, 21), (1, 21)];
    assert_eq!(told, [&first[..], &[(2, 9), (2, 0), (2, 21)]].concat());
}

/// Where the environment names this, the case is the process that ends inside its write.
const ENDS: &str = "KESTRIKE_LINK_ENDS_IN_ITS_WRITE";
const ENDED: i32 = 86;

/// Takes the link's asks, and ends the process inside the write of a caller's frame.
struct Ending(Tape<'static>);

impl Read for Ending {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        self.0.read(dst)
    }
}

impl Write for Ending {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn write_vectored(&mut self, _: &[IoSlice<'_>]) -> io::Result<usize> {
        std::process::exit(ENDED);
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Ending {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_process_that_ends_inside_its_write_has_told_the_name() {
    if std::env::var_os(ENDS).is_some() {
        let (mut link, at) = (open(&[ONE], 1), Instant::now());
        let stream = Ending(Tape::new(&[]).proving(ONE));
        link.attach(ONE, stream, at).unwrap();
        for _ in 0..2 {
            turn_at(&mut link, at, |_| {});
        }
        let _ = link.send_now(ONE, b"last", |event| {
            if let Event::Sending(ticket) = event {
                let (to, id) = (ticket.to.0, ticket.id);
                let mut out = io::stdout().lock();
                writeln!(out, "\nnamed {to} {:x} {}", id.run, id.serial).unwrap();
                out.flush().unwrap();
            }
        });
        unreachable!("the write ends the process");
    }
    let here = module_path!().split_once("::").unwrap().1;
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .arg("--exact")
        .arg(format!(
            "{here}::a_process_that_ends_inside_its_write_has_told_the_name"
        ))
        .args(["--test-threads=1", "--nocapture"])
        .env(ENDS, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let quiet = crate::bind::fixture::spawn_quiet();
    let child = child.spawn().unwrap();
    drop(quiet);
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(ENDED),
        "the process ends in its write"
    );
    let said = String::from_utf8(out.stdout).unwrap();
    let named: Vec<_> = said
        .lines()
        .filter(|line| line.starts_with("named"))
        .collect();
    // Serial 1 is the ask that proved the route.
    assert_eq!(
        named,
        ["named 1 6142 2"],
        "the name stands in the record of a process that ended in the write"
    );
}

/// Each end of an immediate send: the name and the bytes on the wire then, and what comes back.
#[test]
fn a_name_goes_ahead_of_its_write_and_the_outcome_behind_it() {
    let writes = [
        Ok(99),
        Err(ErrorKind::WouldBlock.into()),
        Ok(5),
        Ok(99),
        Ok(6),
    ];
    let ends = [Err(ErrorKind::BrokenPipe.into())];
    let out = RefCell::new(Vec::with_capacity(1 << 8));
    let (mut link, at) = (open(&[ONE, TWO], 1), Instant::now());
    routed_at(&mut link, ONE, Tape::new(&[]).writing(&writes, &out), at);
    routed_at(&mut link, TWO, Tape::new(&[]).writing(&ends, &out), at);
    let send = |link: &mut Caller<Tape<'_>>, to, body: &[u8]| {
        let mut named = None;
        let end = link.send_now(to, body, |event| {
            if let Event::Sending(ticket) = event {
                assert_eq!((ticket.to, ticket.id.run), (to, RUN));
                let first = named.replace((ticket.id.serial, out.borrow().len()));
                assert!(first.is_none(), "a packet is named once");
            }
        });
        let (outcome, ticket) = match end {
            Ok(ticket) => ("whole", ticket),
            Err(NowError::Dropped(ticket, Unsent::Blocked)) => ("dropped: no room", ticket),
            Err(NowError::Dropped(ticket, Unsent::InProgress)) => ("dropped: behind", ticket),
            Err(NowError::Dropped(ticket, Unsent::Stream(_))) => ("dropped: broken", ticket),
            Err(NowError::Dropped(ticket, Unsent::Short(6))) => ("short", ticket),
            Err(other) => panic!("unexpected {other:?}"),
        };
        (named, ticket.id.serial, outcome)
    };
    let before = allocations();
    // Serials 1 and 2 are the asks that proved the two routes.
    let first = [send(&mut link, ONE, b"a"), send(&mut link, ONE, b"b")];
    let queued = link.queue(ONE, b"later").unwrap();
    turn_at(&mut link, at, |_| {});
    let behind = send(&mut link, ONE, b"c");
    turn_at(&mut link, at, |_| {});
    let last = [send(&mut link, ONE, b"d"), send(&mut link, TWO, b"e")];
    let cost = allocations() - before;
    assert_eq!(
        first,
        [
            (Some((3, 0)), 3, "whole"),
            (Some((4, 48)), 4, "dropped: no room")
        ]
    );
    assert_eq!(queued.id.serial, 5);
    assert_eq!(behind, (Some((6, 53)), 6, "dropped: behind"));
    assert_eq!(
        last,
        [
            (Some((7, 100)), 7, "short"),
            (Some((8, 106)), 8, "dropped: broken")
        ]
    );
    assert_eq!(cost, 0);
}

/// A connection of a drawn play.
struct Conn {
    inbox: Shared,
    sent: Vec<u64>,
    /// Turns that read its peer since it was attached or, for an old one, since the next one was.
    turns: usize,
    /// Its peer dialled anew, and the link closed it at once for the place that the new one took.
    displaced: bool,
}

/// One peer of a drawn play, with the frames that the caller keeps for it.
struct Drawn {
    seat: Seat,
    /// How many frames it sends in a turn: some at times, always one, or more than have a place.
    /// The last two go on sending on an old connection, one frame a turn.
    pace: Pace,
    /// Its connections, the newest last.
    conns: Vec<Conn>,
    /// The link routes on the newest connection.
    routed: bool,
    sent: u64,
    places: usize,
    kept: usize,
    /// Turns that read some peer and not this one, which had a readable frame and a place.
    passed: usize,
    /// Turns that read this peer and not its newest connection, which had bytes to read and did
    /// not have the route. They count anew behind the end of the old one.
    waits: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Pace {
    AtTimes,
    One,
    Flood,
}

impl Drawn {
    fn send(&mut self, conn: usize, family: &[u8; 4], body: &[u8]) {
        self.sent += 1;
        let frame = fixture(family, 1, VOLUME, self.seat, self.sent, body);
        self.conns[conn].inbox.borrow_mut().send(self.sent, &frame);
        self.conns[conn].sent.push(self.sent);
    }

    /// Bytes that the link can read, and the reads that it made.
    fn there(&self) -> (usize, usize) {
        self.conns.iter().fold((0, 0), |(bytes, calls), conn| {
            let inbox = conn.inbox.borrow();
            let open = if inbox.gone { 0 } else { inbox.bytes.len() };
            (bytes + open, calls + inbox.calls)
        })
    }
}

/// Peers send, end and dial anew, the caller's places fill and come free, and reads and frames
/// fall across the cutoff, all as drawn. Some peers send one frame a turn or flood the link, also
/// on a connection that they have replaced. Each frame that a read brought whole is heard once,
/// in the order of receipt and with a place for it. What is not heard stayed unread on a
/// connection that the link closed behind eight turns or for the place that a newer one took. No
/// peer with a frame and a place is passed by in more turns than there are others, and no newer
/// connection in more turns that read its peer than there can be connections beside it.
#[test]
fn drawn_plays_keep_the_order_of_receipt_and_the_places() {
    let ms = Duration::from_millis;
    let (mut full, mut broken, mut late, mut again) = (0, 0, 0, 0);
    let (mut passed, mut kept) = (0, 0);
    for seed in 1..=3_000_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let receipts = receipts();
        // Its peers dial from the higher or from the lower seat.
        let local = [LOCAL, Seat(9)][seed as usize % 2];
        let limits = Limits {
            max_body: 100,
            queued: 2,
            // One read takes all that a peer sends while its reads fall behind the cutoff.
            frames_per_turn: 60,
            owed_ms: NonZeroU32::new(1_000).unwrap(),
        };
        let mut budget = EngineBudget::unlimited();
        let seats = [ONE, TWO, THREE];
        let mut link =
            Caller::new(Link::open(VOLUME, local, RUN, &seats, limits, &mut budget).unwrap());
        let clock = Cell::new(Instant::now());
        let mut inboxes = routes(&mut link, seats, &receipts, clock.get()).into_iter();
        let mut peers = seats.map(|seat| Drawn {
            seat,
            pace: [Pace::AtTimes, Pace::One, Pace::Flood][dice.roll(3) as usize],
            conns: vec![Conn {
                inbox: inboxes.next().unwrap(),
                sent: Vec::new(),
                turns: 0,
                displaced: false,
            }],
            routed: true,
            sent: 0,
            places: 1 + dice.roll(4) as usize,
            kept: 0,
            passed: 0,
            waits: 0,
        });
        let mut heard: Vec<Name> = Vec::new();
        let mut held = false;
        for step in 0.. {
            let over = step >= 60;
            if over && !held && peers.iter().all(|peer| peer.there().0 == 0) {
                break;
            }
            assert!(step < 400, "play {seed}: heard {heard:?}");
            // Whether each new connection waits for a place alone, so that no bound may run out.
            let mut stall = true;
            for peer in &mut peers {
                let done = if over { 4 } else { dice.roll(3) as usize };
                peer.kept -= peer.kept.min(done);
                let held = peer.kept == peer.places;
                full += usize::from(held);
                assert!(link.room(peer.seat, peer.places - peer.kept));
                let new = peer.conns.len() - 1;
                let there = peer.conns[new].inbox.borrow().bytes.len();
                let speaks = peer.routed || peer.conns[new].inbox.borrow().answered;
                let more = match peer.pace {
                    _ if over || !speaks => 0,
                    Pace::AtTimes => dice.roll(3),
                    Pace::One => 1,
                    Pace::Flood => 6 * u64::from(there < 600),
                };
                for _ in 0..more {
                    peer.send(new, b"KSLK", &[b'b'; 100][..dice.roll(101) as usize]);
                }
                if peer.pace != Pace::AtTimes && !over {
                    for old in 0..new {
                        if !peer.conns[old].inbox.borrow().gone {
                            peer.send(old, b"KSLK", b"old");
                        }
                    }
                }
                // The link's ask failed on this one, and all that the peer had sent there is read.
                let given_up = {
                    let inbox = peer.conns[new].inbox.borrow();
                    !peer.routed && inbox.broken && inbox.bytes.is_empty()
                };
                if given_up || peer.routed && !over && dice.roll(12) == 0 {
                    let (inbox, line) = line(peer.seat, &receipts);
                    inbox.borrow_mut().broken = !over && dice.roll(4) == 0;
                    let gone = peer.conns.iter().map(|conn| conn.inbox.borrow().gone);
                    let gone: Vec<_> = gone.collect();
                    let taken = link.attach(peer.seat, line, clock.get());
                    // A frame that a cutoff holds back keeps its connection's place.
                    if !matches!(taken, Err(AttachError::CandidateBusy)) {
                        taken.unwrap();
                        if peer.routed {
                            let mut old = peer.conns[new].inbox.borrow_mut();
                            old.closed = peer.pace == Pace::AtTimes;
                            old.broken = held || dice.roll(2) == 0;
                            broken += usize::from(held);
                        }
                        peer.conns[new].turns = 0;
                        for (conn, gone) in peer.conns.iter_mut().zip(gone) {
                            conn.displaced |= !gone && conn.inbox.borrow().gone;
                        }
                        peer.conns.push(Conn {
                            inbox,
                            sent: Vec::new(),
                            turns: 0,
                            displaced: false,
                        });
                        peer.send(new + 1, b"KSLD", b"n");
                        peer.routed = false;
                    }
                    again += usize::from(given_up);
                }
                stall &= peer.routed || held;
                if dice.roll(2) == 0 {
                    let _ = link.queue(peer.seat, b"own");
                }
            }
            let gone = if stall && dice.roll(4) == 0 {
                700
            } else {
                dice.roll(9)
            };
            clock.set(clock.get() + ms(gone));
            let before = peers.each_ref().map(Drawn::there);
            let new = peers.each_ref().map(|peer| {
                let inbox = peer.conns.last().unwrap().inbox.borrow();
                (!inbox.gone && !inbox.bytes.is_empty()).then_some(inbox.calls)
            });
            // One look at the clock in eight moves it on, now and then past the cutoff.
            let turn = link.turn(
                clock.get() + ms(9),
                || {
                    clock.set(clock.get() + ms(3 * u64::from(dice.roll(8) == 0)));
                    clock.get()
                },
                |event| match event {
                    Event::Packet(p) => {
                        heard.push((p.from, p.id.serial));
                        let peer = &mut peers[usize::from(p.from.0) - 1];
                        peer.kept += 1;
                        assert!(
                            peer.kept <= peer.places,
                            "play {seed}: a frame without a place"
                        );
                    }
                    Event::Promoted(seat, _) => {
                        let peer = &mut peers[usize::from(seat.0) - 1];
                        peer.routed = true;
                    }
                    Event::SendsEnd(seat, fault) if !matches!(fault, Fault::Superseded) => {
                        peers[usize::from(seat.0) - 1].waits = 0;
                    }
                    _ => (),
                },
            );
            held = !turn.waiting.is_empty();
            late += usize::from(held);
            let calls = peers.each_ref().map(|peer| peer.there().1);
            let any = (0..3).any(|i| calls[i] != before[i].1);
            for (i, peer) in peers.iter_mut().enumerate() {
                let read = calls[i] != before[i].1;
                if read || before[i].0 == 0 || peer.kept == peer.places {
                    peer.passed = 0;
                } else if any {
                    peer.passed += 1;
                    passed += 1;
                    assert!(
                        peer.passed < 3,
                        "play {seed}: {:?} is passed by in a third turn",
                        peer.seat
                    );
                }
                for conn in &mut peer.conns {
                    conn.turns += usize::from(read && !conn.inbox.borrow().gone);
                }
                let calls = peer.conns.last().unwrap().inbox.borrow().calls;
                if peer.routed || new[i].is_none_or(|before| calls != before) {
                    peer.waits = 0;
                } else if read {
                    peer.waits += 1;
                    assert!(
                        peer.waits <= 2,
                        "play {seed}: the new connection of {:?} waits in a third turn",
                        peer.seat
                    );
                }
            }
        }
        assert_eq!(
            heard,
            *receipts.borrow(),
            "play {seed}: the order of receipt"
        );
        for Drawn {
            seat, conns, pace, ..
        } in &peers
        {
            // Such a peer sends nothing more on an old connection, so that is most often read out.
            let read = conns.iter().all(|conn| conn.inbox.borrow().ends.is_empty());
            kept += usize::from(*pace == Pace::AtTimes && read);
            for Conn {
                inbox,
                sent,
                turns,
                displaced,
            } in conns
            {
                let own = heard
                    .iter()
                    .filter(|(from, serial)| from == seat && sent.contains(serial));
                let left = &inbox.borrow().ends;
                let own = own.map(|(_, serial)| *serial);
                assert!(
                    own.chain(left.iter().map(|(_, serial)| *serial))
                        .eq(sent.iter().copied()),
                    "play {seed}: all frames of {seat:?} in their order: {heard:?}"
                );
                assert!(
                    left.is_empty() || *displaced || *turns >= 7,
                    "play {seed}: {} frames of {seat:?} unread behind {turns} turns",
                    left.len()
                );
            }
        }
    }
    assert!(
        [full, broken, late, again, passed, kept]
            .iter()
            .all(|n| *n > 1_000),
        "the draws reach each state: {full} {broken} {late} {again} {passed} {kept}"
    );
}
