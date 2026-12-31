//! The frames of one body leave a send round with the same bytes, in the same order and under the same stops whether the round takes them as a run or whole.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::*;
use crate::net::owner_tests::{OWNER, PRINCIPALS, Whole};
use crate::net::put_tests::{Drawn, Scene, scene_drawn};
use crate::net::requests::RequestTable;
use crate::net::serve::{ChunkInput, Fragment, GetOutcome, Manifest, ReadEnd};
use crate::net::serve_tests::{CONFIG, Core, get, payload};

const FRAGMENT: usize = FRAGMENT_LEN as usize;

/// The bytes ahead of a record's payload, by which a read's commands cut the payload off its fragments' edges.
const HEADER: usize = 160;

/// How a round takes a batch's frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Run,
    Whole,
}

/// Counts the frames that a round took inside a run.
struct Counted<F> {
    frames: F,
    followed: usize,
}

impl<'c, 'a, F: Frames<'c, 'a> + Iterator<Item = Out<'c, 'a>>> Iterator for Counted<&mut F> {
    type Item = Out<'c, 'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.frames.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.frames.size_hint()
    }
}

impl<'c, 'a, F: Frames<'c, 'a> + Iterator<Item = Out<'c, 'a>>> Frames<'c, 'a> for Counted<&mut F> {
    fn follow<'b>(&mut self, payload: &mut [Payload<'b, 'a>; 2]) -> Option<Fragment>
    where
        'c: 'b,
    {
        let fragment = self.frames.follow(payload)?;
        self.followed += 1;
        Some(fragment)
    }
}

/// The serving clock reads inside its window while `open` holds and past every window behind it.
struct Window(Rc<Cell<bool>>);

impl crate::storage::ServingClock for Window {
    fn now_us(&self) -> Option<u64> {
        Some(if self.0.get() { 20 } else { u64::MAX })
    }
}

/// A transport that fails its first `fails` calls and takes at most `takes` datagrams of a later one. The serving window closes inside the call `closes`, counted from one.
struct Script {
    fails: usize,
    takes: usize,
    closes: usize,
    open: Rc<Cell<bool>>,
    offered: Vec<usize>,
    sent: Vec<(PeerId, Vec<u8>)>,
}

impl<'a> Datagrams<'a> for Script {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'a>,
        _: &mut [Option<PacketLease<'p>>],
        _: &mut [Received],
    ) -> Result<usize, DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.offered.push(batch.len());
        if self.offered.len() == self.closes {
            self.open.set(false);
        }
        if self.offered.len() <= self.fails {
            return Err(DatagramError::Failed { code: None });
        }
        let taken = batch.len().min(self.takes);
        for datagram in &batch[..taken] {
            let [first, second] = datagram.payload.each_ref().map(|part| part.bytes());
            let bytes = [datagram.header, first, second].concat();
            self.sent.push((datagram.peer, bytes));
        }
        Ok(taken)
    }
}

/// What one poll of the transfer core left behind it.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    settled: usize,
    offered: Vec<usize>,
    sent: Vec<(PeerId, Vec<u8>)>,
    failed: u64,
    next_sequence: Result<u64, SessionReject>,
}

/// The transport's script and the session's next sequence ahead of a poll.
#[derive(Debug, Clone, Copy)]
struct Turn {
    fails: usize,
    takes: usize,
    closes: usize,
    sequence: u64,
}

const TURN: Turn = Turn {
    fails: 0,
    takes: usize::MAX,
    closes: 0,
    sequence: 100,
};

