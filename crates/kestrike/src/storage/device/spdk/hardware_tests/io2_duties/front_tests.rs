//! The front over the simulated rig: the load, a tape's hits and misses with their samples, the bound of its flights, and
//! its steps under a clock that a case sets.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::super::cell::ops::{Class, Op, Outcome, Request, key_bytes};
use super::super::cell::timed::{Row, Sample};
use super::super::io2::tenure::Counted;
use super::client::{Objects, TapeClient, WAIT_US};
use super::client_tests::{SEED, frames, mixed, now_us, request, watched};
use super::front::{Front, answered};
use super::host_form;
use crate::net::link::Net;
use crate::net::{Header, Kind, Status};
use crate::storage::device::spdk::hardware_tests::cell::owner::Cut;

const FLIGHTS: usize = 8;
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

/// Whether `frame` ends its request. A get that hits ends on the last of its frames of the kind that the form names. The
/// link of these cases carries no reordering, so the last fragment by its index is the last to come. The product's client
/// asks for the whole object instead, and the module takes its outcome and picks no fragment.
fn ends(frame: &Header) -> bool {
    match frame.kind {
        Kind::Error | Kind::PutResult | Kind::PutError => true,
        kind => kind == host_form::hit_end() && frame.index + 1 >= frame.count,
    }
}

/// What the frames in the link show of a client's requests, by their wire IDs: those that it asked and those whose end
/// the owner sent.
#[derive(Default)]
struct Wired {
    /// Each asked request's operation and key.
    asked: BTreeMap<u64, (Op, [u8; 32])>,
    /// The requests that the owner has taken up: a fill by its authority, and a get by a fragment of its reply ahead of
    /// the object's last one.
    taken: BTreeSet<u64>,
    /// The requests whose end was seen.
    answered: BTreeSet<u64>,
    /// The requests whose end was first seen ahead of this call of the watch, each with the kind of the frame. Each gives
    /// its sample in this call.
    due: BTreeMap<u64, Kind>,
    /// The most requests that stood asked and not answered behind a turn of the client.
    most: usize,
    /// The requests that the owner had taken up when it sent the first end.
    together: usize,
}

impl Wired {
    /// Reads the frames that stand toward the client, ahead of the turn that can take them. The owner can send the end of
    /// an earlier request again, of a load's among them, so a frame counts for a request that was seen asked alone. A get
    /// of these cases that ends on an error frame missed. The owner can refuse a fill where its publication cannot record
    /// it, as while the log is not open, with `ObjectPressure`, and where the publication meets a hold of another thread,
    /// with `Contended`. Each status has other causes too. A refusal of any other status fails the case.
    fn ahead(&mut self, net: &RefCell<Net<'_>>) {
        self.due.clear();
        for frame in frames(net, 0) {
            let id = frame.request;
            if !self.asked.contains_key(&id) {
                continue;
            }
            let begun = frame.kind == Kind::Data && frame.index + 1 < frame.count;
            if begun || frame.kind == Kind::PutAuthority {
                self.taken.insert(id);
            }
            let known: &[Status] = match frame.kind {
                Kind::Error => &[Status::Missing],
                Kind::PutError => &[Status::ObjectPressure, Status::Contended],
                _ => &[],
            };
            let known = known.is_empty() || known.iter().any(|&known| known as u16 == frame.status);
            assert!(known, "{:?} of status {}", frame.kind, frame.status);
            if ends(&frame) {
                if self.answered.is_empty() {
                    self.together = self.taken.len();
                }
                if self.answered.insert(id) {
                    self.due.insert(id, frame.kind);
                }
            }
        }
    }

    /// Reads the requests that stand toward the owner, behind the turn that sent them.
    fn behind(&mut self, net: &RefCell<Net<'_>>) {
        for frame in frames(net, 1) {
            let op = match frame.kind {
                Kind::Get => Op::Get,
                Kind::PutBegin => Op::Fill,
                _ => continue,
            };
            self.asked.insert(frame.request, (op, frame.key));
        }
        self.most = self.most.max(self.asked.len() - self.answered.len());
    }

