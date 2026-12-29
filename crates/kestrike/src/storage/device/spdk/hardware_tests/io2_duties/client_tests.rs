//! The client of a tenure's owner over the simulated rig: the run of a tenure that the front's cases share, requests past
//! their deadline, an owner that is unheard, eight large fills at once, a stop with a get's data in the link, and what each
//! end of a request reads as.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::super::cell::ops::{Class, Op, Outcome, Request, content};
use super::super::cell::owner::{Cut, Shape};
use super::super::gated::owner::boot_ticks;
use super::super::io2::tenure::Counted;
use super::client::{Flight, Handed, Objects, WAIT_US, config, fetched, uploaded};
use super::host_form;
use super::sizing::{Plan, RECORD};
use super::sizing_tests::small;
use super::tenure::{Turn, tenure};
use super::tenure_tests::{WAIT, doubled};
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::net::link::Net;
use crate::net::{
    Caps, FRAGMENT_LEN, HEADER_LEN, Header, KIND_AT, Kind, Outcome as Fetched, OwnerConfig, Status,
    UploadOutcome, parse,
};
use crate::storage::device::spdk::hardware_tests::cell::sim::Sim;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Crc32c, EXTENT_PAYLOAD};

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
/// again, and has `watch` run in both calls of each turn until it answers true. The tenure then ends clean.
///
/// # Panics
///
/// Where `watch` has not answered true [`WAIT`] behind the first turn, or the tenure ends otherwise.
pub(super) fn watched(sized: &(Shape, Vec<u64>), watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool) {
    watched_on(sized, &mut |_| {}, watch);
}

/// [`watched`] over a rig that `change` is handed ahead of the tenure.
pub(super) fn watched_on(
    (shape, residents): &(Shape, Vec<u64>),
    change: &mut dyn FnMut(&mut Sim<'_>),
    watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool,
) {
    let setup = owner_setup();
    let plan = Plan::new(shape, residents, 2 * shape.keys, 32).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let mut rig = Sim::shaped(&arena, plan.shape());
    change(&mut rig);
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

/// The header of each frame that stands in the link toward `side`, as the product's parser reads it: 0 is the client's
/// side and 1 the owner's. A datagram holds one frame, or gets alone.
pub(super) fn frames(net: &RefCell<Net<'_>>, side: usize) -> Vec<Header> {
    let crc = Crc32c::detect();
    let mut seen = Vec::new();
    net.borrow_mut().retain(side, |datagram| {
        let one = match datagram[KIND_AT] == Kind::Get as u8 {
            true => HEADER_LEN,
            false => datagram.len(),
        };
        let frames = datagram.chunks(one);
        seen.extend(frames.map(|frame| parse(crc, frame, false).unwrap().header()));
        true
    });
    seen
}

/// A request whose deadline passes with no answer ends failed in the first turn behind it, one that the owner was asked
/// for as well as one that the client's slots had no room for, and each slot frees. Two requests more than the client has
/// slots are started at once, and the client's clock steps past their deadline behind the turn that sends a batch: fills
/// first, whose end the client does not know, and then gets, twice. Turns with no request stand between two waves, as many
/// as send the cancels that the gets ahead owe behind the first batch of them. The requests of each wave take every slot in
/// the wave's first turn, so the wave ahead of it left none taken.
///
/// The deadline is the longest that the owner's endpoint keeps a request, as the plan of the tenure states it. The slots
/// are the client's own, whatever an owner of as many PUTs has beside them.
#[test]
fn a_request_past_its_deadline_ends_failed_and_frees_its_slot() {
    let sized = mixed(32);
    let plan = Plan::new(&sized.0, &sized.1, 64, 32).unwrap();
    let endpoint = plan.host.owner;
    assert_eq!(endpoint.serve.max_wait_us, WAIT_US);
    let wide = OwnerConfig {
        caps: Caps {
            slots: 65_536,
            ..endpoint.caps
        },
        ..endpoint
    };
    let slots = config(&endpoint).caps.slots;
    assert_eq!(config(&wide).caps.slots, slots);
    let (count, batch) = (slots as usize + 2, endpoint.batch as usize);
    let cancelled = slots.div_ceil(endpoint.batch);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let gets = (Op::Get, Kind::Get);
    let mut waves = [(Op::Fill, Kind::PutBegin), gets, gets].into_iter();
    let (mut ahead_us, mut idle, mut ends) = (0, 0, Vec::new());
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let now = now_us() + ahead_us;
        idle += u32::from(client.ready() && client.in_flight() == 0);
        let wave = match idle == cancelled {
            true => waves.next(),
            false => None,
        };
        if let Some((op, _)) = wave {
            idle = 0;
            for key in 0..count as u64 {
                client.start((now, now), request(op, key), objects).unwrap();
            }
        }
        let end = &mut |flight: Flight, outcome, _| {
            ends.push((flight.request.op, outcome));
            Ok(())
        };
        client.turn(&mut || Some(now), end).unwrap();
        let Some((op, kind)) = wave else {
            assert_eq!(client.in_flight(), 0, "a flight past its deadline");
            return ends.len() == 3 * count;
        };
        let sent = frames(&client.net, 1).into_iter();
        let sent = sent.filter(|frame| frame.kind == kind).count();
        let stands = (client.in_flight(), client.admitted(), sent);
        assert_eq!(stands, (count, slots as usize, batch), "{op:?}");
        ahead_us += WAIT_US;
        false
    });
    let failed = |op| std::iter::repeat_n((op, Outcome::Error), count);
    let failed = [Op::Fill, Op::Get, Op::Get].into_iter().flat_map(failed);
    assert_eq!(ends, failed.collect::<Vec<_>>());
}

