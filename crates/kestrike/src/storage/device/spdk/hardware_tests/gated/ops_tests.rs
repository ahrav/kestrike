use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::super::cell::channel::{Call, Remote, Replied, Reply};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Class, Op, Ops, Outcome, Request, Verified, content, key_bytes};
use super::super::cell::owner::{Opened, Shape};
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::endings::{self, Line};
use super::endings_tests::{journaled, lines};
use super::hold_tests::{Ahead, Kept};
use super::instant_tests::heard;
use super::ops::{self, Link, PLANT, Plant, Seen};
use super::owner::{Drain, Tenured, boot_ticks};
use super::owner_tests::{
    Doubled, Run, SEED, record, rig, shape, shard_record, tenured_by, widened,
};
use super::sizing::Pattern;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::records::{CoveragePage, Layout};
use crate::net::link::{Faults, Net, TxRelease};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{
    Invalidated, KIND_AT, Kind, Outcome as Fetched, REQUEST_AT, Status, UploadOutcome,
};
use crate::storage::DomainReport;
use crate::storage::device::disk::CommandToken;
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;

const SPAN: Duration = Duration::from_secs(20);
const WAIT_US: u64 = 500_000;

fn largest() -> usize {
    shape().largest().unwrap()
}

fn largest_class() -> usize {
    (shape().classes.iter())
        .position(|class| class.staged() == largest())
        .unwrap()
}

fn asked(op: Op, key: u64, version: u64, class: usize) -> Request {
    Request {
        op,
        key,
        version,
        class,
    }
}

pub(super) fn fill(key: u64, version: u64, class: usize) -> Request {
    asked(Op::Fill, key, version, class)
}

pub(super) fn get(key: u64, class: usize) -> Request {
    asked(Op::Get, key, 0, class)
}

pub(super) fn invalidate(key: u64, version: u64) -> Request {
    asked(Op::Invalidate, key, version, 0)
}

pub(super) fn bytes(key: u64, version: u64, class: usize) -> Vec<u8> {
    content(SEED, key, version, shape().classes[class].staged())
}

type Log = Rc<RefCell<Vec<Seen>>>;
type Planted = fn(Rc<Cell<bool>>) -> Plant;

fn logged(plant: Plant) -> (Plant, Log) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = Some(Rc::clone(&log));
    (Plant { seen, ..plant }, log)
}

pub(super) fn served(
    (rig, doubled, setup): (&mut Sim<'_>, &mut Doubled, &Setup),
    run: Run<'_>,
    plant: Plant,
    requests: &[Request],
) -> (Tenured, Vec<Result<Reply, String>>) {
    let asked = AtomicBool::new(false);
    let requested = run.requested.unwrap_or(&asked);
    let dir = setup.state.clone();
    PLANT.with(|planted| *planted.borrow_mut() = plant);
    let (tenured, replies) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let clock = clock_us as fn() -> Option<u64>;
            let remote = Remote::adopt(&dir, (RUN, CYCLE), largest(), (clock, SPAN));
            let replies = match remote {
                Ok(mut remote) => (requests.iter()).map(|&ask| remote.call(ask)).collect(),
                Err(why) => vec![Err(why)],
            };
            requested.store(true, Ordering::Release);
            replies
        });
        let run = Run {
            requested: Some(requested),
            stops_at_open: false,
            ..run
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    let taken = PLANT.with(|planted| {
        let planted = planted.borrow();
        planted.link.is_none()
            && planted.seen.is_none()
            && planted.wait_us.is_none()
            && planted.deadline_past_us == 0
    });
    assert!(taken, "the tenure's operations took the plant");
    (tenured, replies)
}

pub(super) fn replied(replies: &[Result<Reply, String>]) -> Vec<Replied> {
    (replies.iter())
        .map(|reply| match reply {
            Ok(reply) => reply.replied.clone(),
            Err(why) => panic!("the owner answered no reply: {why}"),
        })
        .collect()
}

fn stamped(replied: &Replied, timed: bool) -> Option<&[u8]> {
    match replied {
        Replied::Hit {
            version: 0,
            bytes,
            at_us,
            judged_error: false,
        } if at_us.is_some() == timed => Some(bytes),
        _ => None,
    }
}

pub(super) fn hit(replied: &Replied) -> Option<&[u8]> {
    stamped(replied, true)
}

fn faults(loss: u64) -> Faults {
    Faults {
        loss,
        ..Faults::default()
    }
}

fn lossy(op: Op, after: u64) -> Plant {
    let mut from = None;
    let link: Link = Box::new(move |(request, ended), net| {
        let asking = ended.is_none() && request.is_some_and(|request| request.op == op);
        let delivered = net.report(0).delivered;
        from = asking.then(|| from.unwrap_or(delivered));
        let losing = from.is_some_and(|from| delivered.saturating_sub(from) >= after);
        net.set_faults(0, faults(if losing { 100 } else { 0 }));
    });
    Plant {
        wait_us: Some(WAIT_US),
        link: Some(link),
        ..Plant::default()
    }
}

/// The returned clock starts at the boot ticks and advances by at most one millisecond per successful read, even
/// after a long pause of the thread that reads it.
fn paced() -> impl Fn() -> Option<u64> {
    const STEP_NS: u64 = 1_000_000;
    let last = Cell::new(None::<(u64, u64)>);
    move || {
        let read = boot_ticks()?;
        let shown = match last.get() {
            Some((before, shown)) => shown + read.saturating_sub(before).min(STEP_NS),
            None => read,
        };
        last.set(Some((read, shown)));
        Some(shown)
    }
}

fn invalidates(bytes: &[u8]) -> bool {
    bytes.get(KIND_AT) == Some(&(Kind::Invalidate as u8))
}

fn first_invalidate(net: &mut Net<'_>) -> Option<Vec<u8>> {
    let mut first = None;
    net.retain(1, |bytes| match invalidates(bytes) && first.is_none() {
        true => {
            first = Some(bytes.to_vec());
            false
        }
        false => true,
    });
    first
}

/// The link drops the first INVALIDATE. It preserves other traffic and drops later INVALIDATE frames whose bytes
/// differ from the first resend.
fn delivering_the_first_resend_alone(acted: Rc<Cell<bool>>) -> Plant {
    let mut resend: Option<Vec<u8>> = None;
    let link: Link = Box::new(move |(request, ended), net| {
        let asking = ended.is_none() && request.is_some_and(|request| request.op == Op::Invalidate);
        if !asking {
            return;
        }
        if !acted.get() {
            acted.set(first_invalidate(net).is_some());
            return;
        }
        net.retain(1, |bytes| {
            !invalidates(bytes) || resend.get_or_insert_with(|| bytes.to_vec()).as_slice() == bytes
        });
    });
    Plant {
        wait_us: Some(WAIT_US),
        link: Some(link),
        ..Plant::default()
    }
}

fn delivering_the_first_send_in_place_of_its_resend(acted: Rc<Cell<bool>>) -> Plant {
    let mut held = None;
    let link: Link = Box::new(move |(request, ended), net| {
        let asking = ended.is_none() && request.is_some_and(|request| request.op == Op::Invalidate);
        if !asking {
            return;
        }
        if acted.get() {
            net.retain(1, |bytes| !invalidates(bytes));
            return;
        }
        match (first_invalidate(net), held.take()) {
            (Some(first), None) => held = Some(first),
            (Some(_), Some(first)) => {
                net.inject(1, &first);
                acted.set(true);
            }
            (None, kept) => held = kept,
        }
    });
    Plant {
        wait_us: Some(WAIT_US),
        link: Some(link),
        ..Plant::default()
    }
}

#[test]
fn a_fill_hits_an_invalidation_misses_and_a_fill_at_the_next_version_hits() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requests = [
        fill(1, 1, 0),
        get(1, 0),
        invalidate(1, 1),
        get(1, 0),
        fill(1, 0, 0),
        fill(1, 2, 0),
        get(1, 0),
        invalidate(1, 0),
        invalidate(1, 2),
        get(1, 0),
        fill(1, 2, 0),
        fill(1, 3, 0),
        get(1, 0),
    ];
    let (plant, log) = logged(Plant::default());
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        plant,
        &requests,
    );
    assert_eq!(
        (tenured.open, &tenured.stopped, &tenured.ended),
        (Opened::Cold, &Stopped::Clean, &None),
        "{tenured:?}"
    );
    let seen = replied(&replies);
    let hits: Vec<_> = (seen.iter())
        .map(|replied| hit(replied).is_some())
        .collect();
    assert_eq!(
        hits,
        [
            false, true, false, false, false, false, true, false, false, false, false, false, true
        ],
        "{seen:?}"
    );
    assert_eq!(
        [&seen[0], &seen[2], &seen[3], &seen[4], &seen[5], &seen[7]],
        [
            &Replied::Acked,
            &Replied::Acked,
            &Replied::Miss,
            &Replied::Refused,
            &Replied::Acked,
            &Replied::Error
        ]
    );
    assert_eq!(
        seen[8..12],
        [
            Replied::Acked,
            Replied::Miss,
            Replied::Refused,
            Replied::Acked
        ],
        "{seen:?}"
    );
    assert_eq!(hit(&seen[1]), Some(&bytes(1, 1, 0)[..]));
    assert_eq!(hit(&seen[6]), Some(&bytes(1, 2, 0)[..]));
    assert_eq!(hit(&seen[12]), Some(&bytes(1, 3, 0)[..]));
    let session = record(&setup, "cell-open.1")["session"].as_u64();
    for reply in &replies {
        assert_eq!(reply.as_ref().ok().map(|reply| reply.session), session);
    }
    let local = |seen: &&Seen| matches!(seen, Seen::Refused(_) | Seen::Late(_));
    let locals: Vec<_> = log.borrow().iter().filter(local).copied().collect();
    assert_eq!(locals, [Seen::Refused(Op::Invalidate)], "an empty interval");
    let refused = Seen::Uploaded(UploadOutcome::Failed(Status::Covered));
    assert!(log.borrow().contains(&refused), "{:?}", log.borrow());

    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(2),
        Plant::default(),
        &[fill(1, 2, 0), get(1, 0)],
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    let seen = replied(&replies);
    assert_eq!(
        seen[0],
        Replied::Refused,
        "version 2 stays covered: {seen:?}"
    );
    assert_eq!(hit(&seen[1]), Some(&bytes(1, 3, 0)[..]), "{seen:?}");
}

#[test]
fn a_hit_s_stamp_is_the_cell_clock_read_while_the_get_was_served() {
    const SHIFT_US: u64 = 1 << 40;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let shifted = || clock_us().map(|now| now + SHIFT_US);
    let run = Run {
        clock_us: &shifted,
        ..Run::of(1)
    };
    let before = shifted().unwrap();
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        Plant::default(),
        &[fill(21, 1, 0), get(21, 0)],
    );
    let after = shifted().unwrap();
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    let Replied::Hit {
        at_us: Some(at_us), ..
    } = told[1]
    else {
        panic!("a timed hit: {told:?}");
    };
    assert!(
        (before..=after).contains(&at_us),
        "{before} {at_us} {after}"
    );
}

#[test]
fn one_fill_and_one_get_of_the_largest_class_complete() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let class = largest_class();
    let requests = [fill(2, 1, class), get(2, class)];
    let run = Run {
        timed: false,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        Plant::default(),
        &requests,
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let seen = replied(&replies);
    assert_eq!(seen[0], Replied::Acked, "{seen:?}");
    assert_eq!(stamped(&seen[1], false).map(<[u8]>::len), Some(largest()));
    assert_eq!(stamped(&seen[1], false), Some(&bytes(2, 1, class)[..]));
}

fn judged_error(replied: &Replied) -> bool {
    matches!(replied, Replied::Hit { version: 0, bytes, judged_error: true, .. } if bytes.is_empty())
}

#[test]
fn a_get_naming_a_smaller_class_reads_a_judged_error_for_the_whole_object_of_a_larger_class() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let class = largest_class();
    let smaller = usize::from(class == 0);
    let requests = [fill(15, 1, class), get(15, smaller), get(15, class)];
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        Plant::default(),
        &requests,
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    assert_eq!(told[0], Replied::Acked, "{told:?}");
    assert!(judged_error(&told[1]), "{told:?}");
    assert_eq!(hit(&told[2]), Some(&bytes(15, 1, class)[..]), "{told:?}");
}

