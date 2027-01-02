//! Every short schedule of a small cell, played on the links themselves: what breaks between two
//! hosts and when, and what each caller gives its turns. Behind the last break the callers go on
//! in the same way and each new dial works. Two numbers come out of a play: the turns that pass a
//! readable connection by, and the slots in which a host hears nothing new from one that is up.

use super::*;

/// Milliseconds of one slot of a host.
const PERIOD: u64 = 10;
/// A connection takes no more while this many bytes wait for its receiver.
const WINDOW: usize = 150;

#[derive(Clone, Copy, Debug)]
enum Break {
    /// The connections of the two hosts bring what is there, and nothing more.
    Silence,
    /// The same toward this host alone.
    OneWay(usize),
    /// Their connections bring this host what is there, and find no room for more.
    Full(usize),
    /// Both ends of their connections read an error.
    Reset,
    /// This host begins anew. Its peers read the end of its connections, or those fall silent.
    Restart(usize, bool),
}

const BREAKS: [Break; 8] = [
    Break::Silence,
    Break::OneWay(0),
    Break::OneWay(1),
    Break::Reset,
    Break::Restart(0, false),
    Break::Restart(1, false),
    Break::Restart(0, true),
    Break::Restart(1, true),
];

/// Where the time of a turn ends ahead of its work.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    Read,
    Frame,
}

/// What a caller gives a host in one slot: a turn that names no places, and at the same instant
/// one that names a place for each peer.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Give {
    drains: bool,
    place: bool,
    cut: Option<Cut>,
}

const fn give(drains: bool, place: bool, cut: Option<Cut>) -> Give {
    Give { drains, place, cut }
}

const GIVES: [Give; 5] = [
    give(false, true, None),
    give(true, true, None),
    give(false, true, Some(Cut::Read)),
    give(true, true, Some(Cut::Read)),
    give(false, true, Some(Cut::Frame)),
];

#[derive(Clone, Debug)]
struct Schedule {
    /// Two, or three with one that nothing befalls.
    hosts: usize,
    /// Slots that a peer may owe a frame.
    bound: u64,
    /// The slots from the one before to each break.
    breaks: Vec<(u64, Break)>,
    /// The even and the odd slots of the first two hosts.
    gives: [[Give; 2]; 2],
    /// Slots from the dial of each of these two to its connection.
    connect: [u64; 2],
    /// The host whose dials all fail.
    refused: Option<usize>,
    /// The first writes on a dialled connection that find no room.
    blocks: u32,
    /// The slots to each break behind the first count from the next dial that a host asks for.
    in_redial: bool,
    traffic: Traffic,
}

/// What the two hosts send each other in a slot, and how their connections take and bring it.
#[derive(Clone, Copy, Debug)]
struct Traffic {
    /// A frame goes into the queue of this host.
    queued: [bool; 2],
    /// This host writes a frame at once, ahead of its turn.
    at_once: [bool; 2],
    /// The unread bytes toward each host that find room, from the first break on and on the connections
    /// that it met, where that is less than [`WINDOW`]. A write fills it in part.
    window: Option<usize>,
    /// The sender hears of new room between its next two writes.
    late: bool,
    /// Every so many reads bring one byte, however many are there.
    short: Option<u64>,
    /// This host names a place in each so many slots alone. The turns between them pass each connection by.
    every: [u64; 2],
}

const QUEUED: Traffic = Traffic {
    queued: [true; 2],
    at_once: [false; 2],
    window: None,
    late: false,
    short: None,
    every: [1; 2],
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Worst {
    /// The most turns in a row that had a place and time for a read and passed one connection by
    /// that had something to read.
    passed: u64,
    /// The most slots behind the last break in which a host heard no frame made behind it.
    silent: u64,
}

/// One end of a connection, which counts the reads made here.
struct Watched {
    side: Side,
    reads: Rc<Cell<u64>>,
    blocks: u32,
    traffic: Traffic,
    /// The last write filled the window, and no word of a read has come since.
    full: bool,
}

impl Read for Watched {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        let short = |every| self.reads.get().is_multiple_of(every);
        let most = if self.traffic.short.is_some_and(short) {
            1
        } else {
            out.len()
        };
        self.side.read(&mut out[..most])
    }
}