/// A request that the client refuses for another cause than room, here one ahead of the session, cuts each turn up to its
/// deadline. The first turn that starts there offers it no more: it ends failed under its own start, no frame of it leaves,
/// and the client holds no flight.
#[test]
fn a_request_that_the_client_refuses_for_good_ends_at_its_deadline() {
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let (at, mut ends) = (now_us(), Vec::new());
        client
            .start((at, at), request(Op::Get, 0), objects)
            .unwrap();
        for left_us in [WAIT_US, 1, 0] {
            let end = &mut |flight: Flight, outcome, _| {
                ends.push((outcome, flight.start_us));
                Ok(())
            };
            let turned = client.turn(&mut || Some(at + WAIT_US - left_us), end);
            let refused = Err(Cut::new("client: a request, NoSession"));
            assert_eq!(turned, if left_us > 0 { refused } else { Ok(()) });
        }
        assert_eq!((client.in_flight(), ends), (0, vec![(Outcome::Error, at)]));
        let sent = frames(&client.net, 1);
        assert!(sent.iter().all(|frame| frame.kind == Kind::Hello));
        true
    });
}

/// A fill is acknowledged although its owner is unheard until the fill's 22nd BEGIN has left: every frame toward the
/// client is dropped until then, and twenty resends would have ended the fill behind its 21st. Its `PutResult` frame is
/// read in a turn whose two readings stand a microsecond ahead of its deadline. The fill behind it ends failed although the
/// owner published it: the turn that reads its `PutResult` opens a microsecond ahead of its deadline too, and the reading
/// that ends it stands at the deadline. A fill that the owner refuses, as it does ahead of its log's opening, is sent
/// again.
#[test]
fn a_fill_outlasts_a_silent_owner_and_an_acknowledgment_read_past_its_deadline_is_no_success() {
    let sized = mixed(2);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (mut ahead_us, mut begun_us, mut begins) = (0, 0, 0);
    let (mut asked, mut ends) = (None, Vec::new());
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let key = ends.len() as u64;
        let mut readings = [now_us() + ahead_us; 2];
        if client.ready() && client.in_flight() == 0 {
            (begun_us, begins, asked) = (readings[0], 0, None);
            let begin = (begun_us, begun_us);
            client
                .start(begin, request(Op::Fill, key), objects)
                .unwrap();
        }
        let stands = client.in_flight() == 1;
        if stands && key == 0 && begins < 22 {
            client.net.borrow_mut().clear(0);
        }
        let published =
            |frame: &Header| frame.kind == Kind::PutResult && Some(frame.request) == asked;
        if stands && frames(&client.net, 0).iter().any(published) {
            let last = begun_us + WAIT_US - 1;
            ahead_us += last + key - readings[0];
            readings = [last, last + key];
        }
        let end = &mut |flight: Flight, outcome, _| {
            if outcome != Outcome::Refused {
                ends.push((flight.request.key, outcome));
            }
            Ok(())
        };
        let mut readings = readings.into_iter();
        client.turn(&mut || readings.next(), end).unwrap();
        let sent = frames(&client.net, 1).into_iter();
        let sent = sent.filter(|frame| frame.kind == Kind::PutBegin);
        let begun: Vec<_> = sent.map(|frame| frame.request).collect();
        asked = begun.last().copied().or(asked);
        // The owner takes the frames of both calls behind the second one, so each stands in the link there once.
        begins += if turn.behind { begun.len() } else { 0 };
        ends.len() == 2
    });
    assert_eq!(ends, [(0, Outcome::Acked), (1, Outcome::Error)]);
}

