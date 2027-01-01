//! The front over the simulated rig: the load, a tape's hits and misses with their samples, the bound of its flights, and
//! its steps under a clock that a case sets.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use super::super::cell::ops::{Class, Op, Outcome, Request, key_bytes};
use super::super::cell::owner::Cut;
use super::super::cell::timed::{Row, Sample};
use super::super::io2::tenure::Counted;
use super::client::{Flight, Objects, TapeClient};
use super::client_tests::{
    Planned, SEED, WAIT_US, endpoint, frames, mixed, now_us, planned, request, standing_over,
    unheard, watched_over,
};
use super::front::{Front, Tape, answered};
use crate::net::link::Net;
use crate::net::{Header, KIND_AT, Kind, Status};

/// The load of each plan that `mixed` sizes, and so the places of its one client and the flights of a front over it.
const LOAD: u32 = 8;
const FLIGHTS: usize = LOAD as usize;
/// The class beside those of `mixed`, and its index.
const OTHER: (usize, Class) = (
    4,
    Class {
        metadata: 0,
        body: 48 + 8192,
    },
);

/// The load row of `key`, a fill.
fn fill(key: u64) -> Row {
    Row {
        offset_us: None,
        request: request(Op::Fill, key),
    }
}

/// A get of `key` that is due `offset_us` behind its span's begin.
fn get(offset_us: u64, key: u64) -> Row {
    Row {
        offset_us: Some(offset_us),
        request: request(Op::Get, key),
    }
}

/// A clock of the boot clock's microseconds, no two of whose readings are equal. It keeps its last reading, and the
/// count of datagrams that the client had received by then.
#[derive(Default)]
struct Ticking {
    last_us: Cell<u64>,
    received: Cell<u64>,
}

impl Ticking {
    fn read(&self, received: u64) -> Option<u64> {
        self.received.set(received);
        self.last_us.set(now_us().max(self.last_us.get() + 1));
        Some(self.last_us.get())
    }
}

/// Whether `frame` ends its request. A get that hits ends on the last of its DATA frames. The
/// link of these cases carries no reordering, so the last fragment by its index is the last to come. The product's client
/// asks for the whole object instead, and the module takes its outcome and picks no fragment.
fn ends(frame: &Header) -> bool {
    match frame.kind {
        Kind::Error | Kind::PutResult | Kind::PutError => true,
        kind => kind == Kind::Data && frame.index + 1 >= frame.count,
    }
}

/// A request of the client, as its first frame on the link shows it.
struct Asked {
    op: Op,
    key: [u8; 32],
    /// The version that a fill's BEGIN names. A get names none.
    version: Option<u64>,
    /// The readings of the clock that the step which sent the frame took, each of them and no time between two of them.
    sent_us: Vec<u64>,
}

/// A request whose end was seen: what it asked, by its first frame, and the kind of the frame that ended it.
struct Ended {
    op: Op,
    key: [u8; 32],
    version: Option<u64>,
    kind: Kind,
}

/// What the frames in the link show of a client's requests, by their wire IDs: those that it asked and those whose end
/// the owner sent. It keeps what each request asked with the kind of its end, and holds each later frame of its wire ID to
/// them ahead of dropping it.
#[derive(Default)]
struct Wired {
    /// The requests that were asked and not answered.
    standing: BTreeMap<u64, Asked>,
    /// The requests that the owner has taken up: a fill by its authority, and a get by a fragment of its reply ahead of
    /// the object's last one. A frame that takes up the other operation counts for none.
    taken: BTreeSet<u64>,
    /// The requests whose end was seen.
    answered: BTreeMap<u64, Ended>,
    /// The key and the version of each fill whose `PutResult` was seen, once for each such fill.
    acked: Vec<([u8; 32], Option<u64>)>,
    /// The requests whose end was first seen ahead of this call of the watch, each with the kind of the frame. The step of
    /// this call reads each of them.
    due: BTreeMap<u64, (Asked, Kind)>,
    /// The keys of the requests that were asked ahead of the first end.
    first: BTreeSet<[u8; 32]>,
    /// The most requests that stood asked and not answered behind a turn of the client.
    most: usize,
    /// The requests that the owner had taken up when it sent the first end.
    together: usize,
}

impl Wired {
    /// Reads the frames that stand toward the client, ahead of the turn that can take them. The owner can send the end of
    /// an earlier request again, of a load's among them, so a frame counts for a request that was seen asked alone. Each
    /// frame of such a request names its key, also behind the request's end, and an error frame holds a status that these
    /// cases bear, also where it comes a second time. A second end of a request is of the kind of the first. A get
    /// of these cases that ends on an error frame missed. The owner can refuse a fill where its publication cannot record
    /// it with `ObjectPressure`, and with `Contended` where the publication meets a hold of another thread. While the log is
    /// not open yet, the owner answers the second. Each status has other
    /// causes too. A refusal of any other status fails the case.
    fn ahead(&mut self, net: &RefCell<Net<'_>>) {
        self.heard(frames(net, 0));
    }

    /// [`ahead`](Self::ahead) over `frames`, those that stand toward the client.
    fn heard(&mut self, frames: Vec<Header>) {
        for frame in frames {
            let id = frame.request;
            let key = match (self.standing.get(&id), self.answered.get(&id)) {
                (Some(asked), _) => asked.key,
                (None, Some(ended)) => ended.key,
                (None, None) => continue,
            };
            assert_eq!(frame.key, key, "{:?} of another key", frame.kind);
            let known: &[Status] = match frame.kind {
                Kind::Error => &[Status::Missing],
                Kind::PutError => &[Status::ObjectPressure, Status::Contended],
                _ => &[],
            };
            let known = known.is_empty() || known.iter().any(|&known| known as u16 == frame.status);
            assert!(known, "{:?} of status {}", frame.kind, frame.status);
            if let Some(ended) = self.answered.get(&id) {
                let (again, kind) = (frame.kind, ended.kind);
                let same = !ends(&frame) || again == kind;
                assert!(same, "{again:?} behind the {kind:?} of one request");
                continue;
            }
            let begun = match (self.standing[&id].op, frame.kind) {
                (Op::Get, Kind::Data) => !ends(&frame),
                (Op::Fill, Kind::PutAuthority) => true,
                _ => false,
            };
            if begun {
                self.taken.insert(id);
            }
            if ends(&frame) {
                if self.answered.is_empty() {
                    self.together = self.taken.len();
                }
                let asked = self.standing.remove(&id).expect("a request that stands");
                let ended = Ended {
                    op: asked.op,
                    key: asked.key,
                    version: asked.version,
                    kind: frame.kind,
                };
                self.answered.insert(id, ended);
                let acked = (frame.kind == Kind::PutResult).then_some((asked.key, asked.version));
                self.acked.extend(acked);
                self.due.insert(id, (asked, frame.kind));
            }
        }
    }

    /// Reads the requests that stand toward the owner, behind the step that sent them, whose readings of the clock are
    /// `sent_us`. No two of one operation and key stand at once, so a sample's operation and key name one request: a case
    /// that asks a key twice asks it in two stretches. A first frame that comes again under a wire ID, while its request
    /// stands or behind its end, names the operation, the key and the version that the first one named.
    fn behind(&mut self, net: &RefCell<Net<'_>>, sent_us: &[u64]) {
        self.sent(frames(net, 1), sent_us);
    }