impl Write for Watched {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let wire = self.side.wire.borrow();
        let (there, window) = (wire.toward[1 - self.side.me].len(), wire.window);
        drop(wire);
        if self.blocks != 0 || there >= WINDOW {
            self.blocks = self.blocks.saturating_sub(1);
            return Err(ErrorKind::WouldBlock.into());
        }
        let Some(window) = window else {
            return self.side.write(bytes);
        };
        if there >= window || self.full {
            self.full = there >= window;
            return Err(ErrorKind::WouldBlock.into());
        }
        let n = self.side.write(&bytes[..bytes.len().min(window - there)])?;
        self.full = self.traffic.late && there + n == window;
        Ok(n)
    }

    fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
        let parts: Vec<_> = parts.iter().flat_map(|part| part.to_vec()).collect();
        self.write(&parts)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Watched {
    fn prepare(&self) -> io::Result<()> {
        Ok(())
    }
}

/// A connection as the search sees it, by the lower and the higher seat of its ends.
struct Watch {
    hosts: [usize; 2],
    wire: Rc<RefCell<Wire>>,
    reads: [Rc<Cell<u64>>; 2],
    /// The present life of each host has taken its end.
    held: [bool; 2],
    passed: [u64; 2],
}

struct Offer {
    due: u64,
    to: usize,
    from: usize,
    dialled: bool,
    end: Watched,
}