/// Eight fills of the largest class, 30 fragments each, all send the fragments of their first grant, a window, while the client
/// hears of no receipt: each receipt is dropped, so no buffer of a fill comes free, and no fill can wait for another one's.
/// The buffers rest on the bound of one extent, so a list with a longer class is refused, also for a request of another
/// class, and so is one with a class of no body. The client then holds no flight.
///
/// The client's clock stands still from the fills' start on, so no resend falls due: with no receipt heard, each resend
/// starts a fill's data at its first fragment again and takes the batch ahead of it.
#[test]
fn eight_largest_fills_each_send_data_with_no_receipt_heard() {
    let sized = mixed(32);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let extent = EXTENT_PAYLOAD as usize;
    let unfit = [(1, extent), (48, 0)].map(|(metadata, body)| Class { metadata, body });
    let unfit = unfit.map(|class| [objects.classes[0], class]);
    let plan = Plan::new(&sized.0, &sized.1, 64, 32).unwrap();
    let granted = 8 * plan.host.owner.put.window as usize;
    let mut started = None;
    let mut sending = std::collections::BTreeSet::new();
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let now = started.unwrap_or_else(now_us);
        if client.ready() && started.is_none() {
            started = Some(now);
            for classes in &unfit {
                let refused = Objects { classes, ..objects };
                let refused = client.start((now, now), request(Op::Get, 0), refused);
                let why = "client: a class has no body or passes one extent's payload";
                let why = Err(Cut::new(why));
                assert_eq!((refused, client.in_flight()), (why, 0));
            }
            for key in (0..32).filter(|key| request(Op::Fill, *key).class == 2) {
                client
                    .start((now, now), request(Op::Fill, key), objects)
                    .unwrap();
            }
        }
        let heard = |datagram: &[u8]| datagram[KIND_AT] != Kind::PutAck as u8;
        client.net.borrow_mut().retain(0, heard);
        let end = &mut |flight: Flight, outcome, _| panic!("{:?} {outcome:?}", flight.request);
        client.turn(&mut || Some(now), end).unwrap();
        let sent = frames(&client.net, 1).into_iter();
        let data = sent.filter(|frame| frame.kind == Kind::PutData);
        sending.extend(data.map(|frame| (frame.request, frame.index)));
        sending.len() == granted
    });
}

/// A tenure whose watch stops it while a get's data stands in the link, and turns the client no more, still drains and
/// ends clean: the link gives the owner's buffers back at the teardown. [`watched`] asserts the end.
#[test]
fn a_tenure_that_stops_with_a_get_s_data_in_the_link_ends_clean() {
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let mut op = Op::Fill;
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let arrived = frames(&client.net, 0);
        if arrived.iter().any(|frame| frame.kind == Kind::Data) {
            assert!(client.net.borrow().nic_held() > 0, "no buffer is held");
            return true;
        }
        let now = now_us();
        if client.ready() && client.in_flight() == 0 {
            client.start((now, now), request(op, 2), objects).unwrap();
        }
        let end = &mut |_: Flight, outcome, _| {
            if outcome == Outcome::Acked {
                op = Op::Get;
            }
            Ok(())
        };
        client.turn(&mut || Some(now), end).unwrap();
        false
    });
}

/// The lengths of the largest class, of 30 fragments.
const LARGEST: Class = Class {
    metadata: SIZES[2].0,
    body: SIZES[2].1,
};