    /// [`behind`](Self::behind) over `frames`, those that stand toward the owner.
    fn sent(&mut self, frames: Vec<Header>, sent_us: &[u64]) {
        for frame in frames {
            let (op, version) = match frame.kind {
                Kind::Get => (Op::Get, None),
                Kind::PutBegin => (Op::Fill, Some(frame.offset)),
                _ => continue,
            };
            let (id, key) = (frame.request, frame.key);
            let first = match (self.standing.get(&id), self.answered.get(&id)) {
                (Some(asked), _) => Some((asked.op, asked.key, asked.version)),
                (None, Some(ended)) => Some((ended.op, ended.key, ended.version)),
                (None, None) => None,
            };
            if let Some(first) = first {
                let again = (op, key, version);
                assert_eq!(again, first, "request {id} asked again as another one");
                continue;
            }
            let mut stand = self.standing.values();
            let twice = stand.any(|other| (other.op, other.key) == (op, key));
            assert!(!twice, "two of {op:?} {key:?} at once");
            if self.answered.is_empty() {
                self.first.insert(key);
            }
            let asked = Asked {
                op,
                key,
                version,
                sent_us: sent_us.to_vec(),
            };
            self.standing.insert(id, asked);
        }
        self.most = self.most.max(self.standing.len());
    }

    /// Drops each ACK that stands toward the owner while as many requests stand as the front of these cases keeps, none has
    /// ended, and the owner has yet to take one of them up. An object of more fragments than a get's window has no end at the
    /// owner without an ACK, and the client sends each ACK again. So the first of eight such objects ends behind a part of
    /// each, also where the device of a busy host gives one of them back long ahead of the others. An owner that took up one
    /// get behind the end of another would never send that end.
    fn gathers(&self, net: &RefCell<Net<'_>>) {
        let (stand, taken) = (self.standing.len(), self.taken.len());
        if stand == FLIGHTS && self.answered.is_empty() && taken < FLIGHTS {
            let heard = |datagram: &[u8]| datagram[KIND_AT] != Kind::Ack as u8;
            net.borrow_mut().retain(1, heard);
        }
    }

    /// Holds `sample`, which a turn hands over, to the one frame that ended its request: a frame that stood in the link
    /// ahead of this call of the watch and of no earlier one, stands there no more, is of the kind that the outcome asks
    /// for, and gave no sample yet. The request is the one of the sample's operation and key ([`behind`](Self::behind)), and
    /// the sample's start is a reading of the step that sent it.
    fn sampled(&mut self, net: &RefCell<Net<'_>>, sample: &Sample) {
        let asked = (sample.op, key_bytes(sample.key));
        let kind = match sample.outcome {
            Outcome::Miss => Kind::Error,
            Outcome::Acked => Kind::PutResult,
            Outcome::Refused => Kind::PutError,
            _ => Kind::Data,
        };
        let stands = frames(net, 0);
        let ended = self.due.iter().find(|(id, (request, ended))| {
            (request.op, request.key) == asked && *ended == kind && !unread(&stands, **id, kind)
        });
        let id = *ended
            .unwrap_or_else(|| panic!("no frame ended {sample:?}"))
            .0;
        let (request, _) = self.due.remove(&id).expect("the request that ended");
        let sent_us = request.sent_us;
        let started = sent_us.contains(&sample.start_us);
        assert!(
            started,
            "{sample:?} was sent in a step that read {sent_us:?}"
        );
    }

    /// Holds what a step of a load counted, from `before` to `after`, to the frames that ended its requests: each one that
    /// stood in the link ahead of the step was read in it and is counted once, a refusal as one.
    fn counted(&mut self, net: &RefCell<Net<'_>>, (before, after): (Counted, Counted)) {
        let stands = frames(net, 0);
        let mut refused = 0;
        for (id, (_, kind)) in &self.due {
            assert!(!unread(&stands, *id, *kind), "the load left a {kind:?}");
            refused += u64::from(*kind == Kind::PutError);
        }
        let counted = (
            after.completed - before.completed,
            after.fills_refused - before.fills_refused,
        );
        let ended = (self.due.len() as u64, refused);
        assert_eq!(counted, ended, "the ends and the refusals of a step");
        self.due.clear();
    }
}

/// Whether the frame of `kind` that ended request `id` is among those that stand in the link.
fn unread(stands: &[Header], id: u64, kind: Kind) -> bool {
    let mut stands = stands.iter();
    stands.any(|frame| (frame.request, frame.kind) == (id, kind))
}

/// A frame of `kind` of the request `request` for the key `key`, as the observer reads one: a BEGIN names its fill's
/// `version`, an error its `status`, and each is the one fragment of its request.
fn framed(kind: Kind, (request, key): (u64, u64), version: u64, status: u16) -> Header {
    Header {
        kind,
        principal: 0,
        key_epoch: 0,
        owner_nonce: [0; 16],
        client_nonce: [0; 16],
        request,
        sequence: 0,
        allocation: 0,
        total: 0,
        metadata_len: 0,
        body_len: 0,
        index: 0,
        count: 1,
        offset: version,
        datagram_len: 0,
        grant: 0,
        status,
        remaining_ms: 0,
        key: key_bytes(key),
        epoch: 0,
        tag: [0; 16],
        flags: 0,
        put_ahead: 0,
        cut_ahead: 0,
    }
}

/// The observer of these cases holds a repeat to the request that it first saw, ahead of dropping it. A fill of key 3 at
/// version 1 leaves under one wire ID and ends, by its result or by a refusal of a status that the cases bear. The same end
/// once more, and the same BEGIN once more, pass. A second result of that ID under another key does not, nor a second
/// refusal of a status that no first one may have, nor a result behind a refusal. A BEGIN of that ID under another key or
/// another version does not pass either, behind the end and while the fill stands.
#[test]
fn the_observer_holds_a_repeat_of_an_end_and_of_a_begin_to_the_request_that_it_first_saw() {
    let sent_us = [1, 2];
    let begin = |key, version| framed(Kind::PutBegin, (9, key), version, 0);
    let result = |key| framed(Kind::PutResult, (9, key), 0, 0);
    let error = |status: Status| framed(Kind::PutError, (9, 3), 0, status as u16);
    let standing = || {
        let mut wired = Wired::default();
        wired.sent(vec![begin(3, 1)], &sent_us);
        wired
    };
    let ended = |end: Header| {
        let mut wired = standing();
        wired.heard(vec![end]);
        wired
    };
    let refuses = |check: &mut dyn FnMut()| catch_unwind(AssertUnwindSafe(check)).is_err();
    let bears = Status::ObjectPressure;
    for end in [result(3), error(bears)] {
        assert!(!refuses(&mut || ended(end).heard(vec![end])), "{end:?}");
        let again = &mut || ended(end).sent(vec![begin(3, 1)], &sent_us);
        assert!(!refuses(again), "a BEGIN again behind {end:?}");
    }
    let other_key = &mut || ended(result(3)).heard(vec![result(4)]);
    assert!(refuses(other_key), "a second result under another key");
    let other_status = &mut || ended(error(bears)).heard(vec![error(Status::StoragePressure)]);
    assert!(refuses(other_status), "a second refusal of another status");
    let other_kind = &mut || ended(error(bears)).heard(vec![result(3)]);
    assert!(refuses(other_kind), "a result behind a refusal");
    for (key, version) in [(4, 1), (3, 2)] {
        let behind = &mut || ended(result(3)).sent(vec![begin(key, version)], &sent_us);
        assert!(
            refuses(behind),
            "a BEGIN of key {key} at {version} behind the end"
        );
        let beside = &mut || standing().sent(vec![begin(key, version)], &sent_us);
        assert!(
            refuses(beside),
            "a BEGIN of key {key} at {version} beside the first"
        );
    }
}