fn run(schedule: &Schedule, slots: u64) -> Worst {
    let hosts = schedule.hosts;
    let clock = Rc::new(Cell::new(0));
    let boot = Instant::now();
    let at = |slot: u64| boot + Duration::from_millis(slot * PERIOD);
    let peers = |me: usize| (0..hosts).filter(move |peer| *peer != me);
    let open = |me: usize, run: u64| {
        let limits = Limits {
            max_body: 8,
            queued: 2,
            frames_per_turn: 1,
            owed_ms: NonZeroU32::new((schedule.bound * PERIOD) as u32).unwrap(),
        };
        let roster: Vec<_> = peers(me).map(|peer| Seat(peer as u8)).collect();
        let (seat, mut budget) = (Seat(me as u8), EngineBudget::unlimited());
        Link::open(Lineage([7; 16]), seat, run, &roster, limits, &mut budget).unwrap()
    };
    let mut lives = vec![1; hosts];
    let mut links: Vec<_> = (0..hosts).map(|me| open(me, 1)).collect();
    let mut watches: Vec<Watch> = Vec::new();
    let mut offers: Vec<Offer> = Vec::new();
    let mut breaks = schedule.breaks.iter();
    let mut next = breaks.next().map(|(gap, what)| (*gap, *what));
    let (mut slot, mut calm, mut worst) = (0, 0, Worst::default());
    // The slots from the next dial to the break that waits for it.
    let mut waits = None;
    // The slot in which each host heard the last new frame of each other one.
    let mut heard = vec![0; hosts * hosts];
    while next.is_some() || slot < calm + slots {
        slot += 1;
        clock.set(slot);
        if let Some((_, what)) = next.filter(|(when, _)| *when == slot) {
            if let Break::Restart(host, _) = what {
                lives[host] += 1;
                links[host] = open(host, lives[host]);
                offers.retain(|offer| offer.to != host && offer.from != host);
            }
            for watch in &mut watches {
                let mut wire = watch.wire.borrow_mut();
                if calm == 0 {
                    wire.window = schedule.traffic.window;
                }
                match what {
                    Break::Restart(host, told) => {
                        let Some(end) = watch.hosts.iter().position(|h| *h == host) else {
                            continue;
                        };
                        watch.held[end] = false;
                        if !told {
                            wire.silent = true;
                            wire.closed[end] = None;
                        }
                    }
                    _ if watch.hosts != [0, 1] => (),
                    Break::OneWay(to) if wire.lost_to.is_none_or(|lost| lost == to) => {
                        wire.lost_to = Some(to);
                    }
                    Break::Silence | Break::OneWay(_) => wire.silent = true,
                    Break::Full(to) => wire.room[to] = Some(0),
                    Break::Reset => wire.reset = true,
                }
            }
            (calm, heard) = (slot, vec![slot; hosts * hosts]);
            next = breaks.next().map(|(gap, what)| (slot + gap, *what));
            if schedule.in_redial {
                waits = next.take().map(|(when, what)| (when - slot, what));
            }
        }
        for me in 0..hosts {
            let link = &mut links[me];
            for offer in offers.extract_if(.., |offer| offer.due <= slot && offer.to == me) {
                for watch in &mut watches {
                    if Rc::ptr_eq(&watch.wire, &offer.end.side.wire) {
                        watch.held[offer.end.side.me] = true;
                    }
                }
                let peer = Seat(offer.from as u8);
                if offer.dialled {
                    let _ = link.dialled(peer, offer.end, b"b", at(slot));
                } else {
                    let _ = link.attach(peer, offer.end, at(slot));
                }
            }
            for peer in peers(me) {
                let (to, body) = (Seat(peer as u8), slot.to_le_bytes());
                let of = |kind: [bool; 2]| kind.get(me).is_none_or(|on| *on);
                if hosts == 2 && of(schedule.traffic.at_once) {
                    let _ = link.send_now(to, &body, |_| {});
                }
                if of(schedule.traffic.queued) {
                    let _ = link.queue(to, &body);
                }
            }
            let give = match schedule.gives.get(me) {
                Some(gives) => gives[slot as usize % 2],
                None => GIVES[0],
            };
            let mut dials = vec![false; hosts];
            let named = schedule
                .traffic
                .every
                .get(me)
                .is_none_or(|every| slot.is_multiple_of(*every));
            for place in [give.drains.then_some(false), give.place.then_some(named)] {
                let Some(place) = place else { continue };
                for peer in peers(me) {
                    link.room(Seat(peer as u8), usize::from(place));
                }
                let own = |watch: &Watch| watch.hosts.iter().position(|host| *host == me);
                let reads = |watch: &Watch| own(watch).map_or(0, |end| watch.reads[end].get());
                let total = || watches.iter().map(reads).sum::<u64>();
                let there = |watch: &Watch| {
                    let end = own(watch)?;
                    let there = watch.held[end] && watch.wire.borrow().readable(end, slot);
                    there.then(|| reads(watch))
                };
                let before: Vec<_> = watches.iter().map(there).collect();
                let (first, frames) = (total(), Cell::new(0));
                let turn = link.turn(
                    at(slot + 1),
                    || {
                        let over = match give.cut.filter(|_| place) {
                            Some(Cut::Read) => total() != first,
                            Some(Cut::Frame) => frames.get() != 0,
                            None => false,
                        };
                        at(slot + u64::from(over))
                    },
                    |event| {
                        if let Event::Packet(p) = event {
                            frames.set(frames.get() + 1);
                            let from = usize::from(p.from.0);
                            let made = p.body.try_into().map_or(0, u64::from_le_bytes);
                            if p.id.run == lives[from] && made >= calm {
                                heard[me * hosts + from] = slot;
                            }
                        }
                    },
                );
                for peer in peers(me) {
                    dials[peer] |= turn.dial.contains(Seat(peer as u8));
                }
                if !place || total() == first {
                    continue;
                }
                for (watch, before) in watches.iter_mut().zip(before) {
                    let Some(end) = watch.hosts.iter().position(|host| *host == me) else {
                        continue;
                    };
                    let open = watch.wire.borrow().closed[end].is_none();
                    let passed = open && before == Some(watch.reads[end].get());
                    watch.passed[end] = if passed { watch.passed[end] + 1 } else { 0 };
                    worst.passed = worst.passed.max(watch.passed[end]);
                }
            }
            let dials = |peer: &usize| dials[*peer] && schedule.refused != Some(me);
            for peer in peers(me).filter(dials) {
                if let Some((gap, what)) = waits.take() {
                    next = Some((slot + gap, what));
                }
                let hosts = [me.min(peer), me.max(peer)];
                let reads: [Rc<Cell<u64>>; 2] = Default::default();
                let mut ends = wire(&clock, false).map(|side| Watched {
                    reads: reads[side.me].clone(),
                    blocks: u32::from(hosts[side.me] == me) * schedule.blocks,
                    traffic: schedule.traffic,
                    full: false,
                    side,
                });
                watches.push(Watch {
                    hosts,
                    wire: ends[0].side.wire.clone(),
                    reads,
                    held: [false; 2],
                    passed: [0; 2],
                });
                ends.rotate_left(usize::from(me > peer));
                let due = slot + schedule.connect.get(me).copied().unwrap_or(1);
                for (end, (to, from)) in ends.into_iter().zip([(me, peer), (peer, me)]) {
                    offers.push(Offer {
                        due,
                        to,
                        from,
                        dialled: to == me,
                        end,
                    });
                }
            }
        }
        for me in 0..hosts {
            for from in peers(me) {
                worst.silent = worst.silent.max(slot - heard[me * hosts + from]);
            }
        }
    }
    worst
}

