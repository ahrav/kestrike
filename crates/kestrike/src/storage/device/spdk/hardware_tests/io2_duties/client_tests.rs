//! The client of a tenure's owner over the simulated rig: its session, its flights on the wire, and what each end of a
//! request reads as.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::super::cell::ops::{Class, Op, Outcome, Request};
use super::super::cell::owner::{CellRig, Shape};
use super::super::cell::sim::Sim;
use super::super::gated::owner::boot_ticks;
use super::super::io2::tenure::Counted;
use super::client::{Flight, Objects, TapeClient, WAIT_US, fetched, uploaded};
use super::host_form;
use super::sizing::{Plan, RECORD};
use super::sizing_tests::small;
use super::tenure::{Turn, tenure};
use super::tenure_tests::{WAIT, doubled};
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::net::{
    HEADER_LEN, KIND_AT, Kind, Outcome as Fetched, REQUEST_AT, Status, UploadOutcome,
};
use crate::storage::owner_fixture::TestPlatform;

/// The tape's seed of these cases.
pub(super) const SEED: u64 = 5;
/// The metadata and the body of the workload's four classes.
const SIZES: [(usize, usize); 4] = [(48, 8192), (48, 15_743), (48, 241_011), (0, 8076)];

/// A shape of `keys` keys in turn of the workload's four classes, with the keys of each class.
pub(super) fn mixed(keys: u64) -> (Shape, Vec<u64>) {
    let residents = (0..4).map(|class| (keys + 3 - class) / 4).collect();
    (small(keys, &SIZES, RECORD).unwrap(), residents)
}

/// The request `op` for `key` at version 1, of the class that [`mixed`] gives the key.
pub(super) fn request(op: Op, key: u64) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: key as usize % SIZES.len(),
    }
}

/// A reading of the boot clock, in microseconds.
pub(super) fn now_us() -> u64 {
    boot_ticks().unwrap() / 1_000
}

/// Runs a tenure over the simulated rig for the keys of `shape`, `residents` of them of each class, and as many fills
/// again, and has `watch` run each turn until it answers true. The tenure then ends clean.
///
/// # Panics
///
/// Where `watch` has not answered true [`WAIT`] behind the first turn, or the tenure ends otherwise.
pub(super) fn watched(
    (shape, residents): &(Shape, Vec<u64>),
    watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool,
) {
    let setup = owner_setup();
    let plan = Plan::new(shape, residents, 2 * shape.keys, 32).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    let (stop, mut done) = (AtomicBool::new(false), false);
    let mut serving = None;
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        let since = serving.get_or_insert_with(Instant::now);
        done = done || watch(turn);
        stop.store(done || since.elapsed() > WAIT, Ordering::Release);
    });
    assert_eq!((ended, done), (Ok(Exit::Stopped), true));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
}

/// The kind and the wire ID of each frame that stands in the link toward `side`: 0 is the client's and 1 the owner's. A
/// datagram holds one frame, or gets alone.
pub(super) fn frames(client: &TapeClient<'_>, side: usize) -> Vec<(u8, [u8; 8])> {
    let mut seen = Vec::new();
    client.net.borrow_mut().retain(side, |datagram| {
        let packed = datagram[KIND_AT] == Kind::Get as u8;
        for frame in datagram
            .chunks(HEADER_LEN)
            .take(if packed { 64 } else { 1 })
        {
            let wire = frame[REQUEST_AT..REQUEST_AT + 8].try_into().unwrap();
            seen.push((frame[KIND_AT], wire));
        }
        true
    });
    seen
}

/// Eight fills of one client stand at the tenure's owner together, and then eight gets do. The frames in the link say so:
/// the owner has taken up each of the eight, a fill by its authority and a get by its start, ahead of the first end that
/// it sends to any of them. All eight then end served, so the owner's shares and the client's own refused none.
#[test]
fn eight_flights_of_one_client_stand_at_the_owner_together() {
    let (shape, _) = mixed(8);
    // Eight keys of the largest class, whose objects take several round trips each.
    let shape = Shape {
        classes: vec![shape.classes[2]],
        ..shape
    };
    let objects: Vec<Class> = shape.classes.clone();
    let objects = Objects {
        seed: SEED,
        classes: &objects,
    };
    let mut ops = [
        (
            Op::Fill,
            [Kind::PutAuthority, Kind::PutResult],
            Outcome::Acked,
        ),
        (Op::Get, [Kind::Start, Kind::Complete], Outcome::Hit),
    ]
    .into_iter();
    let mut stage = ops.next();
    let (mut started, mut taken, mut ends) = (false, BTreeSet::new(), Vec::new());
    watched(&(shape, vec![8]), &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let Some((op, [begun, ended], served)) = stage else {
            return true;
        };
        if client.ready() && !started {
            for key in 0..8 {
                let (at, class) = (now_us(), 0);
                let request = Request {
                    class,
                    ..request(op, key)
                };
                client.start((at, at), request, objects).unwrap();
            }
            started = true;
        }
        for (kind, wire) in frames(&client, 0) {
            if kind == begun as u8 {
                taken.insert(wire);
            }
            if kind == ended as u8 && ends.is_empty() {
                assert_eq!(
                    taken.len(),
                    8,
                    "{op:?}: the requests that the owner took up"
                );
            }
        }
        let end = &mut |_, outcome| {
            ends.push(outcome);
            Ok(())
        };
        client.turn(now_us(), end).unwrap();
        if ends.len() == 8 {
            assert_eq!(ends, [served; 8], "{op:?}");
            assert_eq!(client.in_flight(), 0);
            (started, stage) = (false, ops.next());
            ends.clear();
            taken.clear();
        }
        false
    });
}