/// The observer counts a request as taken up by the owner on a frame of its own operation alone: a get on a part of its
/// object, and a fill on its authority. Eight requests of one operation stand, and that frame comes for seven of them. The
/// eighth gets the frame of the other operation, under its own wire ID and key. Seven then count as taken up, by which the
/// ACKs stay dropped, and seven stood together at the first end. Where the eighth gets its own frame, eight do.
#[test]
fn the_observer_counts_a_request_as_taken_up_on_a_frame_of_its_own_operation_alone() {
    // The first of two fragments, where the kind has any.
    let frame = |kind, id| Header {
        count: 2,
        ..framed(kind, (id, id), 1, Status::Missing as u16)
    };
    for (asked, own, other, end) in [
        (Kind::Get, Kind::Data, Kind::PutAuthority, Kind::Error),
        (
            Kind::PutBegin,
            Kind::PutAuthority,
            Kind::Data,
            Kind::PutResult,
        ),
    ] {
        for (eighth, taken) in [(other, 7), (own, 8)] {
            let mut wired = Wired::default();
            wired.sent((0..8).map(|id| frame(asked, id)).collect(), &[1]);
            wired.heard((0..7).map(|id| frame(own, id)).collect());
            wired.heard(vec![frame(eighth, 7)]);
            assert_eq!(wired.taken.len(), taken, "{eighth:?} for a {asked:?}");
            wired.heard(vec![frame(end, 0)]);
            assert_eq!(wired.together, taken, "{eighth:?} for a {asked:?}");
        }
    }
}

/// One stretch of a tape as its front played it.
struct Stretch {
    begin_us: u64,
    /// The samples in the order of the times that the tape intended, a fill behind the get that missed.
    samples: Vec<Sample>,
    counts: Counted,
}

/// What a tape left behind its load.
struct Played {
    stretches: Vec<Stretch>,
    /// The new checkpoints of the tenure that the owner's report named while the stretches played.
    checkpoints: usize,
    /// The frames of the load's requests, and those of the tape's.
    wired: [Wired; 2],
}

/// Loads the first `population` of the keys that `mixed(keys)` sizes, through a front, and plays the stretches of `tape`
/// behind it in turn, as [`played_over`] does over the plan of those keys.
fn played(flights: u32, (keys, population): (u64, u64), tape: &[Vec<Row>]) -> Played {
    played_over(&planned(&mixed(keys)), flights, population, tape)
}

/// Loads the first `population` of the keys of `plan`, through a front, and plays the stretches of `tape`
/// behind it in turn, each through a front of its own that is limited to `flights` flights. Each stretch is checked ahead
/// of the tenure, and its begin is read directly ahead of the front that it arms. It plays until the owner's report has
/// named two new checkpoints of the tenure since the tape began and a get has hit a key that the tape filled, or no stretch
/// is left. All of it is one tenure over the simulated rig. The tape's rows can name one class more than the load's,
/// [`OTHER`], whose objects have the length of the first class under another split.
///
/// # Panics
///
/// Where the load hands out a sample, or ends without one `PutResult` for a fill of each key at version 1 or with one for
/// another object. Where a step of it leaves an end that stood in the link unread, or counts another number of ends or of
/// refusals than stood there ([`Wired::counted`]).
/// Where a sample is handed over that [`Wired::sampled`] refuses, or in a call in which the client received nothing, or that
/// ends at another reading than the clock's last, or at one that the clock gave ahead of the client's receive. Where a
/// sample is handed over behind the duties' turn: the client's batch is the owner's, so it receives in a poll all that the
/// owner sends in one, and the call ahead of the duties' turn reads all that the owner sent. And where that call is the
/// first to see a new checkpoint, which the duties' turn alone hands the owner's report, so it did not stand ahead of it.
fn played_over(plan: &Planned, flights: u32, population: u64, tape: &[Vec<Row>]) -> Played {
    let mut classes = plan.shape.classes.clone();
    classes.push(OTHER.1);
    let objects = Objects {
        seed: SEED,
        classes: &classes,
    };
    // The rows of the one class that has one fragment stand last, as the case of eight flights asks. The order takes no
    // part in what any other case reads.
    let mut load: Vec<Row> = (0..population).map(fill).collect();
    load.sort_by_key(|row| row.request.class == 3);
    // The load's front is made in the first call of the watch, over the tenure's client.
    let mut front: Option<Front<'_>> = None;
    let checked = tape.iter().map(|rows| Tape::checked(rows).unwrap());
    let checked: Vec<Tape<'_>> = checked.collect();
    let (clock, mut rest) = (Ticking::default(), checked.into_iter());
    let mut newest = None;
    let mut left = Played {
        stretches: Vec::new(),
        checkpoints: 0,
        wired: Default::default(),
    };
    watched_over(plan, &mut |_| {}, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let front = front.get_or_insert_with(|| Front::load(&load, objects, &client));
        let named = turn.checkpoint();
        let named = named.filter(|named| named.session == turn.session);
        // `None` stands below each capture, and a report that names none, or an older one, moves nothing.
        let capture = named.map(|named| named.capture);
        let fresh = capture > newest;
        assert!(
            turn.behind || !fresh,
            "a duties' turn ahead of the first call"
        );
        newest = newest.max(capture);
        let wired = &mut left.wired[usize::from(!left.stretches.is_empty())];
        let net = Rc::clone(&client.net);
        wired.ahead(&net);
        let received = || net.borrow().report(0).delivered;
        // Each reading that this call's step takes of the clock. The clock can jump between two of them, and a time
        // between them is no reading.
        let readings = RefCell::new(Vec::new());
        let read = &mut || {
            let at = clock.read(received());
            readings.borrow_mut().extend(at);
            at
        };
        let ended = match left.stretches.last_mut() {
            None => {
                let none = &mut |sample| panic!("a load's sample: {sample:?}");
                let before = front.counts();
                let ended = front.step(&mut client, read, none).unwrap();
                wired.counted(&net, (before, front.counts()));
                ended
            }
            Some(stretch) => {
                left.checkpoints += usize::from(fresh);
                let take = &mut |sample: Sample| {
                    assert!(!turn.behind, "read behind the duties' turn: {sample:?}");
                    wired.sampled(&net, &sample);
                    assert_eq!(readings.borrow().len(), 2, "read a poll late: {sample:?}");
                    let read = (clock.last_us.get(), clock.received.get());
                    assert_eq!((sample.end_us, received()), read, "read behind the end");
                    stretch.samples.push(sample);
                    Ok(())
                };
                let ended = front.step(&mut client, read, take).unwrap();
                let due: Vec<_> = wired
                    .due
                    .values()
                    .map(|(asked, kind)| (asked.key, kind))
                    .collect();
                assert!(due.is_empty(), "ends read with no sample: {due:?}");
                ended
            }
        };
        wired.behind(&net, &readings.borrow());
        wired.gathers(&net);
        if !ended {
            return false;
        }
        match left.stretches.last_mut() {
            None => {
                let counts = front.counts();
                assert_eq!(counts.completed - counts.fills_refused, population);
                assert_eq!((counts.hits, counts.fills_failed), (0, 0));
                let acked = &mut left.wired[0].acked;
                acked.sort_unstable();
                let asked: Vec<_> = (0..population)
                    .map(|key| (key_bytes(key), Some(1)))
                    .collect();
                assert_eq!(*acked, asked, "the objects that the owner acknowledged");
            }
            Some(stretch) => {
                stretch.counts = front.counts();
                let order = |sample: &Sample| (sample.intended_us, sample.start_us);
                stretch.samples.sort_by_key(order);
                let filled =
                    |sample: &Sample| sample.key >= population && sample.outcome == Outcome::Hit;
                let samples = left.stretches.iter().flat_map(|played| &played.samples);
                if left.checkpoints >= 2 && samples.into_iter().any(filled) {
                    return true;
                }
            }
        }
        let Some(rows) = rest.next() else {
            return true;
        };
        let begin_us = client.read(&mut || clock.read(received())).unwrap();
        let armed = Front::tape((rows, begin_us), objects, &mut client).unwrap();
        *front = armed.limited(flights);
        left.stretches.push(Stretch {
            begin_us,
            samples: Vec::new(),
            counts: Counted::default(),
        });
        false
    });
    left
}