    /// Holds `sample`, which a turn hands over, to the one frame that ended its request: a frame that stood in the link
    /// ahead of this call of the watch and of no earlier one, stands there no more, is of the kind that the outcome asks
    /// for, and gave no sample yet.
    fn sampled(&mut self, net: &RefCell<Net<'_>>, sample: &Sample) {
        let asked = (sample.op, key_bytes(sample.key));
        let kind = match sample.outcome {
            Outcome::Miss => Kind::Error,
            Outcome::Acked => Kind::PutResult,
            Outcome::Refused => Kind::PutError,
            _ => host_form::hit_end(),
        };
        let stands = frames(net, 0);
        let read = |id: &u64| {
            !stands
                .iter()
                .any(|frame| (frame.request, frame.kind) == (*id, kind))
        };
        let ended = self
            .due
            .iter()
            .find(|&(id, ended)| self.asked[id] == asked && *ended == kind && read(id));
        let id = *ended
            .unwrap_or_else(|| panic!("no frame ended {sample:?}"))
            .0;
        self.due.remove(&id);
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
/// behind it in turn, each through a front of its own of `flights` flights. It plays until the owner's report has named
/// two new checkpoints of the tenure since the tape began and a get has hit a key that the tape filled, or no stretch is
/// left. All of it is one tenure over the simulated rig. The tape's rows can name one class more than the load's,
/// [`OTHER`], whose objects have the length of the first class under another split.
///
/// # Panics
///
/// Where the load hands out a sample or ends without an acknowledgment of each key, and where a sample is handed over
/// that [`Wired::sampled`] refuses, or in a call in which the client received nothing, or that ends at another reading
/// than the clock's last, or at one that the clock gave ahead of the client's receive. Where a sample is handed over
/// behind the duties' turn: the owner sends at most eight datagrams a poll, the client receives as many a call, and so the
/// call ahead of the duties' turn reads all that the owner sent. And where that call is the first to see a new
/// checkpoint, which the duties' turn alone hands the owner's report, so it did not stand ahead of it.
fn played(flights: usize, (keys, population): (u64, u64), tape: &[Vec<Row>]) -> Played {
    let sized = mixed(keys);
    let mut classes = sized.0.classes.clone();
    classes.push(OTHER.1);
    let objects = Objects {
        seed: SEED,
        classes: &classes,
    };
    let load: Vec<Row> = (0..population).map(fill).collect();
    let mut front = Front::load(&load, objects, FLIGHTS);
    let (clock, mut rest) = (Ticking::default(), tape.iter());
    let mut newest = None;
    let mut left = Played {
        stretches: Vec::new(),
        checkpoints: 0,
        wired: Default::default(),
    };
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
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
        let readings = Cell::new(0);
        let read = &mut || {
            readings.set(readings.get() + 1);
            clock.read(received())
        };
        let ended = match left.stretches.last_mut() {
            None => {
                let none = &mut |sample| panic!("a load's sample: {sample:?}");
                front.step(&mut client, read, none).unwrap()
            }
            Some(stretch) => {
                left.checkpoints += usize::from(fresh);
                let take = &mut |sample: Sample| {
                    assert!(!turn.behind, "read behind the duties' turn: {sample:?}");
                    wired.sampled(&net, &sample);
                    assert_eq!(readings.get(), 2, "read a poll late: {sample:?}");
                    let read = (clock.last_us.get(), clock.received.get());
                    assert_eq!((sample.end_us, received()), read, "read behind the end");
                    stretch.samples.push(sample);
                    Ok(())
                };
                let ended = front.step(&mut client, read, take).unwrap();
                let due = &wired.due;
                assert!(due.is_empty(), "ends read with no sample: {due:?}");
                ended
            }
        };
        wired.behind(&net);
        if !ended {
            return false;
        }
        match left.stretches.last_mut() {
            None => {
                let counts = front.counts();
                assert_eq!(counts.completed - counts.fills_refused, population);
                assert_eq!((counts.hits, counts.fills_failed), (0, 0));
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
        let begin_us = clock.read(received()).unwrap();
        front = Front::tape((rows, begin_us), objects, flights);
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
/// and the loaded bytes under another split into metadata and body.
#[test]
fn each_key_that_a_load_filled_hits_with_its_exact_bytes_at_the_row_s_intended_time() {
    let mut rows: Vec<Row> = (0..26).map(|nth| get(nth * 2_000, nth % 24)).collect();
    rows[24].request.version = 2;
    rows[25].request = Request {
        class: OTHER.0,
        ..rows[0].request
    };
    let left = played(FLIGHTS, (24, 24), std::slice::from_ref(&rows));
    let Stretch {
        begin_us,
        samples,
        counts,
    } = &left.stretches[0];
    assert_eq!((samples.len(), counts.hits, counts.failed), (26, 24, 2));
    let (sized, _) = mixed(24);
    for (nth, (row, sample)) in rows.iter().zip(samples).enumerate() {
        let outcome = match nth {
            0..24 => Outcome::Hit,
            _ => host_form::mismatched(),
        };
        let bytes = match row.request.class {
            4 => OTHER.1.body,
            class => sized.classes[class].body,
        };
        let asked = (row.request.key, Op::Get, outcome, bytes as u64);
        assert_eq!((sample.key, sample.op, sample.outcome, sample.bytes), asked);
        assert_eq!(sample.intended_us, begin_us + row.offset_us.unwrap());
        assert!(sample.start_us >= sample.intended_us && sample.end_us > sample.start_us);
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
/// opening. Such a fill counts as refused, and its key stays absent.
#[test]
fn a_get_that_misses_is_answered_by_an_acknowledged_fill_while_the_duties_passes_go_on() {
    // A new key each 50 ms, and between two of them the key that is ten behind the first.
    let stretch = |at: u64| -> Vec<Row> {
        let keys = (0..10).map(|nth| (nth * 50_000, 10 * at + nth));
        keys.flat_map(|(due_us, key)| [get(due_us, key + 10), get(due_us + 25_000, key)])
            .collect()
    };
    let tape: Vec<Vec<Row>> = (0..40).map(stretch).collect();
    let left = played(FLIGHTS, (10 + 400, 10), &tape);
    let (stretches, checkpoints) = (&left.stretches, left.checkpoints);
    let mut resident: BTreeSet<u64> = (0..10).collect();
    let (mut acked, mut refused, mut read_back) = (0, 0, 0);
    for (rows, played) in tape.iter().zip(stretches) {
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
                    refused += 1;
                }
            }
        }
        assert!(samples.next().is_none(), "a sample of no request");
    }
    let counts = stretches.iter().map(|played| played.counts);
    let counted = counts.map(|counts| (counts.fills_refused, counts.completed));
    let counted = counted.fold((0, 0), |sum, more| (sum.0 + more.0, sum.1 + more.1));
    let sampled = stretches.iter().map(|played| played.samples.len() as u64);
    println!("{acked} fills acknowledged, {refused} refused, {checkpoints} new checkpoints");
    assert_eq!(counted, (refused, sampled.sum()));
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
/// That reading is the step's second, behind the one that opens the turn, so no start of the step stands ahead of it. The
/// fills that the two misses ask for start behind it and leave in the same step. Both gets start at the reading of the
/// turn that sent them. The caller's own cut at the end of a fill then ends the front, and it answers that cut again.
#[test]
fn two_ends_that_one_poll_reads_share_the_reading_behind_it() {
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (rows, clock) = ([get(0, 0), get(0, 1)], Ticking::default());
    let mut front = Front::tape((&rows, now_us()), objects, FLIGHTS);
    let mut read = Vec::new();
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let ends = frames(&client.net, 0).into_iter();
        let ends = ends.filter(|frame| frame.kind == Kind::Error).count();
        if client.in_flight() == 2 && ends < 2 && read.is_empty() {
            return false;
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
        let readings = Cell::new(0);
        let take = &mut |sample: Sample| {
            assert_eq!(readings.get(), 2, "a start ahead of the read of {sample:?}");
            read.push((sample.start_us, sample.end_us));
            clock.last_us.set(clock.last_us.get() + 1_000);
            Ok(())
        };
        let clock = &mut || {
            readings.set(readings.get() + 1);
            clock.read(0)
        };
        let step = front.step(&mut client, clock, take);
        assert_eq!(step, Ok(false));
        let sent = frames(&client.net, 1).into_iter();
        let fills = sent.filter(|frame| frame.kind == Kind::PutBegin).count();
        assert_eq!(fills, read.len(), "the fills that left");
        false
    });
    assert_eq!(read[0], read[1]);
}

/// The front under a clock that the case sets, over a client whose session stands and that the owner answers nothing
/// meanwhile. A row starts at the first step that reads its intended time and not a microsecond ahead of it. A front of no
/// flight or of nine, a front that has fewer flights standing than the client holds, one that has more, a clock that goes
/// back and a load's fill that failed are each a cut. A front that was cut answers its cut from then on, also where no
/// flight of its own is left. A caller that turns the client until it holds no flight goes on with another front. The last
/// start whose deadline the clock can read is taken, and one a microsecond later is a cut that starts nothing.
#[test]
fn a_row_starts_at_the_first_step_of_its_time_and_the_first_cut_ends_a_front() {
    fn step(front: &mut Front<'_>, client: &mut TapeClient<'_>, at: u64) -> Result<bool, Cut> {
        let none = &mut |sample| panic!("no request is answered: {sample:?}");
        front.step(client, &mut || Some(at), none)
    }
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (rows, load) = ([get(10, 0)], [fill(1)]);
    watched(&sized, &mut |turn| {
        let client = &mut *turn.client.borrow_mut();
        let at = client.read(&mut || Some(now_us())).unwrap();
        let mut idle = Front::tape((&[], at), objects, FLIGHTS);
        assert_eq!(step(&mut idle, client, at), Ok(true));
        if !client.ready() {
            return false;
        }
        for flights in [0, FLIGHTS + 1] {
            let mut front = Front::tape((&rows, at), objects, flights);
            let why = format!("front: {flights} flights over an owner of 8 PUTs");
            assert_eq!(step(&mut front, client, at + 10), Err(Cut::new(why)));
        }
        let mut load = Front::load(&load, objects, FLIGHTS);
        assert_eq!(step(&mut load, client, at), Ok(false));
        let failed = Err(Cut::new("load: the fill of key 1 error"));
        let at = at + WAIT_US;
        assert_eq!(step(&mut load, client, at), failed);
        assert_eq!((client.in_flight(), load.counts().fills_failed), (0, 1));
        assert_eq!(step(&mut load, client, at), failed);

        let mut tape = Front::tape((&rows, at), objects, FLIGHTS);
        assert_eq!(step(&mut tape, client, at + 9), Ok(false));
        assert_eq!(client.in_flight(), 0, "a row ahead of its time");
        assert_eq!(step(&mut tape, client, at + 10), Ok(false));
        assert_eq!(client.in_flight(), 1, "a row at its time");
        let why = Cut::new("front: the client's count of flights is 1 and the front's 0");
        assert_eq!(step(&mut idle, client, at + 10), Err(why));
        for at in [at + 9, at + 10] {
            assert_eq!(step(&mut tape, client, at), Err(Cut::new("clock")));
        }

        let drop = &mut |_, _, _| Ok(());
        let at = at + 10 + WAIT_US;
        client.turn(&mut || Some(at), drop).unwrap();
        let mut left = Front::tape((&rows, at), objects, FLIGHTS);
        assert_eq!(step(&mut left, client, at + 10), Ok(false));
        let at = u64::MAX - WAIT_US - 10;
        client.turn(&mut || Some(at), drop).unwrap();
        let why = Cut::new("front: the client's count of flights is 0 and the front's 1");
        assert_eq!(step(&mut left, client, at), Err(why));
        let rows = [get(10, 0), get(11, 1)];
        let mut tape = Front::tape((&rows, at), objects, FLIGHTS);
        assert_eq!(step(&mut tape, client, at + 10), Ok(false));
        let why = Cut::new("client: a deadline past the clock");
        assert_eq!(step(&mut tape, client, at + 11), Err(why));
        assert_eq!(client.in_flight(), 1, "the last row that has a deadline");
        true
    });
}

/// A load's fill that the owner refuses, over the product's wire. Eight fills of the case hold the owner's PUT shares: the
/// client gives them up at their deadline, to which the case steps the client's clock alone, and the owner keeps each to
/// that deadline on its own clock, 30 s on. So it refuses the load's fill. The refusal that the client reads in time is
/// counted, and the fill is sent again. The next one is read in a turn that opens a microsecond ahead of the fill's
/// deadline and whose second reading stands at it: that fill failed, which cuts the load, and no BEGIN leaves behind it.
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
    let mut front = Front::load(&load, objects, FLIGHTS);
    watched(&sized, &mut |turn| {
        let client = &mut *turn.client.borrow_mut();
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
            assert_eq!(step(&mut front, client, (at, at)), Ok(false));
            assert_eq!(stand(1, Kind::PutBegin), 1, "the load's fill");
        }
        if stand(0, Kind::PutError) == 0 {
            return false;
        }
        if front.counts().fills_refused == 0 {
            assert_eq!(step(&mut front, client, (at, at)), Ok(false));
            assert_eq!(front.counts().fills_refused, 1);
            assert_eq!(stand(1, Kind::PutBegin), 1, "the refused fill, sent again");
            return false;
        }
        let deadline = at + WAIT_US;
        let failed = Err(Cut::new("load: the fill of key 8 error"));
        assert_eq!(step(&mut front, client, (deadline - 1, deadline)), failed);
        let counts = front.counts();
        assert_eq!((counts.fills_refused, counts.fills_failed), (1, 1));
        assert_eq!((client.in_flight(), stand(1, Kind::PutBegin)), (0, 0));
        true
    });
}

/// Nine gets of the largest class are due at once. The frames in the link show eight of them asked and unanswered
/// together, and never a ninth, and that the owner has sent a part of each of the eight objects ahead of the first end
/// that it sends. The ninth starts behind the first end of the eight, and its sample holds its wait: it keeps the intended
/// time that it shares with them. The load's first eight fills stand at the owner together in the same way, by the owner's
/// authority for each. A pressure error, where the owner sends one, fails the case, and all nine gets hit in the end. That
/// says nothing of a wait inside the owner.
#[test]
fn eight_flights_stand_at_the_owner_together_and_a_ninth_row_waits_inside_its_sample() {
    let keys = (0..36).filter(|key| request(Op::Get, *key).class == 2);
    let rows: Vec<Row> = keys.map(|key| get(0, key)).collect();
    let left = played(FLIGHTS, (36, 36), std::slice::from_ref(&rows));
    let Stretch {
        begin_us, samples, ..
    } = &left.stretches[0];
    let hits = |sample: &Sample| (sample.intended_us, sample.outcome) == (*begin_us, Outcome::Hit);
    assert!(
        samples.len() == 9 && samples.iter().all(hits),
        "{samples:?}"
    );
    let (eight, ninth) = samples.split_at(8);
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
        (false, get, host_form::mismatched(), Ok(None)),
        (false, get, Outcome::Error, Ok(None)),
        (false, fill, Outcome::Acked, Ok(None)),
        (false, fill, Outcome::Refused, Ok(None)),
        (false, fill, Outcome::Error, Ok(None)),
    ] {
        assert_eq!(answered(load, sent, outcome), next, "{load} {outcome:?}");
    }
}