/// One poll of `core` through the owner's sender, and the frames that its round took inside runs.
fn leave(
    scene: &mut Scene<'_, '_>,
    core: &mut Core<Box<[u8]>>,
    way: Way,
    turn: Turn,
) -> (Left, usize) {
    let open = Rc::new(Cell::new(true));
    scene
        .owner
        .set_serving_clock(Box::new(Window(Rc::clone(&open))));
    scene.owner.sessions.set_send(PeerId(0), turn.sequence);
    let mut transport = Script {
        fails: turn.fails,
        takes: turn.takes,
        closes: turn.closes,
        open,
        offered: Vec::new(),
        sent: Vec::new(),
    };
    let mut headers = [[0u8; HEADER_LEN]; SEND_ROUND];
    let owner = &mut scene.owner;
    let failed = owner.report.failed;
    let mut sender = Sender {
        volume: &owner.volume,
        token: owner.volume.serving_token(),
        crc: owner.crc,
        ring: &owner.ring,
        sessions: &mut owner.sessions,
        endpoint: owner.config.endpoint,
        transport: &mut transport,
        headers: &mut headers,
        exhausted: &mut owner.exhausted,
        report: &mut owner.report,
        denied: None,
    };
    let mut followed = 0;
    let settled = (core.serve).poll(&mut core.requests, 0, SEND_ROUND, |frames| match way {
        Way::Whole => sender.send(&mut Whole(frames)),
        Way::Run => {
            let mut counted = Counted {
                frames,
                followed: 0,
            };
            let settled = sender.send(&mut counted);
            followed = counted.followed;
            settled
        }
    });
    owner.exhausted.clear();
    let left = Left {
        settled,
        offered: transport.offered,
        sent: transport.sent,
        failed: owner.report.failed - failed,
        next_sequence: owner.sessions.next_sequence(PeerId(0)),
    };
    (left, followed)
}

fn empty_core() -> Core<Box<[u8]>> {
    let table = RequestTable::new(16, 2, 16);
    let mut budget = EngineBudget::new(1 << 22);
    Core::new(CONFIG, table, 2, SEND_ROUND as u32, 0, 32, &mut budget).expect("the budget holds it")
}

fn manifest(body: usize) -> Manifest {
    Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: body as u32,
    }
}

/// Hands request `id` of peer 0 the chunk that holds bytes `held` of its body of `body` bytes. With `rows`, the chunk brings the checksum and the digest of every fragment that lies whole in it, as a checking thread hands them over.
fn hand(
    scene: &Scene<'_, '_>,
    core: &mut Core<Box<[u8]>>,
    id: RequestId,
    (body, held): (usize, std::ops::Range<usize>),
    rows: bool,
) {
    let (peer, owner) = (PeerId(0), &scene.owner);
    let nonces = (owner.sessions.nonces(peer)).expect("premise: the session holds its nonces");
    let object = payload(body);
    let (mut body_crcs, mut digests, mut digest_valid) = (Vec::new(), Vec::new(), 0);
    for index in held.start / FRAGMENT..held.end.div_ceil(FRAGMENT) {
        let whole = index * FRAGMENT..((index + 1) * FRAGMENT).min(body);
        let part = &object[whole.start.max(held.start)..whole.end.min(held.end)];
        let digest = (owner.ring)
            .data_digest(peer, owner.config.endpoint, nonces, [part, &[]])
            .expect("premise: the ring holds the peer");
        digest_valid |= u64::from(part.len() == whole.len()) << body_crcs.len();
        body_crcs.push(owner.crc.checksum(part));
        digests.push(digest);
    }
    let input = ChunkInput {
        range: held.start as u64..held.end as u64,
        chunk: object[held.clone()].into(),
        window_crcs: &[],
        body_crcs: if rows { &body_crcs } else { &[] },
        digests: if rows { &digests } else { &[] },
        digest_valid: if rows { digest_valid } else { 0 },
    };
    let taken = (core.serve).chunk(&mut core.requests, id, manifest(body), input, 0);
    assert!(taken, "premise: the core takes the chunk of {held:?}");
}