/// A load fills its population through the client and hands out no sample, and each loaded key then hits with the exact
/// bytes of its object. Each hit's sample holds the row's intended time on the tape and the body of its class. A get that
/// names another object than the one loaded counts as failed and as no hit: another version of a key, whose bytes differ,
/// and the loaded bytes under another split into metadata and body. Each of the two stands in a stretch of its own, so no
/// other request stands beside it or beside an earlier get of its key, and its end is no other one's.
#[test]
fn each_key_that_a_load_filled_hits_with_its_exact_bytes_at_the_row_s_intended_time() {
    let loaded: Vec<Row> = (0..24).map(|nth| get(nth * 2_000, nth)).collect();
    let [mut version, mut split] = [get(0, 0), get(0, 4)];
    version.request.version = 2;
    split.request.class = OTHER.0;
    let tape = [loaded, vec![version], vec![split]];
    let left = played(LOAD, (24, 24), &tape);
    let (sized, _) = mixed(24);
    let ended = [
        (Outcome::Hit, 24, 0),
        (Outcome::Mismatched, 0, 1),
        (Outcome::Mismatched, 0, 1),
    ];
    assert_eq!(left.stretches.len(), ended.len());
    for ((rows, played), (outcome, hits, failed)) in tape.iter().zip(&left.stretches).zip(ended) {
        let (samples, counts) = (&played.samples, played.counts);
        let counted = (samples.len(), counts.hits, counts.failed);
        assert_eq!(counted, (rows.len(), hits, failed));
        for (row, sample) in rows.iter().zip(samples) {
            let bytes = match row.request.class {
                4 => OTHER.1.body,
                class => sized.classes[class].body,
            };
            let asked = (row.request.key, Op::Get, outcome, bytes as u64);
            assert_eq!((sample.key, sample.op, sample.outcome, sample.bytes), asked);
            assert_eq!(sample.intended_us, played.begin_us + row.offset_us.unwrap());
            assert!(sample.start_us >= sample.intended_us && sample.end_us > sample.start_us);
        }
    }
}

/// A get of a key outside the population misses and is answered by a fill of its object. The fill's sample starts behind
/// the get's end and holds the get's intended time, and it ends acknowledged at the read of the owner's `PutResult` frame.
/// A get of a key that the tape filled, in the next stretch, which begins behind the last end of this one, then hits.
/// Meanwhile the duties' passes go on: the owner's report names two new checkpoints of the tenure while the stretches
/// play, each a half second of new keys, so that a pass always has a change to publish. Each end is read ahead of the
/// duties' turn that follows the owner's send of it, as [`played`] asserts, so no sample holds that turn.
///
/// The owner refuses a fill that comes to its publication around a cold tenure's first Publish, ahead of its log's
/// opening. Such a fill counts as refused, and its key stays absent. The front's count of each stretch is the one that the
/// resident keys and the refusals give, so a miss that it counts as a hit fails here also where its sample reads right.
#[test]
fn a_get_that_misses_is_answered_by_an_acknowledged_fill_while_the_duties_passes_go_on() {
    // A new key each 50 ms, and between two of them the key that is ten behind the first.
    let stretch = |at: u64| -> Vec<Row> {
        let keys = (0..10).map(|nth| (nth * 50_000, 10 * at + nth));
        keys.flat_map(|(due_us, key)| [get(due_us, key + 10), get(due_us + 25_000, key)])
            .collect()
    };
    let tape: Vec<Vec<Row>> = (0..40).map(stretch).collect();
    let left = played(LOAD, (10 + 400, 10), &tape);
    let (stretches, checkpoints) = (&left.stretches, left.checkpoints);
    let mut resident: BTreeSet<u64> = (0..10).collect();
    let (mut acked, mut refused, mut read_back) = (0, 0, 0);
    for (rows, played) in tape.iter().zip(stretches) {
        let mut counted = Counted {
            completed: played.samples.len() as u64,
            ..Counted::default()
        };
        let mut samples = played.samples.iter();
        let mut next = || samples.next().expect("a sample for each request");
        for row in rows {
            let (key, due_us) = (row.request.key, played.begin_us + row.offset_us.unwrap());
            let asked = next();
            let outcome = match resident.contains(&key) {
                true => Outcome::Hit,
                false => Outcome::Miss,
            };
            assert_eq!(
                (asked.key, asked.op, asked.outcome),
                (key, Op::Get, outcome)
            );
            assert_eq!(asked.intended_us, due_us);
            if outcome == Outcome::Hit {
                counted.hits += 1;
                read_back += u64::from(key >= 10);
                continue;
            }
            let filled = next();
            assert_eq!((filled.key, filled.op), (key, Op::Fill));
            assert_eq!(filled.intended_us, due_us, "the intended time of the get");
            assert!(filled.start_us > asked.end_us && filled.end_us > filled.start_us);
            match filled.outcome {
                Outcome::Acked => acked += u64::from(resident.insert(key)),
                other => {
                    assert_eq!(other, Outcome::Refused);
                    counted.fills_refused += 1;
                    refused += 1;
                }
            }
        }
        assert!(samples.next().is_none(), "a sample of no request");
        assert_eq!(played.counts, counted, "the front's own count");
    }
    println!("{acked} fills acknowledged, {refused} refused, {checkpoints} new checkpoints");
    assert!(read_back > 0, "no get of a key that the tape filled");
    assert!(checkpoints >= 2, "the tenure's new checkpoints");
}

/// Three rows are due at once over one flight, and the first and the last of them miss. Each miss is answered ahead of
/// the next row, and the stretch ends behind the fill of the last one. The fills' own ends are the owner's.
#[test]
fn a_fill_that_a_miss_asks_for_starts_ahead_of_a_row_that_is_due() {
    let rows = vec![get(0, 6), get(0, 2), get(0, 7)];
    let left = played(1, (8, 4), std::slice::from_ref(&rows));
    let samples = left.stretches[0].samples.iter();
    let order: Vec<_> = samples.map(|sample| (sample.op, sample.key)).collect();
    let [get, fill] = [Op::Get, Op::Fill];
    assert_eq!(order, [(get, 6), (fill, 6), (get, 2), (get, 7), (fill, 7)]);
}