#[test]
fn a_hit_whose_manifest_splits_the_class_s_bytes_otherwise_reads_a_judged_error() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let pair = |metadata, body| Class { metadata, body };
    let split = Shape {
        classes: vec![pair(64, 4096), pair(65, 4095)],
        ..shape()
    };
    let run = Run {
        shape: split.clone(),
        pattern: Pattern {
            fills: 1,
            invalidations: 0,
        },
        ..Run::of(1)
    };
    let requests = [fill(4, 1, 0), get(4, 1), get(4, 0)];
    let served_by = (&mut rig, &mut doubled, &setup);
    let (tenured, replies) = served(served_by, run, Plant::default(), &requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    assert_eq!(told[0], Replied::Acked, "{told:?}");
    let same = content(SEED, 4, 1, split.classes[1].staged());
    assert_eq!(same, content(SEED, 4, 1, split.classes[0].staged()));
    assert!(judged_error(&told[1]), "{told:?}");
    assert_eq!(hit(&told[2]), Some(&same[..]), "{told:?}");
}

#[test]
fn a_fill_sent_as_a_warm_tenure_opens_is_acknowledged_and_hits() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        Plant::default(),
        &[fill(28, 1, 0)],
    );
    assert_eq!(replied(&replies), [Replied::Acked]);
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(2),
        Plant::default(),
        &[fill(29, 1, 0), get(29, 0), get(28, 0)],
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    let told = replied(&replies);
    assert_eq!(told[0], Replied::Acked, "{told:?}");
    assert_eq!(hit(&told[1]), Some(&bytes(29, 1, 0)[..]), "{told:?}");
    assert_eq!(hit(&told[2]), Some(&bytes(28, 1, 0)[..]), "{told:?}");
}

#[test]
fn a_reopen_whose_classes_need_another_slot_pool_is_refused_ahead_of_the_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        Plant::default(),
        &[fill(30, 1, largest_class())],
    );
    assert_eq!(replied(&replies), [Replied::Acked]);
    let small = Shape {
        classes: vec![shape().classes[0]],
        ..shape()
    };
    assert_ne!(
        super::sizing::object_slots(&widened(&small)),
        super::sizing::object_slots(&widened(&shape()))
    );
    let run = Run {
        shape: small,
        pattern: Pattern {
            fills: 6,
            invalidations: 0,
        },
        ..Run::of(2)
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "sizing-carried"),
        "{tenured:?}"
    );
}

#[test]
fn a_shape_of_one_operation_with_no_record_acknowledges_a_fill_and_hits_it() {
    let single = Shape {
        concurrency: 1,
        ..shape()
    };
    let setup = owner_setup();
    let arena = single.arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let run = Run {
        shape: single,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        Plant::default(),
        &[fill(24, 1, 0), get(24, 0)],
    );
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{tenured:?}"
    );
    let told = replied(&replies);
    assert_eq!(told[0], Replied::Acked, "{told:?}");
    assert_eq!(hit(&told[1]), Some(&bytes(24, 1, 0)[..]), "{told:?}");
}

#[test]
fn a_request_whose_class_names_no_class_of_the_shape_reads_error_and_sends_nothing() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let outside = shape().classes.len();
    let requests = [
        fill(13, 1, 0),
        asked(Op::Invalidate, 13, 1, outside),
        get(13, 0),
        fill(14, 1, outside),
        get(14, outside),
        get(14, 0),
        fill(14, 1, 0),
        get(14, 0),
    ];
    let (plant, log) = logged(Plant::default());
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        plant,
        &requests,
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    assert_eq!(
        [&told[0], &told[1], &told[3], &told[4], &told[5], &told[6]],
        [
            &Replied::Acked,
            &Replied::Error,
            &Replied::Error,
            &Replied::Error,
            &Replied::Miss,
            &Replied::Acked
        ],
        "{told:?}"
    );
    assert_eq!(hit(&told[2]), Some(&bytes(13, 1, 0)[..]), "{told:?}");
    assert_eq!(hit(&told[7]), Some(&bytes(14, 1, 0)[..]), "{told:?}");
    let sent = |seen: &&Seen| !matches!(seen, Seen::Uploaded(_) | Seen::Fetched(..));
    let others: Vec<_> = seen(&log).iter().filter(sent).copied().collect();
    assert_eq!(others, [], "the refused requests reached the client");
    let ends = seen(&log).len();
    assert_eq!(
        ends,
        5,
        "two fills and three gets reached the client: {:?}",
        log.borrow()
    );
}

#[test]
fn a_get_two_minutes_of_the_storage_clock_behind_its_fill_hits() {
    const STEP_NS: u64 = 120_000_000_000;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let ahead_ns = Arc::new(AtomicU64::new(0));
    let stepped = Arc::clone(&ahead_ns);
    let link: Link = Box::new(move |(_, ended), _| {
        if ended == Some(Outcome::Acked) {
            stepped.store(STEP_NS, Ordering::Release);
        }
    });
    let ticks = || boot_ticks().map(|ticks| ticks + ahead_ns.load(Ordering::Acquire));
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    let requests = [
        fill(12, 1, 0),
        fill(20, 1, 0),
        invalidate(20, 1),
        get(12, 0),
    ];
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    assert_eq!(ahead_ns.load(Ordering::Acquire), STEP_NS, "{tenured:?}");
    let seen = replied(&replies);
    assert!(
        seen[..3].iter().all(|told| *told == Replied::Acked),
        "{seen:?}"
    );
    assert_eq!(hit(&seen[3]), Some(&bytes(12, 1, 0)[..]), "{seen:?}");

    let warm = Run {
        ticks_ns: &ticks,
        ..Run::of(2)
    };
    let gets = [get(12, 0), get(20, 0)];
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        warm,
        Plant::default(),
        &gets,
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    let seen = replied(&replies);
    assert_eq!(hit(&seen[0]), Some(&bytes(12, 1, 0)[..]), "{seen:?}");
    assert_eq!(seen[1], Replied::Miss, "{seen:?}");
}

#[test]
fn the_pattern_is_acknowledged_and_a_warm_tenure_serves_its_last_fills_and_misses_its_invalidations()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = Acts::new(SEED, shape().keys, shape().classes.clone(), &[3, 1]).unwrap();
    let counted = |op| acts.steps().filter(|act| act.op == op).count() as u64;
    let pattern = Pattern {
        fills: counted(Op::Fill),
        invalidations: counted(Op::Invalidate),
    };
    let requests: Vec<_> = (acts.steps())
        .map(|act| asked(act.op, act.key, act.version, acts.class(act.key)))
        .collect();
    let fates: Vec<_> = (0..acts.keys).map(|key| acts.fate(key)).collect();
    assert!(fates.contains(&Fate::Twice) && fates.contains(&Fate::Invalidated));
    let first = Run {
        pattern,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        first,
        Plant::default(),
        &requests,
    );
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean)
    );
    let seen = replied(&replies);
    assert!(
        seen.iter().all(|replied| *replied == Replied::Acked),
        "{seen:?}"
    );
    let shard = shard_record(&setup);
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    for page in 0..shard.pages.get() {
        let read = client.read::<CoveragePage>(Key::Page(shard.shard, page));
        assert!(!read.unwrap().value().saturated, "page {page}");
    }

    let gets: Vec<_> = (0..acts.keys)
        .map(|key| get(key, acts.class(key)))
        .collect();
    let second = Run {
        pattern,
        ..Run::of(2)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        second,
        Plant::default(),
        &gets,
    );
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Warm, &Stopped::Clean)
    );
    for (key, replied) in (0..acts.keys).zip(replied(&replies)) {
        match acts.fate(key) {
            Fate::Invalidated => assert_eq!(replied, Replied::Miss, "key {key}"),
            Fate::Once | Fate::Twice => {
                let held = acts.content(key, acts.issued(key));
                assert_eq!(hit(&replied), Some(&held[..]), "key {key}");
            }
        }
    }
}