/// Asks for a body of `body` bytes in wire slot `slot` of peer 0, granted `grant` fragments, and hands its request the chunks that `cuts` ends one behind the other, the last of which ends the read where it ends the body.
fn deliver(
    scene: &Scene<'_, '_>,
    core: &mut Core<Box<[u8]>>,
    (slot, grant): (u16, u32),
    (body, cuts): (usize, &[usize]),
    rows: bool,
) -> RequestId {
    let session = Admitted {
        caps: Caps {
            slots: 8,
            window: 64,
        },
        ..(scene.owner.sessions.active(PeerId(0))).expect("premise: the peer holds a session")
    };
    let GetOutcome::Read { id, .. } = core.get(session, &get(slot, 1, grant), 0) else {
        panic!("premise: a new request reads");
    };
    core.read_started(id);
    let mut start = 0;
    for &end in cuts {
        hand(scene, core, id, (body, start..end), rows);
        start = end;
    }
    if start == body {
        core.read_done(id, ReadEnd::Complete(manifest(body)), 0);
    }
    id
}

/// Runs `body` over a scene and a core for each way and returns what it made of both, the run's first.
fn both<R>(mut body: impl FnMut(&mut Scene<'_, '_>, &mut Core<Box<[u8]>>, Way) -> R) -> [R; 2] {
    [Way::Run, Way::Whole].map(|way| {
        let mut made = None;
        // Both ways draw the same boot nonces, which every header holds.
        let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
        let drawn = Drawn {
            nonces: [1, 2, 3].map(|actor| [16 + actor; 16]),
            draws: &draws,
            links: [5, 6],
        };
        let storage = crate::storage::owner_fixture::storage(8);
        scene_drawn(storage, OWNER, &PRINCIPALS, Some(drawn), |mut scene| {
            made = Some(body(&mut scene, &mut empty_core(), way));
        });
        made.expect("premise: the scene ran")
    })
}

/// The wire slot, the fragment and the sequence of a datagram.
type Taken = (u16, u32, u64);

/// Each datagram of `sent`, which the client of peer 0 takes: its tag, its header crc and its body crc hold, and its body is its fragment of a body of `body` bytes.
fn read(scene: &Scene<'_, '_>, body: usize, sent: &[(PeerId, Vec<u8>)]) -> Vec<Taken> {
    let object = payload(body);
    let (crc, endpoint) = (scene.owner.crc, scene.owner.config.endpoint);
    let taken = sent.iter().map(|(peer, bytes)| {
        let frame = parse(crc, bytes, false).expect("a frame of the owner");
        let header = frame.header();
        let checked = scene.rings[usize::from(peer.0)].authenticate(
            &frame,
            PeerId(0),
            endpoint,
            Direction::OwnerToClient,
        );
        let checked = checked.unwrap_or_else(|error| panic!("{header:?}: {error:?}"));
        assert!(checked.check_body(crc).is_ok(), "{header:?}");
        let start = header.index as usize * FRAGMENT;
        assert_eq!(header.offset, start as u64, "{header:?}");
        assert!(
            frame.raw_body() == &object[start..(start + FRAGMENT).min(body)],
            "fragment {} holds its own bytes",
            header.index
        );
        let slot = RequestId::from_wire(header.request).slot();
        (slot, header.index, header.sequence)
    });
    taken.collect()
}

#[test]
fn a_run_leaves_with_the_bytes_of_its_frames_handed_over_whole() {
    // Commands of 128 KiB cut a body behind its record's header, so one fragment lies in two chunks; the last two bodies are cut at a fragment's edge and inside their first fragment.
    let command = (128 << 10) - HEADER;
    let bodies: [(usize, &[usize]); 7] = [
        (2 * FRAGMENT, &[2 * FRAGMENT]),
        (FRAGMENT + 1, &[FRAGMENT + 1]),
        (5 * FRAGMENT + 77, &[5 * FRAGMENT + 77]),
        (253_888, &[command, 253_888]),
        (31 * FRAGMENT, &[command, 31 * FRAGMENT]),
        (20 * FRAGMENT, &[8 * FRAGMENT, 20 * FRAGMENT]),
        (4 * FRAGMENT, &[FRAGMENT - HEADER, 4 * FRAGMENT]),
    ];
    for (body, cuts) in bodies {
        for rows in [false, true] {
            let count = body.div_ceil(FRAGMENT);
            let [run, whole] = both(|scene, core, way| {
                deliver(scene, core, (0, 64), (body, cuts), rows);
                let (left, followed) = leave(scene, core, way, TURN);
                let sequences = (0..count as u32).map(|index| (0, index, 100 + u64::from(index)));
                assert_eq!(
                    read(scene, body, &left.sent),
                    sequences.collect::<Vec<_>>(),
                    "{body} bytes, {way:?}"
                );
                core.check_indexes();
                (left, followed)
            });
            assert_eq!(run.0, whole.0, "{body} bytes, rows {rows}");
            assert_eq!(
                (run.0.settled, run.1, whole.1),
                (count, count - 1, 0),
                "{body} bytes, rows {rows}: every frame behind the first leaves inside the run"
            );
        }
    }
}