/// Two gets that miss are due at once, and the front is stepped again once the frames that end both stand in the link. One
/// poll reads both, so both samples end at the one reading behind it, whatever the first of them costs the front's caller.
/// The two samples are of the two keys, one of each, and so are the fills that the two misses ask for. The gets that leave
/// name key 0 and key 1, in the order of their rows, each under a wire ID of its own. The step that reads the two ends comes
/// behind an error frame of status `Missing` for each of the two IDs, which names that ID's own key.
/// That reading is the step's second, behind the one that opens the turn, so no start of the step stands ahead of it. The
/// fills that the two misses ask for start behind it and leave in the same step. Both gets start at the reading that opened
/// the turn which sent them, by the clock's own list of its readings: the step that sends them reads twice for its first
/// turn, once for each get and once for the end of the rows, so that reading is its sixth, and neither the one ahead of a
/// get's flight nor the one behind the sending poll. The caller's own cut at the end of a fill then ends the front, and it
/// answers that cut again.
#[test]
fn two_ends_that_one_poll_reads_share_the_reading_behind_it() {
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (rows, clock) = ([get(0, 0), get(0, 1)], Ticking::default());
    let (plan, tape) = (planned(&sized), Tape::checked(&rows).unwrap());
    let mut front = None;
    let (mut read, mut sent_us, mut read_us) = (Vec::new(), 0, 0);
    // By the wire ID of each get that left, the key and the status of the frame that is to end it.
    let mut misses = BTreeMap::new();
    watched_over(&plan, &mut |_| {}, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let front = front.get_or_insert_with(|| {
            let begin_us = clock.read(0).unwrap();
            Front::tape((tape, begin_us), objects, &mut client).unwrap()
        });
        let ends = frames(&client.net, 0).into_iter();
        let ends = ends.filter(|frame| frame.kind == Kind::Error);
        let ends = ends.map(|frame| (frame.request, (frame.key, frame.status)));
        let ends: BTreeMap<_, _> = ends.collect();
        if client.in_flight() == 2 && read.is_empty() {
            if ends.len() < 2 {
                return false;
            }
            assert_eq!(ends, misses, "the ends of the two gets");
        }
        if read.len() == 2 {
            let sunk = Err(Cut::new("the caller's own"));
            let mut step = |take: &mut dyn FnMut(Sample) -> Result<(), Cut>| {
                front.step(&mut client, &mut || clock.read(0), take)
            };
            let ended = step(&mut |_| Err(Cut::new("the caller's own")));
            if ended == Ok(false) {
                return false;
            }
            assert_eq!(ended, sunk);
            assert_eq!(step(&mut |sample| panic!("{sample:?}")), sunk);
            return true;
        }
        let readings = RefCell::new(Vec::new());
        let take = &mut |sample: Sample| {
            let count = readings.borrow().len();
            assert_eq!(count, 2, "a start ahead of the read of {sample:?}");
            read.push((sample.key, sample.start_us, sample.end_us));
            clock.last_us.set(clock.last_us.get() + 1_000);
            Ok(())
        };
        let clock = &mut || {
            let at = clock.read(0);
            readings.borrow_mut().extend(at);
            at
        };
        let stood = client.in_flight();
        let step = front.step(&mut client, clock, take);
        assert_eq!(step, Ok(false));
        match (stood, client.in_flight(), read.len()) {
            (0, 2, 0) => {
                sent_us = readings.borrow()[5];
                let gets = frames(&client.net, 1).into_iter();
                let gets = gets.filter(|frame| frame.kind == Kind::Get);
                let gets: Vec<_> = gets.map(|frame| (frame.request, frame.key)).collect();
                let keys: Vec<_> = gets.iter().map(|&(_, key)| key).collect();
                assert_eq!(keys, [0, 1].map(key_bytes), "the keys of the two gets");
                let missing = |(id, key)| (id, (key, Status::Missing as u16));
                misses = gets.into_iter().map(missing).collect();
            }
            (2, 2, 2) => read_us = readings.borrow()[1],
            stands => assert_eq!(stands, (0, 0, 0), "ahead of the session"),
        }
        let sent = frames(&client.net, 1).into_iter();
        let fills = sent.filter(|frame| frame.kind == Kind::PutBegin);
        let mut fills: Vec<_> = fills.map(|frame| frame.key).collect();
        fills.sort_unstable();
        let mut missed: Vec<_> = read.iter().map(|&(key, ..)| key_bytes(key)).collect();
        missed.sort_unstable();
        assert_eq!(fills, missed, "the fills that left");
        false
    });
    read.sort_unstable();
    assert_eq!(read, [0, 1].map(|key| (key, sent_us, read_us)));
}

/// A tape whose rows stand in the order of their times is taken, two rows of one time among them. One whose second row is
/// due a microsecond ahead of its first is refused where it is checked.
#[test]
fn a_tape_with_a_row_due_ahead_of_the_one_before_it_is_refused() {
    let refused = |rows: &[Row]| Tape::checked(rows).err();
    assert_eq!(refused(&[get(4, 0), get(4, 1), get(5, 2)]), None);
    let why = Cut::new("front: row 1 is due ahead of the row before it");
    assert_eq!(refused(&[get(4, 0), get(3, 1), get(5, 2)]), Some(why));
}

/// A row that states no time, as a load's row does, is refused where the tape is checked.
#[test]
fn a_tape_with_a_row_that_has_no_time_of_the_clock_is_refused() {
    let refused = |row: Row| Tape::checked(&[get(0, 0), row]).err();
    assert_eq!(refused(get(5, 1)), None);
    let why = Cut::new("front: row 1 states no time");
    assert_eq!(refused(fill(1)), Some(why));
}

/// A checked tape is armed at a reading behind which the clock has a time for its last row, whose offset is the largest. A
/// last row that is due at the clock's end is taken, and one that is due a microsecond past it is refused. Each row ahead of
/// it has a time behind both readings, so an arming that adds the offset of one of those takes both.
#[test]
fn a_checked_tape_is_armed_only_where_its_last_row_has_a_time_of_the_clock() {
    let rows = [get(0, 0), get(2, 1), get(6, 2)];
    let (plan, tape) = (planned(&mixed(4)), Tape::checked(&rows).unwrap());
    standing_over(&plan, &mut |client, _, objects| {
        let mut refused = |begin_us| Front::tape((tape, begin_us), objects, client).err();
        assert_eq!(refused(u64::MAX - 6), None);
        let why = Cut::new("front: the last row is due past the clock's end");
        assert_eq!(refused(u64::MAX - 5), Some(why));
    });
}

/// The front of `rows` over `client`, its span begun at `at`, for a case that sets the clock:
/// the walk over the rows takes none of its time.
fn armed<'r>(
    rows: &'r [Row],
    at: u64,
    objects: Objects<'r>,
    client: &mut TapeClient<'_>,
) -> Front<'r> {
    let tape = Tape::checked(rows).unwrap();
    Front::tape((tape, at), objects, client).unwrap()
}

/// A step of `front` whose readings all stand at `at`, and in which no request of a tape ends.
pub(super) fn step(
    front: &mut Front<'_>,
    client: &mut TapeClient<'_>,
    at: u64,
) -> Result<bool, Cut> {
    let none = &mut |sample| panic!("no request is answered: {sample:?}");
    front.step(client, &mut || Some(at), none)
}