#[test]
fn a_refill_of_every_resident_key_evicts_none_and_a_warm_tenure_hits_each_refill() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let keys = shape().keys;
    let class = |key: u64| usize::from(key.is_multiple_of(4));
    let requests: Vec<_> = (1..=2)
        .flat_map(|version| (0..keys).map(move |key| fill(key, version, class(key))))
        .collect();
    let fills = requests.len() as u64;
    let pattern = Pattern {
        fills,
        invalidations: 0,
    };
    let first = Run {
        pattern,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        first,
        Plant::default(),
        &requests,
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    assert!(told.iter().all(|told| *told == Replied::Acked), "{told:?}");

    let gets: Vec<_> = (0..keys).map(|key| get(key, class(key))).collect();
    let second = Run {
        pattern,
        ..Run::of(2)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        second,
        Plant::default(),
        &gets,
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    for (key, told) in (0..keys).zip(replied(&replies)) {
        assert_eq!(
            hit(&told),
            Some(&bytes(key, 2, class(key))[..]),
            "key {key}"
        );
    }
}

#[test]
fn a_refill_behind_a_cut_get_of_the_same_key_evicts_no_other_key() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let keys = shape().keys;
    let class = |key: u64| usize::from(key.is_multiple_of(4));
    let mut requests: Vec<_> = (0..keys).map(|key| fill(key, 1, class(key))).collect();
    for key in (0..keys).step_by(4) {
        requests.extend([get(key, class(key)), fill(key, 2, class(key))]);
    }
    let refills = keys.div_ceil(4);
    let pattern = Pattern {
        fills: keys + refills,
        invalidations: 0,
    };
    // Each act has a wait of 500 ms, and a pause of the owner's thread takes none of it under this clock.
    let ticks = paced();
    let first = Run {
        pattern,
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (plant, log) = logged(lossy(Op::Get, 3));
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), first, plant, &requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    let owed = |asked: &Request| match asked.op {
        Op::Fill => Replied::Acked,
        _ => Replied::Error,
    };
    let expected: Vec<_> = requests.iter().map(owed).collect();
    assert_eq!(told, expected, "each fill acked and each cut get an error");
    let short = |seen: &Seen| matches!(seen, Seen::Fetched(fetched, taken) if *fetched != Fetched::Complete && *taken > 0);
    assert!(seen(&log).iter().any(short), "{:?}", log.borrow());

    let gets: Vec<_> = (0..keys).map(|key| get(key, class(key))).collect();
    let second = Run {
        pattern,
        ..Run::of(2)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        second,
        Plant::default(),
        &gets,
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    for (key, told) in (0..keys).zip(replied(&replies)) {
        let version = if key.is_multiple_of(4) { 2 } else { 1 };
        assert_eq!(
            hit(&told),
            Some(&bytes(key, version, class(key))[..]),
            "key {key}"
        );
    }
}

fn holding_delta_writes(
    rig: &mut Sim<'_>,
    region: std::ops::Range<u64>,
    holding: Rc<Cell<bool>>,
) -> Rc<RefCell<Vec<CommandToken>>> {
    let held = Rc::new(RefCell::new(Vec::new()));
    let kept = Rc::clone(&held);
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    rig.watch = Some(Box::new(move |control| {
        *watched.borrow_mut() = control.cloned();
    }));
    let servicing = move || {
        let attached = attached.borrow();
        let Some(control) = attached.as_ref() else {
            return;
        };
        let mut kept = kept.borrow_mut();
        if !holding.get() {
            kept.drain(..).for_each(|token| control.release(token));
            return;
        }
        let stage = Stage::Execute;
        for (token, candidate) in control
            .ready(stage)
            .into_iter()
            .zip(control.candidates(stage))
        {
            let bytes = candidate.0;
            let start = u64::from_be_bytes([0, 0, 0, 0, 0, bytes[13], bytes[14], bytes[15]]);
            if bytes[10] == 1 && region.contains(&start) {
                control.hold(token);
                kept.push(token);
            }
        }
    };
    super::owner::SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
    held
}

type AtRefill = Rc<Cell<Option<(Option<DomainReport>, usize)>>>;

fn holding_removals_until(
    rig: &mut Sim<'_>,
    layout: &Layout,
    refill: Request,
) -> (Plant, AtRefill, Rc<RefCell<Vec<CommandToken>>>) {
    let first = 9 + u64::from(layout.slots) * u64::from(layout.slot_units);
    let holding = Rc::new(Cell::new(false));
    let held = holding_delta_writes(rig, first..layout.units, Rc::clone(&holding));
    let (refilling, at_refill) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (asking, counted, seen_held) = (
        Rc::clone(&refilling),
        Rc::clone(&at_refill),
        Rc::clone(&held),
    );
    super::owner::DOMAIN.with(|domain| {
        *domain.borrow_mut() = Some(Box::new(move |report| {
            if asking.get() && counted.get().is_none() {
                counted.set(Some((report, seen_held.borrow().len())));
            }
        }));
    });
    let link: Link = Box::new(move |(request, ended), _| {
        let Some(asked) = request else {
            return;
        };
        match (asked.op, ended) {
            (Op::Invalidate, None) => holding.set(true),
            (Op::Fill, None) if asked == refill => refilling.set(true),
            (Op::Fill, Some(_)) if asked == refill => holding.set(false),
            _ => {}
        }
    });
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    (plant, at_refill, held)
}

fn unhooked() {
    super::owner::DOMAIN.with(|domain| domain.borrow_mut().take());
    super::owner::SERVICING.with(|hook| hook.borrow_mut().take());
}

#[test]
fn a_refill_behind_invalidations_whose_removals_stay_unwritten_is_acknowledged_and_hits_warm() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let class = largest_class();
    let mut requests: Vec<_> = (0..4).map(|key| fill(key, 1, class)).collect();
    requests.extend((0..3).map(|key| invalidate(key, 1)));
    let refill = fill(0, 2, class);
    requests.push(refill);
    let pattern = Pattern {
        fills: 5,
        invalidations: 3,
    };
    let layout = super::sizing::sized(&widened(&shape()), pattern, &super::owner::BOUNDS)
        .unwrap()
        .layout;
    let (plant, at_refill, held) = holding_removals_until(&mut rig, &layout, refill);
    let run = Run {
        pattern,
        ..Run::of(1)
    };
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    unhooked();
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let told = replied(&replies);
    assert!(told.iter().all(|told| *told == Replied::Acked), "{told:?}");
    let Some((Some(domain), writes)) = at_refill.get() else {
        panic!(
            "no domain report as the refill started: {:?}",
            at_refill.get()
        );
    };
    let charge = (largest() / crate::storage::IO_UNIT) as u64 + 2;
    assert!(
        writes > 0,
        "a REMOVE block stayed unwritten as the refill started"
    );
    assert!(domain.retired_units > 2 * charge, "{domain:?}");
    assert!(domain.retired_units < domain.retired_limit, "{domain:?}");
    assert!(domain.free_slots > domain.min_free_slots, "{domain:?}");
    assert!(domain.claimable_units >= charge, "{domain:?}");
    assert!(held.borrow().is_empty(), "the hold ended with the refill");

    let gets: Vec<_> = (0..4).map(|key| get(key, class)).collect();
    let second = Run {
        pattern,
        ..Run::of(2)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        second,
        Plant::default(),
        &gets,
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    let told = replied(&replies);
    assert_eq!(hit(&told[0]), Some(&bytes(0, 2, class)[..]), "{told:?}");
    assert_eq!(told[1..3], [Replied::Miss, Replied::Miss], "{told:?}");
    assert_eq!(hit(&told[3]), Some(&bytes(3, 1, class)[..]), "{told:?}");
}

#[test]
fn a_warm_tenure_under_other_class_pairs_retires_restored_objects_and_judges_an_oversized_get() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (half, small) = (16_000, 64);
    let pair = |metadata, body| Class { metadata, body };
    let whole = Shape {
        classes: vec![pair(half, half)],
        ..shape()
    };
    let split = Shape {
        classes: vec![pair(half, small), pair(small, half)],
        ..shape()
    };
    let filled = Pattern {
        fills: 3,
        invalidations: 0,
    };
    let first = Run {
        shape: whole.clone(),
        pattern: filled,
        ..Run::of(1)
    };
    let fills: Vec<_> = (0..3).map(|key| fill(key, 1, 0)).collect();
    let served_by = (&mut rig, &mut doubled, &setup);
    let (tenured, replies) = served(served_by, first, Plant::default(), &fills);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(replied(&replies), vec![Replied::Acked; 3]);

    let pattern = Pattern {
        fills: 1,
        invalidations: 2,
    };
    let bounds = &super::owner::BOUNDS;
    let recorded = super::sizing::sized(&widened(&whole), filled, bounds)
        .unwrap()
        .layout;
    let needed = super::sizing::sized(&widened(&split), pattern, bounds)
        .unwrap()
        .layout;
    assert_eq!(super::sizing::carried(&recorded, &needed), Ok(()));
    let refill = fill(3, 1, 0);
    let (plant, at_refill, held) = holding_removals_until(&mut rig, &recorded, refill);
    let (plant, log) = logged(plant);
    let requests = [
        invalidate(0, 1),
        invalidate(1, 1),
        refill,
        get(2, 0),
        get(3, 0),
    ];
    let second = Run {
        shape: split.clone(),
        pattern,
        ..Run::of(2)
    };
    let served_by = (&mut rig, &mut doubled, &setup);
    let (tenured, replies) = served(served_by, second, plant, &requests);
    unhooked();
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.installed),
        (Opened::Warm, &Stopped::Clean, 3),
        "{tenured:?}"
    );
    let (told, seen) = (replied(&replies), seen(&log));
    assert_eq!(told[..3], vec![Replied::Acked; 3], "{seen:?}");
    let Some((Some(domain), writes)) = at_refill.get() else {
        panic!(
            "no domain report as the refill started: {:?}",
            at_refill.get()
        );
    };
    assert!(
        writes > 0,
        "a REMOVE block stayed unwritten as the refill started"
    );
    let class_units = (split.largest().unwrap() / crate::storage::IO_UNIT) as u64 + 2;
    let restored = (2 * half).div_ceil(crate::storage::IO_UNIT) as u64;
    assert!(restored > class_units, "{restored} {class_units}");
    assert!(domain.retired_units >= 2 * restored, "{domain:?}");
    assert!(domain.retired_units < domain.retired_limit, "{domain:?}");
    assert!(domain.free_slots > domain.min_free_slots, "{domain:?}");
    assert!(domain.claimable_units >= class_units, "{domain:?}");
    assert!(held.borrow().is_empty(), "the hold ended with the refill");

    let over = Seen::Fetched(Fetched::Complete, 2 * half);
    assert!(seen.contains(&over), "{seen:?}");
    let judged = matches!(
        &told[3],
        Replied::Hit { version: 0, bytes, judged_error: true, .. } if bytes.is_empty()
    );
    assert!(judged, "{told:?}");
    let fresh = content(SEED, 3, 1, split.classes[0].staged());
    assert_eq!(hit(&told[4]), Some(&fresh[..]), "{told:?}");
}

fn raising(
    flags: Vec<Arc<AtomicBool>>,
    at: impl Fn(Request, Option<Outcome>) -> bool + 'static,
) -> Link {
    Box::new(move |turned, _| {
        if let (Some(asked), ended) = turned
            && at(asked, ended)
        {
            flags
                .iter()
                .for_each(|flag| flag.store(true, Ordering::Release));
        }
    })
}

#[test]
fn a_stop_raised_with_no_finished_drain_reads_unfinished() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let stop = Arc::new(AtomicBool::new(false));
    let acked = |asked: Request, ended| asked.key == 18 && ended == Some(Outcome::Acked);
    let plant = Plant {
        link: Some(raising(vec![Arc::clone(&stop)], acked)),
        ..Plant::default()
    };
    let run = Run {
        stop: Some(&stop),
        ..Run::of(1)
    };
    let (tenured, _) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(18, 1, 0), get(18, 0)],
    );
    let undrained = Stopped::Unfinished("the serving loop ended with no drain".to_owned());
    assert_eq!(tenured.stopped, undrained, "{tenured:?}");

    let (stop, requested) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (stopping, asking) = (Arc::clone(&stop), Arc::clone(&requested));
    let mut flying = 0_u32;
    let link: Link = Box::new(move |(request, ended), _| {
        if ended.is_none() && request.is_some_and(|request| request.key == 19) {
            flying += 1;
            asking.store(true, Ordering::Release);
            stopping.store(flying > 2, Ordering::Release);
        }
    });
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    let run = Run {
        stop: Some(&stop),
        requested: Some(&requested),
        ..Run::of(2)
    };
    let (tenured, _) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(19, 1, largest_class())],
    );
    let Stopped::Unfinished(cut) = &tenured.stopped else {
        panic!("a stop raised while the drain waited: {tenured:?}");
    };
    assert!(
        cut.starts_with("the serving loop ended ahead of the drain"),
        "{cut}"
    );
}

#[test]
fn a_stop_request_with_a_fill_in_flight_ends_the_fill_ahead_of_a_clean_stop() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requested = Arc::new(AtomicBool::new(false));
    let at = |asked: Request, ended: Option<Outcome>| asked.op == Op::Fill && ended.is_none();
    let (plant, log) = logged(Plant {
        link: Some(raising(vec![Arc::clone(&requested)], at)),
        ..Plant::default()
    });
    let first = Run {
        requested: Some(&requested),
        ..Run::of(1)
    };
    let class = largest_class();
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        first,
        plant,
        &[fill(3, 1, class)],
    );
    assert_eq!(
        (tenured.open, &tenured.stopped, &tenured.ended),
        (Opened::Cold, &Stopped::Clean, &None)
    );
    assert!(
        replies[0].is_err(),
        "the drain closed the channel: {replies:?}"
    );
    let seen = seen(&log);
    assert!(
        seen.contains(&Seen::Uploaded(UploadOutcome::Published)),
        "{seen:?}"
    );

    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(2),
        Plant::default(),
        &[get(3, class)],
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    assert_eq!(hit(&replied(&replies)[0]), Some(&bytes(3, 1, class)[..]));
}

#[test]
fn a_stop_requested_ahead_of_the_first_listening_turn_takes_no_request() {
    use std::io::{Read, Write};
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (requested, sent, queued) = (
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
    );
    let socket = setup.state.join(super::super::cell::channel::SOCKET);
    let line = super::super::cell::channel::request_line(1, RUN, CYCLE, fill(17, 1, 0));
    let opened = |_: &Setup| {
        let started = std::time::Instant::now();
        while !sent.load(Ordering::Acquire) && started.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        queued.store(sent.load(Ordering::Acquire), Ordering::Release);
        requested.store(true, Ordering::Release);
    };
    let first = Run {
        requested: Some(&requested),
        opened: &opened,
        stops_at_open: false,
        ..Run::of(1)
    };
    let (tenured, answer) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let started = std::time::Instant::now();
            let mut stream = loop {
                match std::os::unix::net::UnixStream::connect(&socket) {
                    Ok(stream) => break stream,
                    Err(_) if started.elapsed() < SPAN => {
                        std::thread::sleep(Duration::from_millis(1))
                    }
                    Err(error) => panic!("the owner's socket: {error:?}"),
                }
            };
            stream.write_all(line.as_bytes()).unwrap();
            sent.store(true, Ordering::Release);
            let mut answer = Vec::new();
            let _ = stream.read_to_end(&mut answer);
            answer
        });
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, first);
        (tenured, client.join().unwrap())
    });
    assert!(
        queued.load(Ordering::Acquire),
        "the fill was written ahead of the stop request"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(answer, b"", "the owner answered the fill");

    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(2),
        Plant::default(),
        &[get(17, 0)],
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    assert_eq!(replied(&replies), [Replied::Miss], "the fill started");
}

#[test]
fn the_open_record_waits_for_the_operations_session_and_route() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let opened = setup.state.join("cell-open.1");
    let early = Rc::new(Cell::new(false));
    let downed = Rc::new(Cell::new(0_u32));
    let (seen_early, seen_down) = (Rc::clone(&early), Rc::clone(&downed));
    let mut started = None;
    let link: Link = Box::new(move |_, net| {
        let start = *started.get_or_insert_with(std::time::Instant::now);
        let down = start.elapsed() < Duration::from_millis(300);
        for side in [0, 1] {
            net.set_faults(side, faults(if down { 100 } else { 0 }));
        }
        if down {
            seen_down.set(seen_down.get() + 1);
            seen_early.set(seen_early.get() || opened.exists());
        }
    });
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        plant,
        &[fill(22, 1, 0), get(22, 0)],
    );
    assert!(downed.get() > 1, "the link stayed down for some turns");
    assert!(
        !early.get(),
        "the open record stood while the link was down"
    );
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean)
    );
    let told = replied(&replies);
    assert_eq!(told[0], Replied::Acked, "{told:?}");
    assert_eq!(hit(&told[1]), Some(&bytes(22, 1, 0)[..]), "{told:?}");
}