/// A body whose later command is still out leaves what it has, as a run, and nothing of what it lacks: neither the fragment that the first chunk ends inside, nor, once every byte is here, the last fragment ahead of the read's end.
#[test]
fn a_body_with_bytes_missing_leaves_the_fragments_it_has_and_no_other() {
    let command = (128 << 10) - HEADER;
    let [run, whole] = both(|scene, core, way| {
        let id = deliver(scene, core, (0, 64), (253_888, &[command]), true);
        let (first, followed) = leave(scene, core, way, TURN);
        let mut fragments = vec![(read(scene, 253_888, &first.sent), followed)];
        let next = |scene: &mut Scene<'_, '_>, core: &mut Core<Box<[u8]>>| {
            let (left, followed) = leave(scene, core, way, TURN);
            (read(scene, 253_888, &left.sent), followed)
        };
        fragments.push(next(scene, core));
        hand(scene, core, id, (253_888, command..253_888), true);
        fragments.push(next(scene, core));
        core.read_done(id, ReadEnd::Complete(manifest(253_888)), 0);
        fragments.push(next(scene, core));
        core.check_indexes();
        fragments
    });
    let indexes = |polls: &[(Vec<Taken>, usize)]| {
        let polls = polls
            .iter()
            .map(|(sent, _)| sent.iter().map(|(_, index, _)| *index).collect::<Vec<_>>());
        polls.collect::<Vec<_>>()
    };
    let expected = [(0..15).collect(), vec![], (15..30).collect(), vec![30]];
    assert_eq!(indexes(&run), expected);
    assert_eq!(indexes(&whole), expected);
    let followed = run.iter().map(|(_, followed)| *followed);
    assert_eq!(followed.collect::<Vec<_>>(), [14, 0, 14, 0]);
}

/// A run stops where its request's burst does, so a small body waits for eight frames of a large one, and the large body goes on behind it.
#[test]
fn a_small_body_leaves_behind_one_burst_of_a_run() {
    let large = 20 * FRAGMENT;
    let [run, whole] = both(|scene, core, way| {
        deliver(scene, core, (0, 64), (large, &[large]), true);
        deliver(scene, core, (1, 64), (900, &[900]), true);
        leave(scene, core, way, TURN)
    });
    assert_eq!(run.0, whole.0);
    let mut order: Vec<_> = (0..8).map(|index| (0, index)).collect();
    order.push((1, 0));
    order.extend((8..20).map(|index| (0, index)));
    let crc = crate::storage::Crc32c::detect();
    let sent = run.0.sent.iter().map(|(_, bytes)| {
        let header = parse(crc, bytes, false).expect("a frame").header();
        (RequestId::from_wire(header.request).slot(), header.index)
    });
    assert_eq!(sent.collect::<Vec<_>>(), order);
    assert_eq!(
        run.1,
        7 + 11,
        "the frame behind the small body leads a run of its own"
    );
}