/// A row starts at the first step that reads its intended time, and not a microsecond ahead of it.
#[test]
fn a_row_starts_at_the_first_step_that_reads_its_time() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let rows = [get(10, 0)];
        let mut tape = armed(&rows, at, objects, client);
        assert_eq!(step(&mut tape, client, at + 9), Ok(false));
        assert_eq!(client.in_flight(), 0, "a row ahead of its time");
        assert_eq!(step(&mut tape, client, at + 10), Ok(false));
        assert_eq!(client.in_flight(), 1, "a row at its time");
    });
}

/// A row that comes due while a step sends another one starts in that step, where a flight is free for it. The step looks for
/// it a microsecond ahead of its time, and the turn that sends the first row opens at its time. Both gets then stand in the
/// link, one of each row's key. A step that looked once would leave the second row to the next one, behind the owner's poll
/// or the duties' turn. Where each later reading of the step stands a microsecond ahead of the second row's time too, that row
/// stays for a later step.
#[test]
fn a_row_that_comes_due_while_a_step_sends_starts_in_that_step() {
    let plan = planned(&mixed(4));
    for (behind_us, due) in [(10, 2), (9, 1)] {
        standing_over(&plan, &mut |client, at, objects| {
            let rows = [get(0, 0), get(10, 1)];
            let mut tape = armed(&rows, at, objects, client);
            let mut readings = [at, at, at, at + 9].into_iter();
            let clock = &mut || readings.next().or(Some(at + behind_us));
            let none = &mut |sample| panic!("no request is answered: {sample:?}");
            assert_eq!(tape.step(client, clock, none), Ok(false));
            let sent = frames(&client.net, 1).into_iter();
            let gets = sent.filter(|frame| frame.kind == Kind::Get);
            let gets: Vec<_> = gets.map(|frame| frame.key).collect();
            assert_eq!(gets, [0, 1].map(key_bytes)[..due], "at {behind_us} us");
            assert_eq!((client.in_flight(), client.admitted()), (due, due));
        });
    }
}

/// A front starts one flight and as many as the client has places for at the owner, where one row more is due, and the client
/// has a slot for each of them. None and one past that count are each a cut that starts nothing. The count is the client's
/// share of the places of a fixture's endpoint: all eight of them, one for each request of the shape's concurrency. Each
/// front states the limit that it ran at, which a record of its rows has to state as its load, and not the eight of the
/// client.
#[test]
fn a_front_starts_as_many_flights_as_the_client_has_places_for_and_no_more() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, mut at, objects| {
        let places = client.places;
        assert_eq!(places, LOAD, "the client's places of a fixture's endpoint");
        let due = |flights: u32| (0..=u64::from(flights)).map(|key| get(0, key));
        for flights in [0, places + 1] {
            let rows: Vec<Row> = due(flights).collect();
            let tape = Tape::checked(&rows).unwrap();
            let front = Front::tape((tape, at), objects, client).unwrap();
            let mut front = front.limited(flights);
            let why = format!(
                "front: {flights} flights over the {places} that the client has places for"
            );
            assert_eq!(step(&mut front, client, at), Err(Cut::new(why)));
            assert_eq!(client.in_flight(), 0, "{flights} flights");
        }
        for flights in [1, places] {
            let rows: Vec<Row> = due(flights).collect();
            let tape = Tape::checked(&rows).unwrap();
            let front = Front::tape((tape, at), objects, client).unwrap();
            let mut front = front.limited(flights);
            assert_eq!(step(&mut front, client, at), Ok(false));
            let stands = (client.in_flight(), client.admitted());
            assert_eq!(stands, (flights as usize, flights as usize));
            assert_eq!(front.flights(), flights, "the limit that the front states");
            at += WAIT_US;
            let end = &mut |_, _, _| Ok(());
            client.turn(&mut || Some(at), end).unwrap();
        }
    });
}

/// A front is cut where the client holds another number of flights than the front has standing: one more, which another
/// front started, and one fewer, whose end the front's caller read itself. The first of the two cuts gives up the other
/// front's get, which then ends as an error at once and as no hit or miss. A caller that turned the client until it holds
/// no flight goes on with another front.
#[test]
fn a_front_is_cut_where_the_client_s_count_of_flights_is_not_its_own() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let other = |held: u32, standing: u32| -> Result<bool, Cut> {
            let counts = format!("of flights is {held} and the front's {standing}");
            Err(Cut::new(format!("front: the client's count {counts}")))
        };
        let rows = [get(0, 0)];
        let mut idle = armed(&[], at, objects, client);
        assert_eq!(step(&mut idle, client, at), Ok(true));
        let mut left = armed(&rows, at, objects, client);
        assert_eq!(step(&mut left, client, at), Ok(false));
        assert_eq!(step(&mut idle, client, at), other(1, 0));
        let at = at + 1;
        let mut ends = Vec::new();
        let end = &mut |flight: Flight, outcome, end_us| {
            ends.push((flight.request.key, outcome, end_us));
            Ok(())
        };
        client.turn(&mut || Some(at), end).unwrap();
        assert_eq!(client.in_flight(), 0, "the flight that the caller read");
        assert_eq!(ends, [(0, Outcome::Error, at)], "the other front's get");
        assert_eq!(step(&mut left, client, at), other(0, 1));
        let mut next = armed(&rows, at, objects, client);
        assert_eq!(step(&mut next, client, at), Ok(false));
        assert_eq!(client.in_flight(), 1, "the next front's row");
    });
}

/// A clock that goes back cuts the front, which answers that cut again over a clock that reads on.
#[test]
fn a_clock_that_goes_back_ends_a_front() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let rows = [get(0, 0)];
        let mut tape = armed(&rows, at, objects, client);
        assert_eq!(step(&mut tape, client, at), Ok(false));
        for at in [at - 1, at] {
            assert_eq!(step(&mut tape, client, at), Err(Cut::new("clock")));
        }
    });
}

/// A tape's first step reads its clock at the span's begin or behind it. One that reads a microsecond ahead of the begin cuts
/// the front, whether a row is due at the begin or the tape is empty, although the client's own last reading stands ahead of
/// both. The empty tape begins behind the other one's begin, so that one does not hold its step. A step that reads the begin
/// itself starts the row.
#[test]
fn a_first_step_that_reads_ahead_of_the_begin_is_a_cut() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let rows = [get(0, 0)];
        for (rows, begin) in [(&rows[..], at + 10), (&[], at + 20)] {
            let mut tape = armed(rows, begin, objects, client);
            assert_eq!(step(&mut tape, client, begin - 1), Err(Cut::new("clock")));
        }
        let mut tape = armed(&rows, at + 20, objects, client);
        assert_eq!(step(&mut tape, client, at + 20), Ok(false));
        assert_eq!(client.in_flight(), 1, "a row at the begin");
    });
}