#[test]
fn a_failed_link_ends_the_tenure_through_the_operations() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let link: Link = Box::new(move |(request, ended), net| {
        if ended.is_none() && request.is_some() {
            let failing = Faults {
                error: 100,
                ..Faults::default()
            };
            net.set_faults(0, failing);
        }
    });
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    let (tenured, _) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        plant,
        &[fill(23, 1, 0)],
    );
    let ended = tenured.ended.as_deref().unwrap_or_default();
    assert!(ended.contains("operations the link failed"), "{tenured:?}");
    assert_eq!((rig.stops, rig.contained), (1, 0), "{tenured:?}");
    assert!(
        matches!(tenured.stopped, Stopped::Unfinished(_)),
        "{tenured:?}"
    );
}

fn blocking(mut blocked: impl FnMut(Option<Request>, Option<Outcome>) -> bool + 'static) -> Link {
    Box::new(move |(request, ended), net| {
        let would_block = if blocked(request, ended) { 100 } else { 0 };
        let faults = Faults {
            would_block,
            ..Faults::default()
        };
        net.set_faults(1, faults);
    })
}

const BACKSTOP_WAIT_US: u64 = 30_000;
const PAST_THE_BACKSTOP_US: u64 = 2_000_000;
const INSIDE_THE_BACKSTOP_US: u64 = ops::BACKSTOP_US / 2;

fn of_kind(bytes: &[u8], kind: Kind) -> bool {
    bytes.get(KIND_AT) == Some(&(kind as u8))
}

/// The returned link runs `link` and then sets `noted` once a frame of `kind` is queued toward the owner.
fn noting(kind: Kind, noted: Rc<Cell<bool>>, mut link: Link) -> Link {
    Box::new(move |turned, net| {
        link(turned, net);
        net.retain(1, |bytes| {
            noted.set(noted.get() || of_kind(bytes, kind));
            true
        });
    })
}

/// The last value says whether the client sent a PUT CANCEL toward the owner.
fn a_fill_behind_blocked_sends(deadline_past_us: u64) -> (Tenured, Vec<Replied>, Vec<Seen>, bool) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let filling = |request: Option<Request>, ended: Option<Outcome>| {
        ended.is_none() && request.is_some_and(|request| request.op == Op::Fill)
    };
    let cancelled = Rc::new(Cell::new(false));
    let link = noting(Kind::PutCancel, Rc::clone(&cancelled), blocking(filling));
    let (plant, log) = logged(Plant {
        wait_us: Some(BACKSTOP_WAIT_US),
        deadline_past_us,
        link: Some(link),
        ..Plant::default()
    });
    let ticks = paced();
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(24, 1, 0), get(24, 0)],
    );
    (tenured, replied(&replies), seen(&log), cancelled.get())
}

#[test]
fn a_fill_the_client_still_holds_one_backstop_past_its_wait_ends_there_with_error() {
    let (tenured, told, seen, cancelled) = a_fill_behind_blocked_sends(PAST_THE_BACKSTOP_US);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(told, [Replied::Error, Replied::Miss], "{seen:?}");
    let missed = Seen::Fetched(Fetched::Missing, 0);
    assert_eq!(seen, [Seen::Cancelled(Op::Fill), missed], "{tenured:?}");
    assert!(cancelled, "the client sent the fill's PUT CANCEL");
}

#[test]
fn a_fill_the_client_decides_inside_the_backstop_reads_the_client_s_end() {
    let (tenured, told, seen, cancelled) = a_fill_behind_blocked_sends(INSIDE_THE_BACKSTOP_US);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(told, [Replied::Error, Replied::Miss], "{seen:?}");
    let (unknown, missed) = (
        Seen::Uploaded(UploadOutcome::Unknown),
        Seen::Fetched(Fetched::Missing, 0),
    );
    assert_eq!(seen, [unknown, missed], "{tenured:?}");
    assert!(!cancelled, "a fill the client decided sends no PUT CANCEL");
}

fn a_get_behind_blocked_sends(deadline_past_us: u64) -> (Tenured, Vec<Replied>, Vec<Seen>) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (mut gets, mut flying) = (0_u32, false);
    let first_get = move |request: Option<Request>, ended: Option<Outcome>| {
        let getting = ended.is_none() && request.is_some_and(|request| request.op == Op::Get);
        gets += u32::from(getting && !flying);
        flying = getting;
        getting && gets == 1
    };
    let (plant, log) = logged(Plant {
        wait_us: Some(BACKSTOP_WAIT_US),
        deadline_past_us,
        link: Some(blocking(first_get)),
        ..Plant::default()
    });
    let ticks = paced();
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(25, 1, 0), get(25, 0), get(25, 0)],
    );
    (tenured, replied(&replies), seen(&log))
}

#[test]
fn a_get_the_client_still_holds_one_backstop_past_its_wait_ends_there_with_error() {
    let (tenured, told, seen) = a_get_behind_blocked_sends(PAST_THE_BACKSTOP_US);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(told[..2], [Replied::Acked, Replied::Error], "{seen:?}");
    assert_eq!(hit(&told[2]), Some(&bytes(25, 1, 0)[..]), "{told:?}");
    let published = Seen::Uploaded(UploadOutcome::Published);
    assert_eq!(
        seen.get(..2),
        Some(&[published, Seen::Cancelled(Op::Get)][..]),
        "{seen:?}"
    );
}

#[test]
fn a_get_the_client_decides_inside_the_backstop_reads_the_client_s_end() {
    let (tenured, told, seen) = a_get_behind_blocked_sends(INSIDE_THE_BACKSTOP_US);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(told[..2], [Replied::Acked, Replied::Error], "{seen:?}");
    assert_eq!(hit(&told[2]), Some(&bytes(25, 1, 0)[..]), "{told:?}");
    let published = Seen::Uploaded(UploadOutcome::Published);
    assert_eq!(seen.first(), Some(&published), "{seen:?}");
    assert!(
        matches!(seen.get(1), Some(Seen::Fetched(Fetched::Failed(_), 0))),
        "{seen:?}"
    );
}

#[test]
fn a_fill_cancelled_at_its_backstop_stays_in_flight_until_the_client_decides_it() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requested = Arc::new(AtomicBool::new(false));
    let asking = Arc::clone(&requested);
    let cancelled = Rc::new(Cell::new(false));
    let (noted, mut filled) = (Rc::clone(&cancelled), false);
    let link: Link = Box::new(move |(request, ended), net| {
        filled |= request.is_some_and(|request| request.op == Op::Fill);
        if filled && ended.is_some() {
            asking.store(true, Ordering::Release);
        }
        net.retain(1, |bytes| {
            let cancel = of_kind(bytes, Kind::PutCancel);
            noted.set(noted.get() || cancel);
            !cancel
        });
        let blocked = filled && (ended.is_none() || noted.get());
        let faults = Faults {
            would_block: if blocked { 100 } else { 0 },
            ..Faults::default()
        };
        net.set_faults(1, faults);
    });
    let (plant, log) = logged(Plant {
        wait_us: Some(BACKSTOP_WAIT_US),
        deadline_past_us: PAST_THE_BACKSTOP_US,
        link: Some(link),
        ..Plant::default()
    });
    let ticks = paced();
    let run = Run {
        requested: Some(&requested),
        limit_s: 1,
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, _) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(26, 1, 0)],
    );
    assert_eq!(seen(&log), [Seen::Cancelled(Op::Fill)], "{tenured:?}");
    assert!(
        cancelled.get(),
        "the link dropped the fill's PUT CANCEL: {tenured:?}"
    );
    assert_eq!((rig.stops, rig.contained), (1, 0), "{tenured:?}");
    let Stopped::Unfinished(cut) = &tenured.stopped else {
        panic!("the cancelled upload stayed undecided past the drain's window: {tenured:?}");
    };
    assert!(cut.starts_with("an operation stayed in flight"), "{cut}");
}

fn jumping(jump: Rc<Cell<u64>>, shown: Rc<Cell<u64>>) -> impl Fn() -> Option<u64> {
    let paced = paced();
    let jumped = Cell::new(0_u64);
    move || {
        jumped.set(jumped.get() + jump.take());
        let read = paced()? + jumped.get();
        shown.set(read);
        Some(read)
    }
}

/// The link intercepts the owner's reply for `op` and schedules a forward clock jump before requeuing the reply.
/// The jump targets `early_us` before the operation's bound: the backstop for a fill or a get, the wait for an
/// invalidation. The returned flag is true when the link intercepted the reply before that target.
fn a_reply_landing_at(op: Op, early_us: u64) -> (Vec<Replied>, Vec<Seen>, bool) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (jump, shown) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let ticks = jumping(Rc::clone(&jump), Rc::clone(&shown));
    let (kind, bound_us) = match op {
        Op::Fill => (Kind::PutResult, WAIT_US + ops::BACKSTOP_US),
        Op::Get => (Kind::Data, WAIT_US + ops::BACKSTOP_US),
        Op::Invalidate => (Kind::Invalidated, WAIT_US),
    };
    let landed = Rc::new(Cell::new(false));
    let (in_time, mut before_us, mut started_us) = (Rc::clone(&landed), 0, None);
    let (mut ruled, mut done) = (false, false);
    let link: Link = Box::new(move |(request, ended), net| {
        if !ruled {
            let replies = Selector::All(vec![Selector::Toward(0), Selector::Kind(kind)]);
            let waiting = vec![Rule::new(replies, Effect::Delay(1_000))];
            net.set_rules(Chain::new(waiting, &[], &MANIFEST).unwrap());
            ruled = true;
        }
        let now_us = shown.get() / 1_000;
        let flying = ended.is_none() && request.is_some_and(|request| request.op == op);
        let start_us = *started_us.get_or_insert(before_us);
        before_us = now_us;
        if !flying || done {
            started_us = started_us.filter(|_| flying);
            return;
        }
        let mut reply = None;
        net.retain(0, |bytes| match of_kind(bytes, kind) {
            true => {
                reply = Some(bytes.to_vec());
                false
            }
            false => true,
        });
        if let Some(reply) = reply {
            let target_us = (start_us + bound_us).saturating_sub(early_us);
            in_time.set(now_us < target_us);
            jump.set(target_us.saturating_sub(now_us) * 1_000);
            net.inject(0, &reply);
            done = true;
        }
    });
    let (plant, log) = logged(Plant {
        wait_us: Some(WAIT_US),
        deadline_past_us: PAST_THE_BACKSTOP_US,
        link: Some(link),
        ..Plant::default()
    });
    let requests = match op {
        Op::Fill => vec![fill(33, 1, 0)],
        Op::Get => vec![fill(33, 1, 0), get(33, 0)],
        Op::Invalidate => vec![fill(33, 1, 0), invalidate(33, 1)],
    };
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{op:?}: {tenured:?}");
    (replied(&replies), seen(&log), landed.get())
}

#[test]
fn a_reply_taken_on_the_first_poll_at_an_operation_s_bound_reads_error_and_one_ahead_of_it_counts()
{
    const AHEAD_US: u64 = 20_000;
    let published = Seen::Uploaded(UploadOutcome::Published);

    let (told, seen, in_time) = a_reply_landing_at(Op::Fill, AHEAD_US);
    assert!(in_time, "{seen:?}");
    assert_eq!(
        (&told[..], &seen[..]),
        (&[Replied::Acked][..], &[published][..])
    );
    let (told, seen, in_time) = a_reply_landing_at(Op::Fill, 0);
    assert!(in_time, "{seen:?}");
    let cancelled = [Seen::Cancelled(Op::Fill)];
    assert_eq!(
        (&told[..], &seen[..]),
        (&[Replied::Error][..], &cancelled[..])
    );

    let (told, seen, in_time) = a_reply_landing_at(Op::Get, AHEAD_US);
    assert!(in_time, "{seen:?}");
    assert_eq!(hit(&told[1]), Some(&bytes(33, 1, 0)[..]), "{seen:?}");
    let (told, seen, in_time) = a_reply_landing_at(Op::Get, 0);
    assert!(in_time, "{seen:?}");
    assert_eq!(told, [Replied::Acked, Replied::Error], "{seen:?}");
    assert_eq!(seen, [published, Seen::Cancelled(Op::Get)]);

    let late = Seen::Late(Op::Invalidate);
    let (told, seen, in_time) = a_reply_landing_at(Op::Invalidate, AHEAD_US);
    assert!(in_time, "{seen:?}");
    assert_eq!(told, [Replied::Acked, Replied::Acked], "{seen:?}");
    assert!(!seen.contains(&late), "{seen:?}");
    let (told, seen, in_time) = a_reply_landing_at(Op::Invalidate, 0);
    assert!(in_time, "{seen:?}");
    assert_eq!(told, [Replied::Acked, Replied::Error], "{seen:?}");
    assert_eq!(seen.get(..2), Some(&[published, late][..]), "{seen:?}");
    let unmatched = |seen: &&Seen| matches!(seen, Seen::Unmatched(_));
    assert_eq!(seen.iter().filter(unmatched).count(), 1, "{seen:?}");
}