/// A host has up to three connections of a peer, and a turn that has a place and time reads the one
/// that has waited longest. So two turns at most pass one by, or five where a second peer uses the
/// time of each other turn. Behind the last break each host hears a new frame of the other within 64
/// slots: some two bounds until both have noticed the silence and closed a dial that broke under
/// way, and the turns that a dial, its two asks and the frames ahead of a new one wait for. Where one
/// direction is lost and the dials of the host that notices all fail, the other one has its two bounds
/// by the ask that it hears and by its own that has no answer.
#[test]
fn each_connection_has_its_turn_and_hosts_that_are_up_hear_each_other() {
    const BOUND: u64 = 12;
    let mut breaks = vec![(vec![], None)];
    for gap in 1..=10 {
        breaks.extend(BREAKS.map(|what| (vec![(gap, what)], None)));
        for to in [0, 1] {
            let ways = [Break::OneWay(to), Break::Full(to)];
            breaks.extend(ways.map(|what| (vec![(gap, what)], Some(to))));
        }
    }
    for (hosts, passes) in [(2, 2), (3, 5)] {
        for (breaks, refused) in &breaks {
            for (low, high) in GIVES.iter().flat_map(|low| GIVES.map(|high| (*low, high))) {
                for (connect, blocks) in [([1, 1], 0), ([1, 3], 4), ([3, 1], 4)] {
                    let schedule = Schedule {
                        hosts,
                        bound: BOUND,
                        breaks: breaks.clone(),
                        gives: [[low; 2], [high; 2]],
                        connect,
                        refused: *refused,
                        blocks,
                        in_redial: false,
                        traffic: QUEUED,
                    };
                    let worst = run(&schedule, 100);
                    assert!(
                        worst.passed <= passes && worst.silent <= 64,
                        "{worst:?} in {schedule:?}"
                    );
                }
            }
        }
    }
}

/// One direction is lost, and later the same one or the other, while one host's dials all fail. The
/// second break can fall on the dial that the first one made, on a path that is left while the peer
/// still sends there, and between an ask and its answer.
#[test]
fn a_second_loss_behind_the_first_is_noticed_too() {
    let ways = [0, 1]
        .map(|to| [Break::OneWay(to), Break::Full(to)])
        .concat();
    let gives = [(0, 2), (2, 2), (3, 0)].map(|(low, high)| [[GIVES[low]; 2], [GIVES[high]; 2]]);
    for (first, second) in ways
        .iter()
        .flat_map(|first| ways.iter().map(move |way| (*first, *way)))
    {
        for (gap, refused) in (1..=60).flat_map(|gap| [(gap, 0), (gap, 1)]) {
            for (gives, connect) in gives
                .iter()
                .flat_map(|gives| [(*gives, [1, 2]), (*gives, [3, 1])])
            {
                let schedule = Schedule {
                    hosts: 2,
                    bound: 12,
                    breaks: vec![(6, first), (gap, second)],
                    gives,
                    connect,
                    refused: Some(refused),
                    blocks: 0,
                    in_redial: false,
                    traffic: QUEUED,
                };
                let worst = run(&schedule, 100);
                assert!(worst.silent <= 64, "{worst:?} in {schedule:?}");
            }
        }
    }
}

