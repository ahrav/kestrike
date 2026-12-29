//! The front over the simulated rig: the load, a tape's hits and misses with their samples, and the bound of its flights.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use super::super::cell::ops::{Class, Op, Outcome, Request};
use super::super::cell::owner::Cut;
use super::super::cell::timed::{Row, Sample};
use super::super::io2::tenure::Counted;
use super::client::{Objects, TapeClient};
use super::client_tests::{SEED, frames, mixed, now_us, request, watched};
use super::front::{Front, answered};
use super::host_form;
use crate::net::Kind;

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

/// Whether a frame's byte `kind` is one of `kinds`.
fn one_of(kind: u8, kinds: &[Kind]) -> bool {
    kinds.iter().any(|&known| known as u8 == kind)
}

/// What the frames in the link show of a client's requests, by their wire IDs: those that it asked and those whose end
/// the owner sent.
#[derive(Default)]
struct Wired {
    asked: BTreeSet<[u8; 8]>,
    /// The requests that the owner has taken up: a fill by its authority, a get by its start.
    taken: BTreeSet<[u8; 8]>,
    answered: BTreeSet<[u8; 8]>,
    /// The most requests that stood asked and not answered behind a turn of the client.
    most: usize,
    /// The requests that the owner had taken up when it sent the first end.
    together: usize,
}

impl Wired {
    /// Reads the frames that stand toward the client, ahead of the turn that can take them. The owner can send the end of
    /// an earlier request again, of a load's among them, so a frame counts for a request that was seen asked alone.
    fn ahead(&mut self, client: &TapeClient<'_>) {
        for (kind, id) in frames(client, 0) {
            if !self.asked.contains(&id) {
                continue;
            }
            if one_of(kind, &[Kind::PutAuthority, Kind::Start]) {
                self.taken.insert(id);
            }
            let ends = [Kind::Complete, Kind::Error, Kind::PutResult, Kind::PutError];
            if one_of(kind, &ends) {
                if self.answered.is_empty() {
                    self.together = self.taken.len();
                }
                self.answered.insert(id);
            }
        }
    }

    /// Reads the requests that stand toward the owner, behind the turn that sent them.
    fn behind(&mut self, client: &TapeClient<'_>) {
        let sent = frames(client, 1).into_iter();
        let sent = sent.filter(|(kind, _)| one_of(*kind, &[Kind::Get, Kind::PutBegin]));
        self.asked.extend(sent.map(|(_, id)| id));
        self.most = self.most.max(self.asked.len() - self.answered.len());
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
/// behind it in turn, each through a front of its own, until the owner's report has named two new checkpoints of the
/// tenure since the tape began or no stretch is left. All of it is one tenure over the simulated rig. The tape's rows can
/// name one class more than the load's, [`OTHER`], whose objects have the length of the first class under another split.
///
/// # Panics
///
/// Where the load hands out a sample or ends without an acknowledgment of each key, and where a sample is handed over
/// ahead of the frame that ends its request, or ends at a reading that the clock gave ahead of the client's receive of
/// that frame.
fn played(keys: u64, population: u64, tape: &[Vec<Row>]) -> Played {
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
    let (mut named, mut handed) = (None, 0);
    let mut left = Played {
        stretches: Vec::new(),
        checkpoints: 0,
        wired: Default::default(),
    };
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let checkpoint = turn.checkpoint();
        let checkpoint = checkpoint.filter(|named| named.session == turn.session);
        let fresh = checkpoint != std::mem::replace(&mut named, checkpoint);
        let wired = &mut left.wired[usize::from(!left.stretches.is_empty())];
        wired.ahead(&client);
        let (net, answered) = (Rc::clone(&client.net), wired.answered.len());
        let received = || net.borrow().report(0).delivered;
        let read = &mut || clock.read(received());
        let ended = match left.stretches.last_mut() {
            None => {
                let none = &mut |sample| panic!("a load's sample: {sample:?}");
                front.step(&mut client, read, none)
            }
            Some(stretch) => {
                left.checkpoints += usize::from(fresh);
                let take = &mut |sample: Sample| {
                    handed += 1;
                    assert!(handed <= answered, "no frame ended {sample:?}");
                    let read = (clock.last_us.get(), clock.received.get());
                    assert_eq!((sample.end_us, received()), read, "read behind the end");
                    stretch.samples.push(sample);
                    Ok(())
                };
                front.step(&mut client, read, take)
            }
        };
        wired.behind(&client);
        if !ended.unwrap() {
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
                if left.checkpoints >= 2 {
                    return true;
                }
            }
        }
        let Some(rows) = rest.next() else {
            return true;
        };
        let begin_us = clock.read(received()).unwrap();
        front = Front::tape((rows, begin_us), objects, FLIGHTS);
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
    let left = played(24, 24, std::slice::from_ref(&rows));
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
/// A get of the key in the next stretch, which begins behind the last end of this one, then hits. Meanwhile the duties'
/// passes go on: the owner's report names two new checkpoints of the tenure while the stretches play, each a half second
/// of new keys, so that a pass always has a change to publish.
///
/// The owner refuses a fill between a cold tenure's first Publish and its log's opening. Such a fill counts as refused,
/// and its key stays absent and misses once more.
#[test]
fn a_get_that_misses_is_answered_by_an_acknowledged_fill_while_the_duties_passes_go_on() {
    // A new key each 50 ms, and between two of them the key that is ten behind the first.
    let stretch = |at: u64| -> Vec<Row> {
        let keys = (0..10).map(|nth| (nth * 50_000, 10 * at + nth));
        keys.flat_map(|(due_us, key)| [get(due_us, key + 10), get(due_us + 25_000, key)])
            .collect()
    };
    let tape: Vec<Vec<Row>> = (0..40).map(stretch).collect();
    let left = played(10 + 400, 10, &tape);
    let (stretches, checkpoints) = (&left.stretches, left.checkpoints);
    let mut resident: BTreeSet<u64> = (0..10).collect();
    let (mut acked, mut refused) = (0, 0);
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
    assert!(
        acked > refused,
        "{acked} acknowledged and {refused} refused"
    );
    assert!(checkpoints >= 2, "the tenure's new checkpoints");
}

/// Nine gets of the largest class are due at once. The frames in the link show eight of them asked and unanswered
/// together, and never a ninth, and that the owner has taken up all eight ahead of the first end that it sends. The ninth
/// starts behind the first end of the eight, and its sample holds its wait: it keeps the intended time that it shares
/// with them. The load's first eight fills stand at the owner together in the same way. No get is refused, so neither the
/// owner's shares nor the client's own are short of eight.
#[test]
fn eight_flights_stand_at_the_owner_together_and_a_ninth_row_waits_inside_its_sample() {
    let keys = (0..36).filter(|key| request(Op::Get, *key).class == 2);
    let rows: Vec<Row> = keys.map(|key| get(0, key)).collect();
    let left = played(36, 36, std::slice::from_ref(&rows));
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

/// What a front sends behind each end of a request. A load sends a fill that the owner refused again, so a refused fill
/// leaves no key of the population out, and ends at one that failed. A tape sends a fill for a get that missed and
/// nothing for any other end, so a refused or failed request of a tape stays the one that its count shows.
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