/// What a get of key 2 handed out behind the fragments of `bytes`.
fn handed(bytes: &[u8]) -> Handed {
    let mut handed = Handed::of(SEED, request(Op::Get, 2), LARGEST);
    for fragment in bytes.chunks(FRAGMENT_LEN as usize) {
        handed.take((LARGEST.metadata, LARGEST.body), fragment);
    }
    handed
}

/// A complete get hits where each byte is the object's. One other byte in the first, a middle or the last fragment, a
/// byte too few, a byte too many and the same bytes under another split are each no hit.
#[test]
fn one_other_byte_in_any_fragment_is_no_hit() {
    let bytes = content(SEED, 2, 1, LARGEST.staged());
    let complete = |handed: &Handed| fetched(Fetched::Complete, handed);
    assert_eq!(complete(&handed(&bytes)), Outcome::Hit);
    let fragment = FRAGMENT_LEN as usize;
    for at in [0, 15 * fragment + 9, bytes.len() - 1] {
        let mut other = bytes.clone();
        other[at] ^= 1;
        let outcome = complete(&handed(&other));
        assert_eq!(outcome, host_form::mismatched(), "byte {at}");
    }
    let long = content(SEED, 2, 1, LARGEST.staged() + 1);
    for other in [&bytes[..bytes.len() - 1], &long] {
        assert_eq!(complete(&handed(other)), host_form::mismatched());
    }
    let mut split = Handed::of(SEED, request(Op::Get, 2), LARGEST);
    split.take((0, LARGEST.staged()), &bytes);
    assert_eq!(complete(&split), host_form::mismatched());
}

/// Each end that the product's client reads of a get and of a fill, as the cell's outcome and as the io2 module counts
/// it. A refusal and a failure stand apart, and neither is a success: a get's refusal is the owner's pressure ahead of
/// any byte, and behind handed-out bytes the same status is a failure. A get that handed out other bytes than the
/// object's, or more than its last one, is counted with the failed gets, whether it ended complete or not. The split
/// counts for a complete get alone. A fill whose end is read at its deadline or behind it failed, whatever the end: a
/// refusal among them, so a load does not send such a fill again.
#[test]
fn an_end_that_is_no_success_counts_as_refused_or_failed_and_as_no_hit_or_acknowledged_fill() {
    let pressure = Status::ReadOpsPressure;
    let bytes = content(SEED, 2, 1, LARGEST.staged());
    let [none, part, whole] = [0, 9_000, bytes.len()].map(|len| handed(&bytes[..len]));
    let other = handed(&[bytes[0] ^ 1]);
    let long = handed(&content(SEED, 2, 1, LARGEST.staged() + 1));
    let mut split = Handed::of(SEED, request(Op::Get, 2), LARGEST);
    split.take((0, LARGEST.staged()), &bytes[..9_000]);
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
    let mismatched = host_form::mismatched();
    let failed = one(|c| &mut c.failed);
    for (end, handed, outcome, count) in [
        (
            Fetched::Complete,
            &whole,
            Outcome::Hit,
            one(|c| &mut c.hits),
        ),
        (Fetched::Complete, &part, mismatched, failed),
        (Fetched::Missing, &none, Outcome::Miss, answered),
        (
            Fetched::Pressure(pressure),
            &none,
            Outcome::Refused,
            one(|c| &mut c.refused),
        ),
        (
            Fetched::Incomplete(pressure),
            &whole,
            Outcome::Error,
            failed,
        ),
        (Fetched::Incomplete(pressure), &part, Outcome::Error, failed),
        (Fetched::Incomplete(pressure), &other, mismatched, failed),
        (Fetched::Incomplete(pressure), &long, mismatched, failed),
        (
            Fetched::Incomplete(pressure),
            &split,
            Outcome::Error,
            failed,
        ),
        (
            Fetched::Failed(Status::TimedOut),
            &none,
            Outcome::Error,
            failed,
        ),
    ] {
        assert_eq!(fetched(end, handed), outcome, "{end:?}");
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
        assert_eq!(uploaded(end, false), outcome, "{end:?}");
        assert_eq!(uploaded(end, true), Outcome::Error, "{end:?} read late");
        assert_eq!(counted(Op::Fill, outcome), count, "{end:?}");
    }
}