/// A front is the front of the client that it was made over. An empty tape is armed on one client and stepped with another
/// one, which stands over a link of its own, holds no flight, and whose clock reads a microsecond below the tape's begin.
/// The arming holds the begin against the clock of the first client alone, so the second takes that reading, both count no
/// flight, and a front that knew no client of its own would answer that the tape is done with no reading at its begin or
/// behind it. The step is a cut that names the other client, and the front stays cut over its own client too. Where the
/// other client holds a flight, the cut gives that flight up no more than it started it: the client's next turn still
/// offers it. An empty tape that is stepped with its own client alone is done at its begin and is a cut a microsecond
/// below it.
#[test]
fn a_front_that_is_stepped_with_another_client_than_its_own_is_cut_and_does_not_finish() {
    let sized = mixed(4);
    let owner = endpoint(&planned(&sized));
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let begin = now_us() + 1_000;
    let other = Err(Cut::new(
        "front: a step with another client than the front's own",
    ));
    unheard(&owner, &mut |own| {
        unheard(&owner, &mut |another| {
            let mut tape = armed(&[], begin, objects, own);
            assert_eq!(step(&mut tape, another, begin - 1), other);
            assert_eq!(step(&mut tape, own, begin), other, "a cut front stays cut");
            let begun = (begin - 1, begin - 1);
            let stands = request(Op::Get, 0);
            another.start(begun, stands, objects).unwrap();
            let mut tape = armed(&[], begin, objects, own);
            assert_eq!(step(&mut tape, another, begin - 1), other);
            let mut ends = Vec::new();
            let end = &mut |_, outcome, _| {
                ends.push(outcome);
                Ok(())
            };
            let turned = another.turn(&mut || Some(begin - 1), end);
            assert_eq!(turned, Err(Cut::new("client: a request, NoSession")));
            assert_eq!((another.in_flight(), ends), (1, vec![]), "given up");
        });
        let mut tape = armed(&[], begin, objects, own);
        assert_eq!(step(&mut tape, own, begin - 1), Err(Cut::new("clock")));
        let mut tape = armed(&[], begin, objects, own);
        assert_eq!(step(&mut tape, own, begin), Ok(true));
    });
}

/// A begin that reads a microsecond below the client's last reading arms no tape: the clock went back, and no step behind it
/// would show that. One at that reading arms it, and the tape plays on over a first step that comes long behind the begin,
/// with turns of the client between the two. Its row ends at the deadline behind its start, in a sample that holds the begin
/// as the intended time.
#[test]
fn a_begin_below_the_client_s_last_reading_arms_no_tape() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let rows = [get(0, 0)];
        let tape = Tape::checked(&rows).unwrap();
        let back = Front::tape((tape, at - 1), objects, client).err();
        assert_eq!(back, Some(Cut::new("clock")));
        let mut front = armed(&rows, at, objects, client);
        let none = &mut |_, _, _| Ok(());
        client.turn(&mut || Some(at + 5_000), none).unwrap();
        let late = at + 9_000;
        assert_eq!(step(&mut front, client, late), Ok(false));
        let mut samples = Vec::new();
        let take = &mut |sample: Sample| {
            samples.push((sample.intended_us, sample.start_us, sample.outcome));
            Ok(())
        };
        let ended = front.step(client, &mut || Some(late + WAIT_US), take);
        assert_eq!(ended, Ok(true));
        assert_eq!(samples, [(at, late, Outcome::Error)]);
    });
}

/// A front that is cut sends no request that had not left, also where its caller turns the client on until it holds no
/// flight. A load of two rows starts its first fill, and its second row names no class, which cuts the step ahead of the turn
/// that would send the first one. That fill then ends as an error at the step's reading, and no BEGIN of it stands in the
/// link behind turns that would each have sent one. A fill whose BEGIN has left goes no further than that BEGIN and a request
/// to cancel it, and it ends as an error at its deadline, since the owner of the case answers nothing.
#[test]
fn a_cut_front_sends_nothing_that_had_not_left() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let mut unnamed = fill(1);
        unnamed.request.class = OTHER.0;
        let sent = |client: &TapeClient<'_>| {
            let kinds = frames(&client.net, 1).into_iter().map(|frame| frame.kind);
            kinds.collect::<Vec<_>>()
        };
        let turned = |client: &mut TapeClient<'_>, at: u64| {
            let mut ends = Vec::new();
            let end = &mut |flight: Flight, outcome, end_us| {
                ends.push((flight.request.key, outcome, end_us));
                Ok(())
            };
            client.turn(&mut || Some(at), end).unwrap();
            ends
        };
        let rows = [fill(3), unnamed];
        let mut load = Front::load(&rows, objects, client);
        let why = Cut::new("client: key 1 names no class");
        assert_eq!(step(&mut load, client, at), Err(why));
        let left = (turned(client, at + 1), sent(client));
        assert_eq!(left, (vec![(3, Outcome::Error, at)], vec![]));
        assert!(turned(client, at + 2).is_empty());
        assert_eq!((client.in_flight(), sent(client)), (0, vec![]));
        let mut load = Front::load(&rows[..1], objects, client);
        let at = at + 10;
        assert_eq!(step(&mut load, client, at), Ok(false));
        assert_eq!(step(&mut load, client, at - 1), Err(Cut::new("clock")));
        assert!(turned(client, at + 1).is_empty());
        assert_eq!(sent(client), [Kind::PutBegin, Kind::PutCancel]);
        let deadline = at + WAIT_US;
        assert_eq!(turned(client, deadline), [(3, Outcome::Error, deadline)]);
        assert_eq!(client.in_flight(), 0);
    });
}

/// A load whose fill failed is cut, and it answers that cut again although no flight of its own is left.
#[test]
fn a_load_whose_fill_failed_is_cut_and_stays_cut_with_no_flight_left() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let rows = [fill(1)];
        let mut load = Front::load(&rows, objects, client);
        assert_eq!(step(&mut load, client, at), Ok(false));
        let failed = Err(Cut::new("load: the fill of key 1 error"));
        for _ in 0..2 {
            assert_eq!(step(&mut load, client, at + WAIT_US), failed);
            assert_eq!((client.in_flight(), load.counts().fills_failed), (0, 1));
        }
    });
}

/// A get that the product's client took ends failed in the turn that opens exactly at its deadline, and not in one that
/// opens a microsecond ahead of it. Its sample holds the turn that took it and the deadline.
#[test]
fn a_get_that_the_client_took_ends_failed_in_the_turn_that_opens_at_its_deadline() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, at, objects| {
        let rows = [get(0, 0)];
        let mut tape = armed(&rows, at, objects, client);
        let mut ends = Vec::new();
        let take = &mut |sample: Sample| {
            ends.push((sample.start_us, sample.end_us, sample.outcome));
            Ok(())
        };
        let deadline = at + WAIT_US;
        for (at, ended) in [(at, false), (deadline - 1, false), (deadline, true)] {
            let stepped = tape.step(client, &mut || Some(at), take);
            assert_eq!(stepped, Ok(ended));
            assert_eq!(client.admitted(), usize::from(!ended));
        }
        assert_eq!(ends, [(at, deadline, Outcome::Error)]);
        assert_eq!(tape.counts().failed, 1);
    });
}

/// The last start whose deadline the clock can read is taken, and one a microsecond later is a cut that starts nothing.
#[test]
fn the_last_start_that_has_a_deadline_is_taken() {
    let plan = planned(&mixed(4));
    standing_over(&plan, &mut |client, _, objects| {
        let at = u64::MAX - WAIT_US;
        let rows = [get(0, 0), get(1, 1)];
        let mut tape = armed(&rows, at, objects, client);
        assert_eq!(step(&mut tape, client, at), Ok(false));
        let why = Cut::new("client: a deadline past the clock");
        assert_eq!(step(&mut tape, client, at + 1), Err(why));
        assert_eq!(client.in_flight(), 1, "the last row that has a deadline");
    });
}