/// A request whose deadline passes with no answer ends failed, one that the owner was asked for as well as one that the
/// client's ten slots had no room for, and its slot frees. Twelve requests are started at once, and the client's clock
/// steps past their deadline behind the turn that sends a batch of eight: fills first, whose end the client does not
/// know, and then gets, whose own batch leaves although the fills had taken every slot.
#[test]
fn a_request_past_its_deadline_ends_failed_and_frees_its_slot() {
    let sized = mixed(12);
    let classes = sized.0.classes.clone();
    let objects = Objects {
        seed: SEED,
        classes: &classes,
    };
    let mut ops = [(Op::Fill, Kind::PutBegin), (Op::Get, Kind::Get)].into_iter();
    let (mut ahead_us, mut ends) = (0, Vec::new());
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let now = now_us() + ahead_us;
        let asks = match client.ready() && client.in_flight() == 0 {
            true => ops.next(),
            false => None,
        };
        for key in 0..asks.map_or(0, |_| 12) {
            let request = request(asks.unwrap().0, key);
            client.start((now, now), request, objects).unwrap();
        }
        let end = &mut |flight: Flight, outcome| {
            ends.push((flight.request.op, outcome));
            Ok(())
        };
        client.turn(now, end).unwrap();
        if let Some((op, kind)) = asks {
            let sent = frames(&client, 1).into_iter();
            let sent = sent.filter(|(sent, _)| *sent == kind as u8).count();
            assert_eq!((client.in_flight(), sent), (12, 8), "{op:?}");
            ahead_us += WAIT_US;
        }
        ends.len() == 24
    });
    let failed = |op| std::iter::repeat_n((op, Outcome::Error), 12);
    let failed = failed(Op::Fill).chain(failed(Op::Get));
    assert_eq!(ends, failed.collect::<Vec<_>>());
}

/// Each end that the product's client reads of a get and of a fill, as the cell's outcome and as the io2 module counts
/// it. A refusal and a failure stand apart, and neither is a success: a get's refusal is the owner's pressure ahead of
/// any byte, and behind handed-out bytes the same status is a failure. A get that ended complete with other bytes than
/// the object's is counted with the failed gets. An expired object reads as missing, as the owner's status for it does.
#[test]
fn an_end_that_is_no_success_counts_as_refused_or_failed_and_as_no_hit_or_acknowledged_fill() {
    let pressure = Status::ReadOpsPressure;
    let one = |member: fn(&mut Counted) -> &mut u64| {
        let mut counted = Counted {
            completed: 1,
            ..Counted::default()
        };
        *member(&mut counted) += 1;
        counted
    };
    let answered = Counted {
        completed: 1,
        ..Counted::default()
    };
    let counted = |op, outcome| {
        let mut counted = Counted::default();
        counted.row(op, outcome);
        counted
    };
    for (end, whole, outcome, count) in [
        (Fetched::Complete, true, Outcome::Hit, one(|c| &mut c.hits)),
        (
            Fetched::Complete,
            false,
            host_form::mismatched(),
            one(|c| &mut c.failed),
        ),
        (Fetched::Missing, false, Outcome::Miss, answered),
        (
            Fetched::Pressure(pressure),
            false,
            Outcome::Refused,
            one(|c| &mut c.refused),
        ),
        (
            Fetched::Incomplete(pressure),
            true,
            Outcome::Error,
            one(|c| &mut c.failed),
        ),
        (
            Fetched::Failed(Status::TimedOut),
            false,
            Outcome::Error,
            one(|c| &mut c.failed),
        ),
    ] {
        assert_eq!(fetched(end, whole), outcome, "{end:?}");
        assert_eq!(counted(Op::Get, outcome), count, "{end:?}");
    }
    for (end, outcome, count) in [
        (UploadOutcome::Published, Outcome::Acked, answered),
        (
            UploadOutcome::Failed(pressure),
            Outcome::Refused,
            one(|c| &mut c.fills_refused),
        ),
        (
            UploadOutcome::Unknown,
            Outcome::Error,
            one(|c| &mut c.fills_failed),
        ),
        (
            UploadOutcome::NotStarted,
            Outcome::Error,
            one(|c| &mut c.fills_failed),
        ),
    ] {
        assert_eq!(uploaded(end), outcome, "{end:?}");
        assert_eq!(counted(Op::Fill, outcome), count, "{end:?}");
    }
}