fn holding_get_data(withheld: bool, held_at: Rc<Cell<usize>>, asking: Arc<AtomicBool>) -> Link {
    Box::new(move |(request, ended), net| {
        if ended.is_none() && request.is_some_and(|request| request.op == Op::Get) {
            match withheld {
                true => net.set_tx_release(TxRelease::Withheld),
                false => net.set_faults(
                    0,
                    Faults {
                        delay: 1_000,
                        ..Faults::default()
                    },
                ),
            }
            let held = if withheld {
                net.withheld()
            } else {
                net.nic_held()
            };
            if held_at.get() == 0 && held > 0 {
                held_at.set(held);
                asking.store(true, Ordering::Release);
            }
        }
    })
}

#[test]
fn a_drain_cut_with_get_data_held_on_the_link_stops_the_driver_once() {
    for withheld in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let requested = Arc::new(AtomicBool::new(false));
        let held_at_cut = Rc::new(Cell::new(0_usize));
        let link = holding_get_data(withheld, Rc::clone(&held_at_cut), Arc::clone(&requested));
        let plant = Plant {
            link: Some(link),
            ..Plant::default()
        };
        let run = Run {
            requested: Some(&requested),
            limit_s: 0,
            ..Run::of(1)
        };
        let class = largest_class();
        let requests = [fill(27, 1, class), get(27, class)];
        let (tenured, _) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
        assert!(
            held_at_cut.get() > 0,
            "{withheld}: GET data held at the cut"
        );
        assert_eq!(
            (rig.stops, rig.contained),
            (1, 0),
            "{withheld}: {tenured:?}"
        );
        let Stopped::Unfinished(cut) = &tenured.stopped else {
            panic!("{withheld}: the drain's window cut the get: {tenured:?}");
        };
        assert!(cut.starts_with("an operation stayed in flight"), "{cut}");
    }
}

#[test]
fn a_clock_that_panics_at_the_stop_s_first_reading_with_get_data_held_stops_the_driver_once() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (armed, requested) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
    let held_at_stop = Rc::new(Cell::new(0_usize));
    let link = holding_get_data(false, Rc::clone(&held_at_stop), Arc::clone(&armed));
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    let ticks = || {
        if armed.load(Ordering::Acquire) {
            requested.store(true, Ordering::Release);
        }
        boot_ticks()
    };
    let panicked = AtomicBool::new(false);
    let clock = || {
        if requested.load(Ordering::Acquire) {
            panicked.store(true, Ordering::Release);
            panic!("the cell clock fails at the stop's first reading");
        }
        clock_us()
    };
    let run = Run {
        requested: Some(&requested),
        ticks_ns: &ticks,
        clock_us: &clock,
        ..Run::of(1)
    };
    let class = largest_class();
    let requests = [fill(28, 1, class), get(28, class)];
    let (tenured, _) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    assert!(held_at_stop.get() > 0, "GET data held at the stop");
    assert!(
        panicked.load(Ordering::Acquire),
        "the stop read the cell clock: {tenured:?}"
    );
    assert_eq!(
        tenured.ended.as_deref(),
        Some("Exit::Rerun(Unwound)"),
        "{tenured:?}"
    );
    assert_eq!((rig.stops, rig.contained), (1, 0), "{tenured:?}");
    assert!(
        matches!(tenured.stopped, Stopped::Unfinished(_)),
        "{tenured:?}"
    );
}

#[test]
fn a_stop_request_read_at_a_turn_s_start_counts_its_drain_from_the_reading_behind_the_operations_poll()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requested = Arc::new(AtomicBool::new(false));
    let (armed, jump) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0_u64)));
    let (arming, jumping, asked) = (Rc::clone(&armed), Rc::clone(&jump), Arc::clone(&requested));
    let link: Link = Box::new(move |(request, ended), _| {
        if ended.is_none() && request.is_some_and(|request| request.op == Op::Fill) {
            arming.set(true);
        }
        if asked.load(Ordering::Acquire) && jumping.get() == 0 {
            jumping.set(60_000_000);
        }
    });
    let (plant, log) = logged(Plant {
        link: Some(link),
        ..Plant::default()
    });
    let ticks = || {
        if armed.get() {
            requested.store(true, Ordering::Release);
        }
        boot_ticks()
    };
    let clock = || clock_us().map(|us| us.saturating_add(jump.get()));
    let run = Run {
        requested: Some(&requested),
        ticks_ns: &ticks,
        clock_us: &clock,
        ..Run::of(1)
    };
    let (tenured, _) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(5, 1, largest_class())],
    );
    assert!(
        jump.get() > 0,
        "the clock moved during the latching turn's poll"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let seen = seen(&log);
    assert!(
        seen.contains(&Seen::Uploaded(UploadOutcome::Published)),
        "{seen:?}"
    );
}

#[test]
fn a_drain_window_that_ends_on_an_open_suffix_reads_unfinished_and_a_warm_tenure_serves_that_fill()
{
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requested = Arc::new(AtomicBool::new(false));
    let at = |asked: Request, ended| asked.key == 5 && ended == Some(Outcome::Acked);
    let plant = Plant {
        link: Some(raising(vec![Arc::clone(&requested)], at)),
        ..Plant::default()
    };
    let first = Run {
        requested: Some(&requested),
        limit_s: 0,
        ..Run::of(1)
    };
    let fills = [fill(4, 1, 0), fill(5, 1, 0)];
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), first, plant, &fills);
    assert_eq!(
        replied(&replies),
        [Replied::Acked, Replied::Acked],
        "{replies:?}"
    );
    assert_eq!(tenured.ended, None, "{tenured:?}");
    let Stopped::Unfinished(cut) = &tenured.stopped else {
        panic!("the drain's window ended first: {tenured:?}");
    };
    assert!(cut.starts_with("the suffix stayed open"), "{cut}");

    let gets = [get(4, 0), get(5, 0)];
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(2),
        Plant::default(),
        &gets,
    );
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    let seen = replied(&replies);
    assert_eq!(hit(&seen[0]), Some(&bytes(4, 1, 0)[..]));
    assert_eq!(
        hit(&seen[1]),
        Some(&bytes(5, 1, 0)[..]),
        "the teardown behind the unfinished drain writes the journal's open block: {seen:?}"
    );
}

#[test]
fn a_clean_drain_whose_close_ends_past_three_eighths_of_the_limit_reads_unfinished() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let stop = AtomicBool::new(false);
    let late = || {
        clock_us().map(|now| {
            now + if stop.load(Ordering::Acquire) {
                1 << 32
            } else {
                0
            }
        })
    };
    let run = Run {
        stop: Some(&stop),
        clock_us: &late,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        Plant::default(),
        &[fill(11, 1, 0)],
    );
    assert_eq!(replied(&replies), [Replied::Acked], "{tenured:?}");
    assert_eq!(tenured.ended, None, "{tenured:?}");
    let Stopped::Unfinished(cut) = &tenured.stopped else {
        panic!("the close ended past the checkpoint deadline: {tenured:?}");
    };
    assert!(cut.starts_with("the checkpoint's deadline passed"), "{cut}");
}

#[test]
fn a_clock_that_panics_at_the_close_reads_unfinished_behind_one_stop_of_the_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let stop = AtomicBool::new(false);
    let failing = || match stop.load(Ordering::Acquire) {
        true => panic!("the clock fails once the stop is raised"),
        false => clock_us(),
    };
    let run = Run {
        stop: Some(&stop),
        clock_us: &failing,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        Plant::default(),
        &[fill(16, 1, 0)],
    );
    assert_eq!(replied(&replies), [Replied::Acked], "{tenured:?}");
    assert_eq!((rig.stops, rig.contained), (1, 0), "{tenured:?}");
    let Stopped::Unfinished(cut) = &tenured.stopped else {
        panic!("the close's reading failed: {tenured:?}");
    };
    assert!(
        cut.starts_with("the clock is unreadable at the checkpoint"),
        "{cut}"
    );
}

#[test]
fn the_drain_window_is_a_quarter_of_the_limit_and_the_close_ends_inside_three_eighths() {
    let cut = |text: &str| Some(Err(text.to_owned()));
    let drain = Drain::from(Some(1_000), 4);
    assert_eq!(drain.step(Some(1_000_999), 1, true), None);
    assert_eq!(drain.step(Some(1_000_999), 0, false), None);
    assert_eq!(drain.step(Some(1_000_999), 0, true), Some(Ok(())));
    assert_eq!(
        drain.step(Some(1_001_000), 1, true),
        cut("an operation stayed in flight")
    );
    assert_eq!(
        drain.step(Some(1_001_000), 0, false),
        cut("the suffix stayed open")
    );
    let unknown = cut("the drain's deadline passed or is unknown");
    assert_eq!(drain.step(Some(1_001_000), 0, true), unknown);
    assert_eq!(drain.step(None, 0, true), unknown);
    assert_eq!(Drain::from(None, 4).step(Some(1), 0, true), unknown);
    assert_eq!(
        Drain::from(Some(0), u64::MAX).step(Some(1), 0, true),
        unknown
    );
    assert_eq!(drain.closed(Some(1_500_999)), Ok(()));
    assert_eq!(
        drain.closed(Some(1_501_000)),
        Err("the checkpoint's deadline passed".to_owned())
    );
    assert_eq!(
        drain.closed(None),
        Err("the clock is unreadable at the checkpoint".to_owned())
    );
    let past = Drain::from(Some(0), u64::MAX / 300_000);
    assert_eq!(past.step(Some(1), 0, true), Some(Ok(())));
    assert_eq!(
        past.closed(Some(1)),
        Err("the checkpoint's deadline is unknown".to_owned())
    );
}

fn seen(log: &Log) -> Vec<Seen> {
    log.borrow().clone()
}

#[test]
fn an_invalidated_of_another_interval_acknowledges_nothing_and_the_operation_ends_at_its_wait() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (jump, shown) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let ticks = jumping(jump, Rc::clone(&shown));
    let sends = Rc::new(RefCell::new((None::<u64>, Vec::<(u64, u64)>::new())));
    let (sent, mut before_us) = (Rc::clone(&sends), 0);
    let link: Link = Box::new(move |(request, ended), net| {
        if ended.is_none() && request.is_some_and(|request| request.op == Op::Invalidate) {
            let (started_us, made) = &mut *sent.borrow_mut();
            started_us.get_or_insert(before_us);
            net.retain(1, |bytes| {
                let number = (bytes.get(REQUEST_AT..REQUEST_AT + 8))
                    .and_then(|number| number.try_into().ok())
                    .map(u64::from_be_bytes);
                if let Some(number) = number.filter(|_| invalidates(bytes))
                    && made.iter().all(|(sent, _)| *sent != number)
                {
                    made.push((number, before_us));
                }
                true
            });
        }
        before_us = shown.get() / 1_000;
    });
    let (plant, log) = logged(Plant {
        wait_us: Some(WAIT_US),
        high_past: 1,
        link: Some(link),
        ..Plant::default()
    });
    let requests = [fill(6, 1, 0), invalidate(6, 1), get(6, 0)];
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(
        replied(&replies),
        [Replied::Acked, Replied::Error, Replied::Miss]
    );
    let wider = |seen: &Seen| matches!(seen, Seen::Unmatched(Invalidated { key, low: 1, high: 2, .. }) if *key == key_bytes(6));
    let seen = seen(&log);
    assert!(seen.iter().any(wider), "{seen:?}");
    assert!(seen.contains(&Seen::Late(Op::Invalidate)), "{seen:?}");
    let (started_us, made) = &*sends.borrow();
    let (resend_us, jitter_us, end_us) = (20_000, 2_000, started_us.unwrap() + WAIT_US);
    let most = (WAIT_US / resend_us + 1) as usize;
    assert!((2..=most).contains(&made.len()), "{made:?}");
    let first_us = made[0].1;
    let spaced = (made.iter().zip(0_u64..))
        .all(|(&(_, at_us), nth)| at_us + jitter_us >= first_us + nth * resend_us);
    assert!(spaced, "{made:?}");
    assert!(made.iter().all(|&(_, at_us)| at_us < end_us), "{made:?}");
    let answered = seen.iter().filter(|seen| wider(seen)).count();
    assert!(
        answered <= made.len(),
        "one answer a send at most: {seen:?}"
    );
}