/// A load's fill that the owner refuses, over the product's wire. The client gives eight fills up at their deadline, to
/// which the case steps the client's clock alone, and the owner keeps each to that deadline on its own clock, 30 s on, with
/// the wire slot of its request. The load's fill takes the lowest of these slots again, so the owner refuses it. The
/// refusal that the client reads in time is counted, and the fill is sent again. The next one is read in a turn that opens
/// a microsecond ahead of the fill's deadline and whose second reading stands at it: that fill failed, which cuts the load,
/// and no BEGIN leaves behind it.
#[test]
fn a_refusal_that_a_load_reads_at_its_deadline_fails_the_fill_and_is_not_sent_again() {
    fn step(
        front: &mut Front<'_>,
        client: &mut TapeClient<'_>,
        (opened, then): (u64, u64),
    ) -> Result<bool, Cut> {
        let none = &mut |sample| panic!("a load's sample: {sample:?}");
        let mut opened = Some(opened);
        front.step(client, &mut || opened.take().or(Some(then)), none)
    }
    let sized = mixed(9);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (load, mut begun) = ([fill(8)], None);
    let plan = planned(&sized);
    let mut front = None;
    watched_over(&plan, &mut |_| {}, &mut |turn| {
        let client = &mut *turn.client.borrow_mut();
        let front = front.get_or_insert_with(|| Front::load(&load, objects, client));
        let net = Rc::clone(&client.net);
        let stand = |side: usize, kind: Kind| {
            let frames = frames(&net, side).into_iter();
            frames.filter(|frame| frame.kind == kind).count()
        };
        let Some(at) = begun else {
            let at = now_us();
            if client.ready() {
                for key in 0..FLIGHTS as u64 {
                    let fill = request(Op::Fill, key);
                    client.start((at, at), fill, objects).unwrap();
                }
                begun = Some(at);
            }
            let end = &mut |_, outcome, _| panic!("a fill ended {outcome:?}");
            client.turn(&mut || Some(at), end).unwrap();
            return false;
        };
        let at = at + WAIT_US;
        if stand(0, Kind::PutAuthority) == FLIGHTS {
            let end = &mut |_, outcome, _| {
                assert_eq!(outcome, Outcome::Error);
                Ok(())
            };
            client.turn(&mut || Some(at), end).unwrap();
            assert_eq!(client.in_flight(), 0, "the fills that hold the shares");
            assert_eq!(step(front, client, (at, at)), Ok(false));
            assert_eq!(stand(1, Kind::PutBegin), 1, "the load's fill");
        }
        if stand(0, Kind::PutError) == 0 {
            return false;
        }
        if front.counts().fills_refused == 0 {
            assert_eq!(step(front, client, (at, at)), Ok(false));
            assert_eq!(front.counts().fills_refused, 1);
            assert_eq!(stand(1, Kind::PutBegin), 1, "the refused fill, sent again");
            return false;
        }
        let deadline = at + WAIT_US;
        let failed = Err(Cut::new("load: the fill of key 8 error"));
        assert_eq!(step(front, client, (deadline - 1, deadline)), failed);
        let counts = front.counts();
        assert_eq!((counts.fills_refused, counts.fills_failed), (1, 1));
        assert_eq!((client.in_flight(), stand(1, Kind::PutBegin)), (0, 0));
        true
    });
}

/// Nine gets of the largest class are due at once. The frames in the link show eight of them asked and unanswered
/// together, and never a ninth, and that the owner has sent a part of each of the eight objects ahead of the first end
/// that it sends. The eight that the link shows ahead of that end are the first eight rows of the tape, by their keys, and
/// the one that waits is the ninth. It starts behind the first end of the eight, at a reading of the step that sent it as
/// [`played`] asserts, and its sample holds its wait: it keeps the intended
/// time that it shares with them. The load's first eight fills stand at the owner together in the same way, by the owner's
/// authority for each. The load starts its fills of one fragment last for that, since an owner that takes such a fill ahead
/// of its READY sends no authority for it. A pressure error to a get fails the case, and all nine gets hit in the end. One
/// to a fill of the load does not: the load sends that fill again. The case says nothing of a wait inside the owner.
///
/// The device of a busy host can give one object back long ahead of the others, and the owner would then send that one whole
/// with no part of another on the link. A fixture's endpoint gives a get a window of 4 fragments, where an object
/// has 30, and the client's ACKs are lost until a part of each of the eight was sent ([`Wired::gathers`]).
#[test]
fn eight_flights_stand_at_the_owner_together_and_a_ninth_row_waits_inside_its_sample() {
    let keys = (0..36).filter(|key| request(Op::Get, *key).class == 2);
    let rows: Vec<Row> = keys.map(|key| get(0, key)).collect();
    let plan = planned(&mixed(36));
    let left = played_over(&plan, LOAD, 36, std::slice::from_ref(&rows));
    let Stretch {
        begin_us, samples, ..
    } = &left.stretches[0];
    let hits = |sample: &Sample| (sample.intended_us, sample.outcome) == (*begin_us, Outcome::Hit);
    assert!(
        samples.len() == 9 && samples.iter().all(hits),
        "{samples:?}"
    );
    let (eight, ninth) = samples.split_at(8);
    let started: BTreeSet<u64> = eight.iter().map(|sample| sample.key).collect();
    let due = [2, 6, 10, 14, 18, 22, 26, 30];
    let asked = BTreeSet::from(due.map(key_bytes));
    assert_eq!(left.wired[1].first, asked, "asked ahead of the first end");
    assert_eq!((started, ninth[0].key), (BTreeSet::from(due), 34));
    let first_end = eight.iter().map(|sample| sample.end_us).min().unwrap();
    let last_start = eight.iter().map(|sample| sample.start_us).max().unwrap();
    assert!(last_start < first_end, "the eight did not stand together");
    assert!(ninth[0].start_us > first_end, "the ninth did not wait");
    for (wired, what) in left.wired.iter().zip(["fills", "gets"]) {
        let stood = (wired.most, wired.together);
        assert_eq!(stood, (FLIGHTS, FLIGHTS), "{what} at once");
    }
}

/// What a front sends behind each end of a request. A load sends a fill that the owner refused again, so each of its rows
/// is acknowledged once in the end, and ends at one that failed. A tape sends a fill for a get that missed and nothing for
/// any other end, so a refused or failed request of a tape stays the one that its count shows.
#[test]
fn a_load_sends_a_refused_fill_again_and_a_tape_answers_a_miss_alone() {
    let [get, fill] = [Op::Get, Op::Fill].map(|op| request(op, 6));
    let cut = |end: &str| Err(Cut::new(format!("load: the fill of key 6 {end}")));
    for (load, sent, outcome, next) in [
        (true, fill, Outcome::Acked, Ok(None)),
        (true, fill, Outcome::Refused, Ok(Some(fill))),
        (true, fill, Outcome::Error, cut("error")),
        (false, get, Outcome::Miss, Ok(Some(fill))),
        (false, get, Outcome::Hit, Ok(None)),
        (false, get, Outcome::Refused, Ok(None)),
        (false, get, Outcome::Mismatched, Ok(None)),
        (false, get, Outcome::Error, Ok(None)),
        (false, fill, Outcome::Acked, Ok(None)),
        (false, fill, Outcome::Refused, Ok(None)),
        (false, fill, Outcome::Error, Ok(None)),
    ] {
        assert_eq!(answered(load, sent, outcome), next, "{load} {outcome:?}");
    }
}