/// The round asks for the serving window ahead of every call of the transport. A window that ends inside a failed call therefore stops a run behind the fragment that call was charged to: the fragments behind it are neither offered nor settled, and the next poll starts at the first of them.
#[test]
fn a_window_that_ends_inside_a_run_stops_it_at_the_fragment_the_last_failed_call_took() {
    let body = 20 * FRAGMENT;
    for closes in 1..=5_usize {
        let turn = Turn {
            fails: 20,
            closes,
            ..TURN
        };
        let [run, whole] = both(|scene, core, way| {
            deliver(scene, core, (0, 64), (body, &[body]), true);
            let (stopped, followed) = leave(scene, core, way, turn);
            assert_eq!(
                followed > 0,
                way == Way::Run,
                "premise: the frames are a run"
            );
            core.check_indexes();
            let mut resumed = Vec::new();
            core.poll(0, SEND_ROUND, |frames| {
                resumed.extend(frames.map(|frame| frame.header.index));
                0
            });
            (stopped, resumed)
        });
        assert_eq!(run, whole, "the window ends in call {closes}");
        let (stopped, resumed) = run;
        assert_eq!(
            stopped,
            Left {
                settled: closes,
                offered: (0..closes).map(|call| 20 - call).collect(),
                sent: Vec::new(),
                failed: closes as u64,
                next_sequence: Ok(120),
            },
            "the window ends in call {closes}"
        );
        assert_eq!(
            resumed,
            (closes as u32..20).collect::<Vec<_>>(),
            "the next poll starts behind the last fragment charged"
        );
    }
}

/// A run ends with its session's last send sequence, and no frame behind it leaves.
#[test]
fn a_run_ends_with_its_session_s_last_sequence() {
    let body = 20 * FRAGMENT;
    for left in [1, 2, 7, 19, 20] {
        let turn = Turn {
            sequence: u64::MAX - left,
            ..TURN
        };
        let [run, whole] = both(|scene, core, way| {
            deliver(scene, core, (0, 64), (body, &[body]), true);
            let (taken, _) = leave(scene, core, way, turn);
            let sent = read(scene, body, &taken.sent);
            (taken, sent)
        });
        assert_eq!(run, whole, "{left} sequences left");
        let sequences = (0..left).map(|at| (0, at as u32, u64::MAX - left + at));
        assert_eq!(
            run.1,
            sequences.collect::<Vec<_>>(),
            "{left} sequences left"
        );
        assert_eq!(
            run.0.next_sequence,
            Err(match left {
                20 => SessionReject::Exhausted,
                _ => SessionReject::Mismatch,
            }),
            "{left} sequences left: a frame that finds none ends the session"
        );
    }
}

/// A transport that takes a part of a round's first call posted no frame behind that part, so their sequences go back: over the polls that send a body the client reads each sequence once and misses none but the one a control frame took between two polls. Behind a failed call the frames keep the sequences it offered them under.
#[test]
fn a_short_take_gives_back_the_sequences_behind_it() {
    let body = 32 * FRAGMENT;
    let taken = both(|scene, core, way| {
        deliver(scene, core, (0, 64), (body, &[body]), true);
        let (mut sequence, mut taken) = (TURN.sequence, Vec::new());
        for (takes, control) in [(6, true), (0, false), (1, false), (usize::MAX, false)] {
            let turn = Turn {
                takes,
                sequence,
                ..TURN
            };
            let (left, _) = leave(scene, core, way, turn);
            taken.extend(read(scene, body, &left.sent));
            sequence = left.next_sequence.expect("the session holds sequences");
            sequence += u64::from(control);
        }
        taken
    });
    let numbered = |index: u32| (0, index, 100 + u64::from(index) + u64::from(index >= 6));
    let once: Vec<_> = (0..32).map(numbered).collect();
    assert_eq!(taken, [once.clone(), once]);
    let failed = both(|scene, core, way| {
        deliver(scene, core, (0, 64), (body, &[body]), true);
        let turn = Turn {
            fails: 1,
            takes: 6,
            ..TURN
        };
        leave(scene, core, way, turn).0.next_sequence
    });
    assert_eq!(failed, [Ok(132), Ok(132)]);
}