/// The link holds the first INVALIDATE, passes each resend, and delivers the held frame while the next get is in
/// flight.
fn delivering_the_first_send_during_the_next_get(acted: Rc<Cell<bool>>) -> Plant {
    let mut held = None;
    let link: Link = Box::new(move |(request, ended), net| {
        let asking = |op| ended.is_none() && request.is_some_and(|request| request.op == op);
        if asking(Op::Invalidate) && held.is_none() && !acted.get() {
            held = first_invalidate(net);
        } else if asking(Op::Get)
            && let Some(first) = held.take()
        {
            net.inject(1, &first);
            acted.set(true);
        }
    });
    Plant {
        link: Some(link),
        ..Plant::default()
    }
}

#[test]
fn an_invalidated_that_arrives_with_no_invalidation_in_flight_is_taken_from_the_client_s_inbox() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acted = Rc::new(Cell::new(false));
    let (plant, log) = logged(delivering_the_first_send_during_the_next_get(Rc::clone(
        &acted,
    )));
    let mut requests = vec![fill(32, 1, 0), invalidate(32, 1)];
    requests.extend([get(32, 0); 4]);
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        plant,
        &requests,
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let seen = seen(&log);
    let told = replied(&replies);
    assert_eq!(told[..2], [Replied::Acked, Replied::Acked], "{seen:?}");
    assert!(
        told[2..].iter().all(|told| *told == Replied::Miss),
        "{told:?}"
    );
    assert!(acted.get(), "the plant delivered the held INVALIDATE");
    let late = |seen: &Seen| matches!(seen, Seen::Unmatched(Invalidated { key, low: 1, high: 1, .. }) if *key == key_bytes(32));
    assert!(seen.iter().any(late), "{seen:?}");
}

#[test]
fn a_drain_window_counted_once_from_the_request_cuts_an_invalidation_that_stays_in_flight() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requested = Arc::new(AtomicBool::new(false));
    let at = |asked: Request, ended: Option<Outcome>| asked.op == Op::Invalidate && ended.is_none();
    let plant = Plant {
        wait_us: Some(3_000_000),
        high_past: 1,
        link: Some(raising(vec![Arc::clone(&requested)], at)),
        ..Plant::default()
    };
    let run = Run {
        requested: Some(&requested),
        limit_s: 1,
        ..Run::of(1)
    };
    let requests = [fill(31, 1, 0), invalidate(31, 1)];
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    assert_eq!(replied(&replies[..1]), [Replied::Acked], "{tenured:?}");
    assert_eq!((rig.stops, rig.contained), (1, 0), "{tenured:?}");
    let Stopped::Unfinished(cut) = &tenured.stopped else {
        panic!("the window of a quarter second ended ahead of the three-second wait: {tenured:?}");
    };
    assert!(cut.starts_with("an operation stayed in flight"), "{cut}");
}

#[test]
fn a_get_keeps_its_in_order_fragments_within_the_largest_class() {
    let read = |taken: &ops::Taken| {
        (
            taken.bytes.clone(),
            taken.consumed,
            taken.ordered,
            taken.over,
        )
    };
    let mut whole = ops::Taken::new(4);
    whole.add(0, &[1, 2]);
    whole.add(2, &[3, 4]);
    assert_eq!(read(&whole), (vec![1, 2, 3, 4], 4, true, false));
    assert_eq!(ops::fetched(Fetched::Complete, whole.ordered), Outcome::Hit);
    whole.add(4, &[5]);
    assert_eq!(read(&whole), (vec![1, 2, 3, 4], 5, true, true));
    whole.add(5, &[]);
    assert_eq!(read(&whole), (vec![1, 2, 3, 4], 5, true, true));

    let mut gapped = ops::Taken::new(4);
    gapped.add(0, &[1]);
    gapped.add(2, &[3]);
    assert_eq!(read(&gapped), (vec![1], 1, false, false));
    gapped.add(1, &[2]);
    assert_eq!(read(&gapped), (vec![1, 2], 2, false, false));
    let ended = ops::fetched(Fetched::Complete, gapped.ordered);
    assert_eq!(ended, Outcome::Error, "a fragment past a gap");

    let mut repeated = ops::Taken::new(4);
    repeated.add(0, &[1]);
    repeated.add(0, &[1]);
    assert_eq!(read(&repeated), (vec![1], 1, false, false));
}

#[test]
fn a_wait_passes_at_its_end_and_reads_late_one_backstop_past_it() {
    let at = |now_us| ops::Deadlines {
        now_us,
        end_us: 1_000,
    };
    assert!(!at(999).passed() && at(1_000).passed());
    assert_eq!(
        (at(400).left(), at(1_000).left(), at(2_000).left()),
        (600, 0, 0)
    );
    let late = 1_000 + ops::BACKSTOP_US;
    assert!(!at(late - 1).late() && at(late).late());
    let last = ops::Deadlines {
        now_us: u64::MAX - 1,
        end_us: u64::MAX,
    };
    assert!(!last.passed() && !last.late());
}

#[test]
fn an_invalidation_is_acknowledged_by_a_resend_and_by_the_first_send_answered_behind_one() {
    let planted: [Planted; 2] = [
        delivering_the_first_resend_alone,
        delivering_the_first_send_in_place_of_its_resend,
    ];
    for plant in planted {
        let acted = Rc::new(Cell::new(false));
        let plant = plant(Rc::clone(&acted));
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (plant, log) = logged(plant);
        let requests = [fill(9, 1, 0), invalidate(9, 1), get(9, 0)];
        let ticks = paced();
        let run = Run {
            ticks_ns: &ticks,
            ..Run::of(1)
        };
        let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        let seen = seen(&log);
        assert_eq!(
            replied(&replies),
            [Replied::Acked, Replied::Acked, Replied::Miss],
            "{seen:?}"
        );
        assert!(acted.get(), "the plant held a first INVALIDATE");
        let other = |seen: &Seen| matches!(seen, Seen::Unmatched(invalidated) if invalidated.key != key_bytes(9) || (invalidated.low, invalidated.high) != (1, 1));
        assert!(!seen.iter().any(other), "{seen:?}");
    }
}

#[test]
fn a_get_whose_deadline_passed_reads_error() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, replies) = served(
        (&mut rig, &mut doubled, &setup),
        Run::of(1),
        Plant::default(),
        &[fill(7, 1, 0)],
    );
    assert_eq!(replied(&replies), [Replied::Acked]);
    let (plant, log) = logged(Plant {
        wait_us: Some(30_000),
        ..lossy(Op::Get, 0)
    });
    let ticks = paced();
    let second = Run {
        ticks_ns: &ticks,
        ..Run::of(2)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        second,
        plant,
        &[get(7, 0), get(7, 0)],
    );
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Warm, &Stopped::Clean)
    );
    let seen = seen(&log);
    assert_eq!(
        replied(&replies),
        [Replied::Error, Replied::Error],
        "{seen:?}"
    );
    let timed_out = Seen::Fetched(Fetched::Failed(Status::TimedOut), 0);
    assert_eq!(
        seen.iter().filter(|seen| **seen == timed_out).count(),
        2,
        "{seen:?}"
    );
}

#[test]
fn a_get_that_took_fragments_and_ended_short_of_complete_reads_error_with_no_bytes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let class = largest_class();
    let (plant, log) = logged(lossy(Op::Get, 3));
    let requests = [fill(10, 1, class), get(10, class)];
    // The client ends the get at its wait, and the wire cancels one that stands a backstop past it. This clock moves
    // by a millisecond a reading at most, so a turn that comes late still meets the client's end first.
    let ticks = paced();
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, replies) = served((&mut rig, &mut doubled, &setup), run, plant, &requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let seen = seen(&log);
    assert_eq!(
        replied(&replies),
        [Replied::Acked, Replied::Error],
        "{seen:?}"
    );
    let short = |seen: &Seen| matches!(seen, Seen::Fetched(fetched, taken) if *fetched != Fetched::Complete && *taken > 0);
    assert!(seen.iter().any(short), "{seen:?}");
}

#[test]
fn an_upload_that_ends_unknown_reads_error() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (plant, log) = logged(lossy(Op::Fill, 0));
    let ticks = paced();
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let (tenured, replies) = served(
        (&mut rig, &mut doubled, &setup),
        run,
        plant,
        &[fill(8, 1, 0)],
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let seen = seen(&log);
    let replies = replied(&replies);
    assert_eq!(replies[0], Replied::Error, "{seen:?}");
    assert!(
        seen.contains(&Seen::Uploaded(UploadOutcome::Unknown)),
        "{seen:?}"
    );
}

#[test]
fn settle_hands_each_end_under_the_id_its_start_took_and_once() {
    let memory = ops::Memory::new().unwrap();
    let pool = memory.pool().unwrap();
    let (near, _far, net) = crate::net::link::network(64, 8400, 21, [Faults::default(); 2]);
    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let classes = shape().classes;
    let ends = (near, net);
    let mut wire = ops::Wire::new((&memory, &pool), ends, shard, (SEED, &classes)).unwrap();
    let mut ended = Vec::new();
    assert_eq!(wire.start(7, fill(1, 1, classes.len())), None);
    assert_eq!(wire.in_flight(), 1, "an end that waits for settle");
    assert_eq!(wire.start(8, fill(1, 1, 0)), Some(Outcome::Error));
    wire.settle(&mut ended);
    assert_eq!(wire.in_flight(), 0);
    wire.settle(&mut ended);
    assert_eq!(ended, [(7, Outcome::Error)]);

    assert_eq!(wire.start(9, invalidate(1, 1)), None);
    let second = wire.start(10, fill(1, 1, 0));
    assert_eq!(second, Some(Outcome::Error), "one operation in flight");
    for now_us in [0, 10_000_000] {
        wire.at(now_us);
        wire.poll();
    }
    wire.settle(&mut ended);
    wire.settle(&mut ended);
    assert_eq!(ended, [(7, Outcome::Error), (9, Outcome::Error)]);
    assert_eq!(wire.in_flight(), 0);
}

#[test]
fn an_invalidation_of_a_class_past_the_wire_s_lengths_is_sent() {
    let memory = ops::Memory::new().unwrap();
    let pool = memory.pool().unwrap();
    let (near, _far, net) = crate::net::link::network(64, 8400, 21, [Faults::default(); 2]);
    let shard = crate::net::ownership::Shard::new(1).unwrap();
    let wide = super::super::cell::ops::Class {
        metadata: 64,
        body: usize::MAX,
    };
    let classes = [shape().classes[0], wide];
    let ends = (near, net);
    let (plant, log) = logged(Plant::default());
    PLANT.with(|planted| *planted.borrow_mut() = plant);
    let mut wire = ops::Wire::new((&memory, &pool), ends, shard, (SEED, &classes)).unwrap();
    let mut ended = Vec::new();
    assert_eq!(wire.start(3, asked(Op::Invalidate, 1, 1, 1)), None);
    wire.settle(&mut ended);
    assert_eq!((ended.len(), wire.in_flight()), (0, 1), "{ended:?}");
    wire.poll();
    wire.settle(&mut ended);
    assert_eq!(ended, [(3, Outcome::Error)]);
    let asked = [Seen::Refused(Op::Invalidate)];
    assert_eq!(
        seen(&log),
        asked,
        "the client was asked to send the INVALIDATE"
    );
}

#[test]
fn an_invalidated_acknowledges_only_its_key_its_interval_and_a_request_it_sent() {
    let key = key_bytes(9);
    let of = |request, key, high| Invalidated {
        request,
        key,
        low: 1,
        high,
        epoch: 1,
    };
    let sent = [4, 7];
    assert!(ops::acknowledges(&key, 3, &sent, &of(4, key, 3)));
    assert!(ops::acknowledges(&key, 3, &sent, &of(7, key, 3)));
    assert!(!ops::acknowledges(&key, 3, &sent, &of(5, key, 3)));
    assert!(!ops::acknowledges(&key, 3, &sent, &of(4, key_bytes(8), 3)));
    assert!(!ops::acknowledges(&key, 3, &sent, &of(4, key, 4)));
    let lower = Invalidated {
        low: 2,
        ..of(4, key, 3)
    };
    assert!(!ops::acknowledges(&key, 3, &sent, &lower));
}