/// Toward one host each byte is lost, and that host's dials fail. Toward the other one a connection
/// has room for one frame of 55 bytes or for a part of one, or more frames come in a slot than have a
/// place. So the next room is always asked for by a frame of the caller too. The ask still takes it.
/// One frame a slot and room for all leave the deaf host 31 slots: two bounds, a dial, and its two
/// round trips. The ask and the answer wait for at most two slots each where one frame has room, for
/// five each where they go in three parts, and for five in all behind the frames that have no place.
/// Where the hosts name a place in every second slot alone, a frame comes in each slot between, and
/// what the connection holds goes ahead of the ask and of the answer: 49 slots in all.
#[test]
fn no_traffic_holds_up_the_ask_of_a_host_that_hears_nothing() {
    let narrow = Traffic {
        window: Some(55),
        ..QUEUED
    };
    let both = [true; 2];
    let cases = [
        (QUEUED, 31),
        (narrow, 35),
        (
            Traffic {
                late: true,
                ..narrow
            },
            35,
        ),
        (
            Traffic {
                window: Some(20),
                late: true,
                ..QUEUED
            },
            41,
        ),
        (
            Traffic {
                every: [2; 2],
                ..QUEUED
            },
            49,
        ),
        (
            Traffic {
                at_once: both,
                ..QUEUED
            },
            36,
        ),
        (
            Traffic {
                queued: [false; 2],
                at_once: both,
                ..QUEUED
            },
            36,
        ),
    ];
    for (deaf, (traffic, most)) in [0, 1]
        .into_iter()
        .flat_map(|deaf| cases.map(|case| (deaf, case)))
    {
        for cut in 16..28 {
            let schedule = Schedule {
                hosts: 2,
                bound: 12,
                breaks: vec![(cut, Break::OneWay(deaf))],
                gives: [[GIVES[0]; 2]; 2],
                connect: [1; 2],
                refused: Some(deaf),
                blocks: 0,
                in_redial: false,
                traffic,
            };
            let worst = run(&schedule, 100);
            assert!(worst.silent <= most, "{worst:?} in {schedule:?}");
        }
    }
}

/// The first break takes one direction. The next one comes in each of the 16 slots behind the dial
/// that the first one caused: ahead of its connection, with the beat or an ask or its answer under
/// way, or behind the move of the route. Both hosts send in each slot what waits, and at once too.
/// Behind the second break the hosts have their two bounds, one more in which a dial that broke
/// keeps the next one back, and seven slots for that one.
#[test]
fn a_second_break_in_the_redial_leaves_no_host_unheard() {
    let ways = [0, 1]
        .map(|to| [Break::OneWay(to), Break::Full(to)])
        .concat();
    let seconds = [&ways[..], &[Break::Reset, Break::Silence]].concat();
    let sends = [
        (false, None),
        (true, None),
        (false, Some(55)),
        (true, Some(55)),
    ];
    for (first, second) in ways
        .iter()
        .flat_map(|first| seconds.iter().map(move |second| (*first, *second)))
    {
        for (gap, refused) in (1..=16).flat_map(|gap| [(gap, 0), (gap, 1)]) {
            for (connect, (at_once, window)) in [[1, 3], [3, 1]]
                .into_iter()
                .flat_map(|connect| sends.map(|sends| (connect, sends)))
            {
                let schedule = Schedule {
                    hosts: 2,
                    bound: 12,
                    breaks: vec![(16, first), (gap, second)],
                    gives: [[GIVES[0]; 2]; 2],
                    connect,
                    refused: Some(refused),
                    blocks: 0,
                    in_redial: true,
                    traffic: Traffic {
                        at_once: [at_once; 2],
                        window,
                        late: true,
                        ..QUEUED
                    },
                };
                let worst = run(&schedule, 100);
                assert!(worst.silent <= 43, "{worst:?} in {schedule:?}");
            }
        }
    }
}