#[test]
fn an_upload_reads_acked_only_when_published_and_a_get_hits_only_when_complete_in_order() {
    assert_eq!(ops::uploaded(UploadOutcome::Published), Outcome::Acked);
    let contended = UploadOutcome::Failed(Status::Contended);
    assert_eq!(ops::uploaded(contended), Outcome::Refused);
    assert_eq!(ops::uploaded(UploadOutcome::Unknown), Outcome::Error);
    assert_eq!(ops::uploaded(UploadOutcome::NotStarted), Outcome::Error);
    assert_eq!(ops::fetched(Fetched::Complete, true), Outcome::Hit);
    assert_eq!(ops::fetched(Fetched::Complete, false), Outcome::Error);
    assert_eq!(ops::fetched(Fetched::Missing, true), Outcome::Miss);
    let timed_out = Fetched::Failed(Status::TimedOut);
    assert_eq!(ops::fetched(timed_out, true), Outcome::Error);
    let short = Fetched::Incomplete(Status::TimedOut);
    assert_eq!(ops::fetched(short, true), Outcome::Error);
    let judged = |outcome, over| {
        let (outcome, verified) = ops::judged(outcome, over, vec![7]);
        (
            outcome,
            verified.map(|verified| (verified.version, verified.bytes)),
        )
    };
    assert_eq!(
        judged(Outcome::Hit, false),
        (Outcome::Hit, Some((0, vec![7])))
    );
    assert_eq!(
        judged(Outcome::Hit, true),
        (Outcome::Error, Some((0, vec![])))
    );
    assert_eq!(judged(Outcome::Miss, true), (Outcome::Miss, None));
    assert_eq!(judged(Outcome::Error, false), (Outcome::Error, None));
}

/// What a line of an endings record states of its end: the operation, the key, the version, the arrival, the
/// ending, the status and the stage.
type End<'l> = (
    &'l str,
    u64,
    u64,
    u64,
    &'l str,
    Option<u16>,
    Option<&'l str>,
);

fn ends(lines: &[Line]) -> Vec<End<'_>> {
    fn end(line: &Line) -> End<'_> {
        let (status, phase) = (line.status, line.phase.as_deref());
        let (op, ending) = (line.op.as_str(), line.ending.as_str());
        (
            op,
            line.key,
            line.version,
            line.arrival,
            ending,
            status,
            phase,
        )
    }
    lines.iter().map(end).collect()
}

/// The whole lines of the endings record that the start `ordinal` left in `setup`'s state directory.
fn recorded(setup: &Setup, ordinal: u64) -> Vec<Line> {
    let read = endings::read(&setup.state, ordinal).unwrap();
    let read = read.expect("the armed tenure's record");
    assert!(!read.cut, "the record ends in a whole line");
    read.lines
}

/// The armed twin of the script around one key. The record holds one line for each fill and each invalidation,
/// in the order of their ends, and no line for a get. Each of the two fills the owner refused reads `failed`
/// with the owner's status 30 at `begin`, where its reply reads `refused`; the invalidation the client refused
/// reads `unsent`, where its reply reads `error`; the second fill of version 2 is that request's second arrival.
#[test]
fn an_armed_tenure_leaves_one_line_for_each_fill_and_invalidation_of_the_script_in_the_order_of_their_ends()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let requests = [
        fill(1, 1, 0),
        get(1, 0),
        invalidate(1, 1),
        get(1, 0),
        fill(1, 0, 0),
        fill(1, 2, 0),
        get(1, 0),
        invalidate(1, 0),
        invalidate(1, 2),
        get(1, 0),
        fill(1, 2, 0),
        fill(1, 3, 0),
        get(1, 0),
    ];
    let armed = Run {
        endings: Some(&endings::filed),
        ..Run::of(1)
    };
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (tenured, replies) = served(rigged, armed, Plant::default(), &requests);
    assert_eq!(
        (tenured.open, &tenured.stopped, &tenured.ended),
        (Opened::Cold, &Stopped::Clean, &None),
        "{tenured:?}"
    );
    let seen = replied(&replies);
    assert_eq!(
        [&seen[4], &seen[7], &seen[10]],
        [&Replied::Refused, &Replied::Error, &Replied::Refused],
        "the fold of the three refused acts"
    );
    let lines = recorded(&setup, 1);
    assert_eq!(
        ends(&lines),
        [
            ("fill", 1, 1, 1, "published", None, Some("data")),
            ("invalidate", 1, 1, 1, "acked", None, None),
            ("fill", 1, 0, 1, "failed", Some(30), Some("begin")),
            ("fill", 1, 2, 1, "published", None, Some("data")),
            ("invalidate", 1, 0, 1, "unsent", None, None),
            ("invalidate", 1, 2, 1, "acked", None, None),
            ("fill", 1, 2, 2, "failed", Some(30), Some("begin")),
            ("fill", 1, 3, 1, "published", None, Some("data")),
        ]
    );
    let session = record(&setup, "cell-open.1")["session"].as_u64().unwrap();
    let mut turn_us = 0;
    for (seq, line) in lines.iter().enumerate() {
        let tenure = (line.form, line.run.as_str(), line.cycle, line.start);
        assert_eq!(tenure, (1, RUN, CYCLE, 1), "{line:?}");
        assert_eq!((line.session, line.seq), (session, seq as u64), "{line:?}");
        let read = line.turn_us.expect("the turn read the cell's clock");
        assert!(read >= turn_us, "the turns' readings do not fall: {line:?}");
        turn_us = read;
    }
}

/// The armed twin of the stop request with a fill in flight. The request is raised while the fill is in flight
/// and not ended, so the fill ends in a turn whose drain stands ahead of the channel: that turn writes the
/// fill's line and runs no channel, and the client reads no reply.
#[test]
fn an_armed_stop_request_with_a_fill_in_flight_leaves_the_fill_s_line_and_its_client_reads_no_reply()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let requested = Arc::new(AtomicBool::new(false));
    let at = |asked: Request, ended: Option<Outcome>| asked.op == Op::Fill && ended.is_none();
    let plant = Plant {
        link: Some(raising(vec![Arc::clone(&requested)], at)),
        ..Plant::default()
    };
    let armed = Run {
        requested: Some(&requested),
        endings: Some(&endings::filed),
        ..Run::of(1)
    };
    let class = largest_class();
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (tenured, replies) = served(rigged, armed, plant, &[fill(3, 1, class)]);
    assert_eq!(
        (tenured.open, &tenured.stopped, &tenured.ended),
        (Opened::Cold, &Stopped::Clean, &None)
    );
    assert_eq!(
        replies[0].as_ref().map_err(String::as_str).err(),
        Some("the channel ended"),
        "the drain closed the channel with no whole reply"
    );
    let lines = recorded(&setup, 1);
    let published = ("fill", 3, 1, 1, "published", None, Some("data"));
    assert_eq!(ends(&lines), [published]);
}

/// A tenure whose start's words arm no record ends a fill and an invalidation and leaves no entry of the
/// record's name in its state directory.
#[test]
fn a_tenure_whose_start_arms_no_record_leaves_no_endings_entry() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let requests = [fill(2, 1, 0), invalidate(2, 1)];
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (_, replies) = served(rigged, Run::of(1), Plant::default(), &requests);
    assert_eq!(replied(&replies), [Replied::Acked, Replied::Acked]);
    let names: Vec<String> = (std::fs::read_dir(&setup.state).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(names.iter().any(|name| name == "cell-open.1"), "{names:?}");
    let unarmed = !names.iter().any(|name| name.starts_with("cell-endings"));
    assert!(unarmed, "{names:?}");
}

/// A record whose line does not sync, by a sync that fails or by one that unwinds, changes no reply: the
/// client reads the reply of the fill whose line failed and of each later request as an unarmed tenure's
/// client does, the tenure stops clean, and the record holds the one line that did not sync and none behind it.
#[test]
fn a_record_whose_line_does_not_sync_changes_no_reply_and_takes_no_later_line() {
    for unwinds in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let kept = Rc::new(Kept::default());
        match unwinds {
            true => {
                let unwind: Ahead = Box::new(|_| panic!("the journal's sync unwinds"));
                *kept.ahead.borrow_mut() = Some(unwind);
            }
            false => kept.unsynced.set(true),
        }
        let create = journaled(&kept);
        let armed = Run {
            endings: Some(&create),
            ..Run::of(1)
        };
        let requests = [fill(5, 1, 0), invalidate(5, 1), fill(5, 2, 0), get(5, 0)];
        let rigged = (&mut rig, &mut Doubled::new(), &setup);
        let (tenured, replies) = served(rigged, armed, Plant::default(), &requests);
        assert_eq!(
            (tenured.open, &tenured.stopped, &tenured.ended),
            (Opened::Cold, &Stopped::Clean, &None),
            "{tenured:?}"
        );
        let seen = replied(&replies);
        let acked = [Replied::Acked, Replied::Acked, Replied::Acked];
        assert_eq!(seen[..3], acked, "{seen:?}");
        assert_eq!(hit(&seen[3]), Some(&bytes(5, 2, 0)[..]), "{seen:?}");
        let unsynced = ("fill", 5, 1, 1, "published", None, Some("data"));
        assert_eq!(ends(&lines(&kept)), [unsynced], "{unwinds}");
    }
}

/// Where no drain stands and the stream takes the whole reply, the reply reaches the client ahead of the
/// creation of the record's file, of the line's append and of its sync. Each of the three here waits for the
/// return of the client's call, or for an eighth of the client's span, and states which; the reply is held to
/// `acked` beside them, so that return is the reply's read. A turn that created, appended or synced ahead of
/// the channel's turn would hold the reply behind a wait that ends well inside the client's span.
#[test]
fn a_fill_s_reply_reaches_its_client_ahead_of_the_sync_of_its_line() {
    type Steps = Rc<RefCell<Vec<(&'static str, bool)>>>;
    fn waited(answered: &AtomicBool, steps: &Steps, step: &'static str) {
        let started = std::time::Instant::now();
        while !answered.load(Ordering::Acquire) && started.elapsed() < SPAN / 8 {
            std::thread::sleep(Duration::from_millis(1));
        }
        let read = answered.load(Ordering::Acquire);
        steps.borrow_mut().push((step, read));
    }
    struct Waiting(Arc<AtomicBool>, Steps);
    impl super::hold::Journal for Waiting {
        fn append(&mut self, _: &[u8]) -> std::io::Result<()> {
            waited(&self.0, &self.1, "append");
            Ok(())
        }

        fn sync(&mut self) -> std::io::Result<()> {
            waited(&self.0, &self.1, "sync");
            Ok(())
        }
    }
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (answered, steps) = (Arc::new(AtomicBool::new(false)), Steps::default());
    let create = |_: &std::path::Path, _: &str| {
        waited(&answered, &steps, "creation");
        let waiting = Waiting(Arc::clone(&answered), Rc::clone(&steps));
        Ok(Box::new(waiting) as Box<dyn super::hold::Journal>)
    };
    let armed = Run {
        requested: Some(&answered),
        endings: Some(&create),
        ..Run::of(1)
    };
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (_, replies) = served(rigged, armed, Plant::default(), &[fill(6, 1, 0)]);
    assert_eq!(replied(&replies), [Replied::Acked]);
    let ahead = [("creation", true), ("append", true), ("sync", true)];
    assert_eq!(*steps.borrow(), ahead, "the reply was read ahead of each");
}

/// The twin of the pattern's case with the record armed: every act is acknowledged as there, and the record
/// holds one line for each act in the pattern's order, a fill's `published` at `data` and an invalidation's
/// `acked`. The warm tenure, armed too, serves gets alone: it ends no fill and no invalidation and creates no
/// record.
#[test]
fn the_pattern_under_an_armed_record_is_acknowledged_and_leaves_one_line_for_each_act_in_its_order()
{
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let acts = Acts::new(SEED, shape().keys, shape().classes.clone(), &[3, 1]).unwrap();
    let pattern = super::commands::counted(&acts);
    let requests: Vec<_> = (acts.steps())
        .map(|act| asked(act.op, act.key, act.version, acts.class(act.key)))
        .collect();
    let armed = |ordinal| Run {
        pattern,
        endings: Some(&endings::filed),
        ..Run::of(ordinal)
    };
    let rigged = (&mut rig, &mut doubled, &setup);
    let (tenured, replies) = served(rigged, armed(1), Plant::default(), &requests);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean)
    );
    let seen = replied(&replies);
    assert!(
        seen.iter().all(|replied| *replied == Replied::Acked),
        "{seen:?}"
    );
    let lines = recorded(&setup, 1);
    let expected: Vec<End<'_>> = (requests.iter())
        .map(|request| {
            let (op, ending, phase) = match request.op {
                Op::Fill => ("fill", "published", Some("data")),
                _ => ("invalidate", "acked", None),
            };
            (op, request.key, request.version, 1, ending, None, phase)
        })
        .collect();
    assert_eq!(ends(&lines), expected);
    let gets: Vec<_> = (0..acts.keys)
        .map(|key| get(key, acts.class(key)))
        .collect();
    let rigged = (&mut rig, &mut doubled, &setup);
    let (tenured, replies) = served(rigged, armed(2), Plant::default(), &gets);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Warm, &Stopped::Clean)
    );
    let warm = replied(&replies);
    assert_eq!(warm.len(), gets.len(), "one reply for each get");
    for (key, replied) in (0..acts.keys).zip(warm) {
        match acts.fate(key) {
            Fate::Invalidated => assert_eq!(replied, Replied::Miss, "key {key}"),
            Fate::Once | Fate::Twice => {
                let held = acts.content(key, acts.issued(key));
                assert_eq!(hit(&replied), Some(&held[..]), "key {key}");
            }
        }
    }
    assert_eq!(endings::read(&setup.state, 2), Ok(None));
}

/// An act that ends in the poll in which the operations' link fails has its line. The invalidation's wait
/// passes in the poll whose receive the link fails: that poll ends the act, the turn returns the operations'
/// fault ahead of the settle and runs no channel, and the record holds the one line, `late`.
#[test]
fn an_armed_turn_whose_poll_ends_an_act_and_fails_the_link_leaves_the_act_s_line() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (jump, shown) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let ticks = jumping(Rc::clone(&jump), shown);
    let mut failed = false;
    let link: Link = Box::new(move |(request, ended), net| {
        let flying = ended.is_none() && request.is_some_and(|asked| asked.op == Op::Invalidate);
        if flying && !std::mem::replace(&mut failed, true) {
            let failing = Faults {
                error: 100,
                ..Faults::default()
            };
            net.set_faults(0, failing);
            jump.set(2 * WAIT_US * 1_000);
        }
    });
    let plant = Plant {
        wait_us: Some(WAIT_US),
        link: Some(link),
        ..Plant::default()
    };
    let armed = Run {
        ticks_ns: &ticks,
        endings: Some(&endings::filed),
        ..Run::of(1)
    };
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (tenured, replies) = served(rigged, armed, plant, &[invalidate(9, 1)]);
    let ended = tenured.ended.as_deref().unwrap_or_default();
    assert!(ended.contains("operations the link failed"), "{tenured:?}");
    assert!(replies[0].is_err(), "the faulted turn ran no channel");
    let late = ("invalidate", 9, 1, 1, "late", None, None);
    assert_eq!(ends(&recorded(&setup, 1)), [late]);
}

/// An armed turn stamps the line of the act it settled with the reading of the cell's clock it took behind
/// the poll that ended the act, `null` where the clock gave none, and syncs the line within the turn. The
/// cell's clock here is told its next reading in the poll that ends each act, and the fill's line is synced
/// when a poll first shows the invalidation in flight.
#[test]
fn an_armed_turn_stamps_its_line_with_the_cell_clock_s_reading_behind_the_poll_and_syncs_it() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let kept = Rc::new(Kept::default());
    let create = journaled(&kept);
    let next = Rc::new(Cell::new(None::<Option<u64>>));
    let synced = Rc::new(Cell::new(None::<usize>));
    let (told, noted, journal) = (Rc::clone(&next), Rc::clone(&synced), Rc::clone(&kept));
    let link: Link =
        Box::new(
            move |(request, ended), _| match (request.map(|asked| asked.op), ended) {
                (Some(Op::Fill), Some(_)) => told.set(Some(Some(7))),
                (Some(Op::Invalidate), Some(_)) => told.set(Some(None)),
                (Some(Op::Invalidate), None) if noted.get().is_none() => {
                    let durable = &journal.bytes.borrow()[..journal.durable.get()];
                    let feeds = durable.iter().filter(|byte| **byte == b'\n').count();
                    noted.set(Some(feeds));
                }
                _ => {}
            },
        );
    let clock = || match next.take() {
        Some(reading) => reading,
        None => clock_us(),
    };
    let armed = Run {
        clock_us: &clock,
        endings: Some(&create),
        ..Run::of(1)
    };
    let plant = Plant {
        link: Some(link),
        ..Plant::default()
    };
    let requests = [fill(7, 1, 0), invalidate(7, 1)];
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (tenured, replies) = served(rigged, armed, plant, &requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(replied(&replies), [Replied::Acked, Replied::Acked]);
    let stamps: Vec<_> = (lines(&kept).iter())
        .map(|line| (line.op.clone(), line.turn_us))
        .collect();
    let read = [
        ("fill".to_owned(), Some(7)),
        ("invalidate".to_owned(), None),
    ];
    assert_eq!(stamps, read);
    assert_eq!(
        synced.get(),
        Some(1),
        "the fill's line is synced ahead of the invalidation's first poll"
    );
}

/// The lines of one armed tenure over the journal double: each end's operation, ending and stage.
fn worded(plant: Plant, requests: &[Request]) -> Vec<(String, String, Option<String>)> {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let kept = Rc::new(Kept::default());
    let create = journaled(&kept);
    let ticks = paced();
    let armed = Run {
        ticks_ns: &ticks,
        endings: Some(&create),
        ..Run::of(1)
    };
    let rigged = (&mut rig, &mut Doubled::new(), &setup);
    let (tenured, _) = served(rigged, armed, plant, requests);
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let end = |line: Line| (line.op, line.ending, line.phase);
    lines(&kept).into_iter().map(end).collect()
}

/// A plant whose link drops each frame of `kind` on its way to the client, under a wait that one backstop
/// follows and a client's deadline past both.
fn withholding(kind: Kind) -> Plant {
    let mut ruled = false;
    let link: Link = Box::new(move |_, net| {
        if !std::mem::replace(&mut ruled, true) {
            let frames = Selector::All(vec![Selector::Toward(0), Selector::Kind(kind)]);
            let dropped = vec![Rule::new(frames, Effect::Drop)];
            net.set_rules(Chain::new(dropped, &[], &MANIFEST).unwrap());
        }
    });
    Plant {
        wait_us: Some(BACKSTOP_WAIT_US),
        deadline_past_us: PAST_THE_BACKSTOP_US,
        link: Some(link),
        ..Plant::default()
    }
}

/// The words and stages the script does not reach, each through the wire of an armed tenure. A fill and an
/// invalidation of no class of the shape read `unstarted`, and a get of none leaves no line. A wait that
/// passes at once reads `late` for a fill, with no stage since the client never admitted it, and for an
/// invalidation, and leaves the get that ends so no line. A fill whose replies are all lost reads the
/// client's `unknown` at `begin`. A fill whose sends are blocked is still the client's one backstop past its
/// wait and reads `cancelled` at `begin`; one whose READY never reaches the client ends at `reserve`, and
/// one whose RESULT never does at `data`, each by the client's `unknown`. `shape` and `not-started` have no
/// road through this rig: the case over plain values holds them.
#[test]
fn the_wire_s_other_ends_read_their_words_and_stages_in_an_armed_record() {
    let line = |op: &str, ending: &str, phase: Option<&str>| {
        let phase = phase.map(str::to_owned);
        (op.to_owned(), ending.to_owned(), phase)
    };
    let outside = shape().classes.len();
    let unclassed = [
        asked(Op::Invalidate, 13, 1, outside),
        fill(14, 1, outside),
        get(14, outside),
    ];
    let unstarted = [
        line("invalidate", "unstarted", None),
        line("fill", "unstarted", None),
    ];
    assert_eq!(worded(Plant::default(), &unclassed), unstarted);
    let at_once = Plant {
        wait_us: Some(0),
        ..Plant::default()
    };
    let requests = [fill(15, 1, 0), invalidate(15, 1), get(15, 0)];
    let late = [line("fill", "late", None), line("invalidate", "late", None)];
    assert_eq!(worded(at_once, &requests), late);
    let unknown = [line("fill", "unknown", Some("begin"))];
    assert_eq!(worded(lossy(Op::Fill, 0), &[fill(8, 1, 0)]), unknown);
    let filling = |request: Option<Request>, ended: Option<Outcome>| {
        ended.is_none() && request.is_some_and(|request| request.op == Op::Fill)
    };
    let unsent = Plant {
        link: Some(blocking(filling)),
        ..withholding(Kind::PutReady)
    };
    let held = [
        (unsent, "cancelled", "begin"),
        (withholding(Kind::PutReady), "unknown", "reserve"),
        (withholding(Kind::PutResult), "unknown", "data"),
    ];
    let (mut ends, mut staged) = (Vec::new(), Vec::new());
    for (plant, ending, stage) in held {
        ends.push(worded(plant, &[fill(16, 1, 0)]));
        staged.push(vec![line("fill", ending, Some(stage))]);
    }
    assert_eq!(ends, staged);
}

/// A latched record's cause is told once on the owner's error stream, behind the serving. The tenure runs in
/// a child whose standard error the case reads; it serves three more requests behind the line that latched.
#[test]
fn a_latched_record_s_cause_is_told_once_on_the_owner_s_error_stream() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::ops_tests::a_latched_record_s_cause_is_told_once_on_the_owner_s_error_stream",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let kept = Rc::new(Kept::default());
            kept.unsynced.set(true);
            let create = journaled(&kept);
            let armed = Run {
                endings: Some(&create),
                ..Run::of(1)
            };
            let requests = [fill(5, 1, 0), invalidate(5, 1), fill(5, 2, 0), get(5, 0)];
            let rigged = (&mut rig, &mut Doubled::new(), &setup);
            let (ran, told) = heard(|| served(rigged, armed, Plant::default(), &requests));
            let (tenured, replies) = ran.expect("the tenure returned");
            assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
            assert_eq!(replied(&replies).len(), requests.len());
            let cause = "cell-endings.1: Other; the record takes no later line of this tenure";
            assert_eq!(told.matches(cause).count(), 1, "{told}");
        },
    );
}

#[test]
fn a_read_refused_at_its_integrity_check_takes_the_judged_error_form_behind_late_and_nowhere_else()
{
    let ended = |fetched: Fetched, late: bool| {
        let (outcome, verified) = ops::ended((fetched, late), (true, false), vec![7]);
        (
            outcome,
            verified.map(|verified| (verified.version, verified.bytes)),
        )
    };
    let refused = [
        Fetched::Failed(Status::IntegrityError),
        Fetched::Incomplete(Status::IntegrityError),
    ];
    for fetched in refused {
        assert!(ops::refuted(fetched));
        assert_eq!(
            ended(fetched, true),
            (Outcome::Error, Some((0, vec![]))),
            "behind late the refused read is an error with an empty verified body: {fetched:?}"
        );
        assert_eq!(
            ended(fetched, false),
            (Outcome::Error, None),
            "behind every other start it is the bare error: {fetched:?}"
        );
    }
    // Every other end reads behind late as it does behind any other start: a timeout, a cancelled, short or
    // failed device read and a refusal under pressure stay bare errors, a miss a miss and a hit a hit.
    let others = [
        Fetched::Failed(Status::TimedOut),
        Fetched::Incomplete(Status::TimedOut),
        Fetched::Failed(Status::Cancelled),
        Fetched::Failed(Status::DeviceError),
        Fetched::Incomplete(Status::Short),
        Fetched::Failed(Status::OwnerUnavailable),
        Fetched::Pressure(Status::ReadOpsPressure),
    ];
    for fetched in others {
        assert!(!ops::refuted(fetched));
        for late in [true, false] {
            assert_eq!(ended(fetched, late), (Outcome::Error, None), "{fetched:?}");
        }
    }
    for late in [true, false] {
        assert_eq!(ended(Fetched::Missing, late), (Outcome::Miss, None));
        assert_eq!(
            ended(Fetched::Complete, late),
            (Outcome::Hit, Some((0, vec![7])))
        );
        let whole = |(outcome, verified): (Outcome, Option<Verified>)| {
            let verified = verified.map(|verified| (verified.version, verified.bytes));
            (outcome, verified)
        };
        let gapped = ops::ended((Fetched::Complete, late), (false, false), vec![7]);
        let over = ops::ended((Fetched::Complete, late), (true, true), vec![7]);
        assert_eq!(
            whole(gapped),
            (Outcome::Error, None),
            "a hit whose fragments came out of order stays a bare error, with no verified body"
        );
        assert_eq!(
            whole(over),
            (Outcome::Error, Some((0, vec![]))),
            "a hit past the caps keeps its judged-error form"
        );
    }
}
