//! The client of a tenure's owner over the simulated rig: the run of a tenure that the front's cases share, requests past
//! their deadline, an owner that is unheard, eight large fills at once, a stop with a get's data in the link, and what each
//! end of a request reads as.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::cell::ops::{Class, Op, Outcome, Request, content, key_bytes};
use super::super::cell::owner::{Cut, Shape};
use super::super::cell::sim::Sim;
use super::super::gated::owner::boot_ticks;
use super::super::io2::tenure::Counted;
use super::client::{
    Flight, Handed, Memory, Objects, TapeClient, config, fetched, offers, places, prepares,
    uploaded, waits,
};
use super::sizing::{Plan, RECORD};
use super::sizing_tests::small;
use super::tenure::{TICKS, Turn, tenure};
use super::tenure_tests::{WAIT, doubled};
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::net::link::{Faults, Net};
use crate::net::{
    Caps, FRAGMENT_LEN, GetRefused, HEADER_LEN, Header, KIND_AT, Kind, MAX_DATAGRAM,
    Outcome as Fetched, OwnerConfig, PrepareRefused, PutConfig, PutRefused, Status, SupplyRefused,
    UploadOutcome, parse,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::{Crc32c, EXTENT_PAYLOAD, PoolKind};

/// The tape's seed of these cases.
pub(super) const SEED: u64 = 5;
/// The longest wait of the owner that a fixture's endpoint gives, in microseconds. The first case below holds the plan's
/// to it.
pub(super) const WAIT_US: u64 = 30_000_000;
/// The cut of a list that holds a class which no flight is started under.
const UNFIT: &str = "client: a class has no body, is under 8 bytes or passes one extent's payload";
/// The metadata and the body of the workload's four classes.
const SIZES: [(usize, usize); 4] = [(48, 8192), (48, 15_743), (48, 241_011), (0, 8076)];

/// A shape of `keys` keys in turn of the workload's four classes, with the keys of each class.
pub(super) fn mixed(keys: u64) -> (Shape, Vec<u64>) {
    let residents = (0..4).map(|class| keys / 4 + u64::from(class < keys % 4));
    (small(keys, &SIZES, RECORD).unwrap(), residents.collect())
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

/// A plan of a tenure beside the shape that it was made of, since a plan gives no reading of its shape.
pub(super) struct Planned {
    pub(super) shape: Shape,
    pub(super) plan: Plan,
}

/// The plan of a tenure for the keys of `shape`, `residents` of them of each class, and as many fills again.
pub(super) fn planned((shape, residents): &(Shape, Vec<u64>)) -> Planned {
    let fills = shape.keys.checked_mul(2).expect("twice the keys");
    Planned {
        shape: shape.clone(),
        plan: Plan::new(shape, residents, fills, 32).unwrap(),
    }
}

/// The endpoint that a tenure of `planned` gives its owner: the plan's, over the response buffers of the shape's own arena,
/// as the tenure asks it.
pub(super) fn endpoint(planned: &Planned) -> OwnerConfig {
    let pools = planned.shape.pools().unwrap();
    let responses = pools.pool(PoolKind::ReadResponse).count;
    planned.plan.endpoint(responses).unwrap()
}

/// Hands `case` a client of the endpoint `owner` over a link of its own, at whose far end no owner stands, so its session
/// never opens.
pub(super) fn unheard(owner: &OwnerConfig, case: &mut dyn FnMut(&mut TapeClient<'_>)) {
    let memory = Memory::new(owner).unwrap();
    let pool = memory.pool().unwrap();
    let links = [Default::default(); 2];
    let (near, _far, net) = crate::net::link::network(64, MAX_DATAGRAM, 21, links);
    let mut client = TapeClient::new((&memory, &pool), (near, net)).unwrap();
    case(&mut client);
}

/// Runs a tenure of the plan that [`planned`] makes of `sized` over the simulated rig, and has `watch` run in both calls
/// of each turn until it answers true. The tenure then ends clean.
///
/// # Panics
///
/// Where `watch` has not answered true, or the tenure has not returned, [`WAIT`] behind the first turn, an answer of a call
/// that ends behind that bound among them, or the tenure ends otherwise.
pub(super) fn watched(sized: &(Shape, Vec<u64>), watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool) {
    watched_on(sized, &mut |_| {}, watch);
}

/// [`watched`] over a rig that `change` is handed ahead of the tenure.
pub(super) fn watched_on(
    sized: &(Shape, Vec<u64>),
    change: &mut dyn FnMut(&mut Sim<'_>),
    watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool,
) {
    watched_over(&planned(sized), change, watch);
}

/// [`watched_on`] over a plan that the case made.
pub(super) fn watched_over(
    plan: &Planned,
    change: &mut dyn FnMut(&mut Sim<'_>),
    watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool,
) {
    passes_within(WAIT, plan, change, watch);
}

/// [`watched_over`] under `bound` in the place of [`WAIT`].
fn passes_within(
    bound: Duration,
    plan: &Planned,
    change: &mut dyn FnMut(&mut Sim<'_>),
    watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool,
) {
    let ended = watched_within(bound, plan, change, watch);
    assert_eq!(ended, (Ok(Exit::Stopped), true));
}

/// The end of a tenure of `plan` that is stopped once `watch` answers true, or else at `bound` behind the first turn, and
/// whether `watch` answered true and the tenure then returned within the bound. The bound is read behind each call, and a
/// call that ends past it is the last one, whatever it answers: a turn holds two calls, and the tenure reads the stop behind
/// both. It is read again behind the tenure's return, with the stop of the driver and the end of the store lane ahead of it.
/// Nothing interrupts a call or a teardown that runs past the bound.
pub(super) fn watched_within(
    bound: Duration,
    planned: &Planned,
    change: &mut dyn FnMut(&mut Sim<'_>),
    watch: &mut dyn FnMut(&Turn<'_, '_>) -> bool,
) -> (Result<Exit, Cut>, bool) {
    let setup = owner_setup();
    let (shape, plan) = (&planned.shape, &planned.plan);
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    change(&mut rig);
    let (stop, mut done, mut late) = (AtomicBool::new(false), false, false);
    let mut serving = None;
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (plan, records), &stop, &mut |turn| {
        let since = serving.get_or_insert_with(Instant::now);
        if !done && !late {
            let answered = watch(turn);
            late = since.elapsed() > bound;
            done = answered && !late;
        }
        stop.store(done || late, Ordering::Release);
    });
    late |= serving.is_some_and(|since| since.elapsed() > bound);
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    (ended, done && !late)
}

/// A reading of the boot clock that comes behind 400 ms. The next one on this thread is the boot clock's own again.
fn slow_ticks() -> Option<u64> {
    TICKS.set(boot_ticks);
    std::thread::sleep(Duration::from_millis(400));
    boot_ticks()
}

/// A run whose bound has passed is no pass, whatever its watch answers behind it. Under a bound of no time each call ends
/// past it. A watch that answers true in the second call of the first turn alone, behind a first call that passed the bound,
/// is not asked there again, and one that answers true in its first call answers too late. Under a bound of 300 ms a watch
/// answers true at once, and the next reading of the tenure's clock takes 400 ms: the answer is in time and the tenure's
/// return is not.
///
/// The runner that every case goes through then fails the case, though the tenure stopped clean: its words hold the clean
/// stop and the run's late end.
#[test]
fn a_run_whose_bound_passed_is_no_pass_whatever_its_watch_answers_then() {
    let plan = planned(&mixed(4));
    let in_time = Duration::from_millis(300);
    for (bound, answers_at) in [(Duration::ZERO, 2), (Duration::ZERO, 1), (in_time, 1)] {
        let calls = Cell::new(0);
        let watch = &mut |_: &Turn<'_, '_>| {
            match bound == in_time {
                true => TICKS.set(slow_ticks),
                false => std::thread::sleep(Duration::from_millis(1)),
            }
            calls.set(calls.get() + 1);
            calls.get() >= answers_at
        };
        let ended = watched_within(bound, &plan, &mut |_| {}, watch);
        assert_eq!((ended, calls.take()), ((Ok(Exit::Stopped), false), 1));
        let run = || passes_within(bound, &plan, &mut |_| {}, watch);
        let failed = catch_unwind(AssertUnwindSafe(run)).expect_err("a pass behind the bound");
        let why = failed.downcast_ref::<String>().expect("the runner's words");
        assert!(why.contains("(Ok(Stopped), false)"), "{why}");
        assert_eq!(calls.get(), 1);
    }
}

/// Hands `case` a client whose session stands, the reading of its last turn and the objects of `mixed(4)`. It runs in one
/// call of the watch under a clock that it sets, so the owner answers nothing meanwhile.
pub(super) fn standing(case: &mut dyn FnMut(&mut TapeClient<'_>, u64, Objects<'_>)) {
    standing_over(&planned(&mixed(4)), case);
}

/// [`standing`] over a plan that the case made, with the objects of that plan's classes.
pub(super) fn standing_over(
    plan: &Planned,
    case: &mut dyn FnMut(&mut TapeClient<'_>, u64, Objects<'_>),
) {
    let objects = Objects {
        seed: SEED,
        classes: &plan.shape.classes,
    };
    watched_over(plan, &mut |_| {}, &mut |turn| {
        let client = &mut *turn.client.borrow_mut();
        let at = client.read(&mut || Some(now_us())).unwrap();
        let end = &mut |_, _, _| Ok(());
        client.turn(&mut || Some(at), end).unwrap();
        if client.ready() {
            case(client, at, objects);
        }
        client.ready()
    });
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
/// The deadline is the longest that the owner's endpoint keeps a request, as the plan of the tenure gives it. The slots
/// are the client's own, two more than its places for PUTs, however many the owner's session has beside them. The
/// wave's first turn sends as many of its requests as the client has slots and room in its batch.
#[test]
fn a_request_past_its_deadline_ends_failed_and_frees_its_slot() {
    let sized = mixed(32);
    let endpoint = endpoint(&planned(&sized));
    let places = places(&endpoint);
    assert_eq!((endpoint.serve.max_wait_us, places), (WAIT_US, 8));
    let wide = OwnerConfig {
        caps: Caps {
            slots: 65_536,
            ..endpoint.caps
        },
        ..endpoint
    };
    let slots = config(&endpoint, places).unwrap().caps.slots;
    assert_eq!(slots, places + 2);
    assert_eq!(config(&wide, places).unwrap().caps.slots, slots);
    let (count, first) = (slots as usize + 2, slots.min(endpoint.batch) as usize);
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
        assert_eq!(stands, (count, slots as usize, first), "{op:?}");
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

/// The client holds its requests to the longest wait of its own owner's endpoint. Over an endpoint whose wait is 7 s, a fill
/// and a get that no owner answers stand a microsecond ahead of 7 s behind their start and end failed in the turn that
/// opens there. The client of this arm stands over a link of its own with no owner behind it, since a fixture's plan gives a
/// case no other wait than its own: its session never opens, so each turn up to the deadline is the cut of a request ahead
/// of the session, and no frame of either request leaves. The product's client is given the resends of a
/// fill's control frame for the same wait, one each 3 ms, and none at the wait's end, where the deadline comes first.
/// The client counts the resends in 32 bits, so the longest wait that it is made for is one of 4,294,967,295 resends and
/// the 3 ms behind the last one. A longer one is refused: a count cut to those bits would be 0 there, and each fill would
/// end at its first resend.
#[test]
fn a_request_is_held_to_the_longest_wait_of_its_own_owner_s_endpoint() {
    const OTHER_US: u64 = 7_000_000;
    let sized = mixed(4);
    let endpoint = endpoint(&planned(&sized));
    let waiting = |wait_us| {
        let mut endpoint = endpoint;
        endpoint.serve.max_wait_us = wait_us;
        endpoint
    };
    let resends = |wait_us| {
        let configured = config(&waiting(wait_us), places(&endpoint));
        configured.map(|configured| configured.upload.attempts)
    };
    assert_eq!(resends(12_884_901_888_000), Ok(4_294_967_295));
    let why = Cut::new("client: 12884901888001 us of resends of a fill");
    assert_eq!(resends(12_884_901_888_001), Err(why));
    assert_eq!(resends(OTHER_US), Ok(2_333));
    assert_eq!(resends(9_000), Ok(2));
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    unheard(&waiting(OTHER_US), &mut |client| {
        let (at, mut ends) = (now_us(), Vec::new());
        let ops = [Op::Fill, Op::Get];
        for op in ops {
            client.start((at, at), request(op, 0), objects).unwrap();
        }
        for (behind_us, stand) in [(0, 2), (OTHER_US - 1, 2), (OTHER_US, 0)] {
            let end = &mut |flight: Flight, outcome, end_us: u64| {
                ends.push((flight.request.op, outcome, end_us - at));
                Ok(())
            };
            let turned = client.turn(&mut || Some(at + behind_us), end);
            let refused = Err(Cut::new("client: a request, NoSession"));
            assert_eq!(turned, if stand > 0 { refused } else { Ok(()) });
            assert_eq!(client.in_flight(), stand, "{behind_us} us behind the start");
        }
        assert_eq!(ends, ops.map(|op| (op, Outcome::Error, OTHER_US)));
        let sent = frames(&client.net, 1);
        assert!(sent.iter().all(|frame| frame.kind == Kind::Hello));
    });
}

/// A client whose buffers pass what it can number, or whose window the product's client takes no session with, is refused
/// ahead of any arena. Each slot has 32 source buffers and as many receive boxes as the window has fragments.
/// 2,048 slots take the last of 65,536 source buffers and are configured,
/// and one more is refused. Three slots are configured at the longest window of the wire, 4,096 fragments, and refused at one
/// more, at one whose boxes pass 32 bits, at one whose boxes leave no batch under them, and at a window of none. A client of
/// no slot is refused. So is one whose slots and window are each taken and whose boxes, three, leave no room for its batch
/// in 32 bits, where a batch of one fewer is configured: the refusal is of the sum and of no member.
#[test]
fn a_client_with_more_buffers_than_it_can_number_is_refused_ahead_of_its_arenas() {
    let endpoint = endpoint(&planned(&mixed(4)));
    let refused = |slots: u32, window: u32| {
        let caps = Caps { slots, window };
        config(&OwnerConfig { caps, ..endpoint }, slots.saturating_sub(2)).err()
    };
    let own = endpoint.caps.window;
    for (slots, window) in [(2_048, own), (3, 4_096)] {
        assert_eq!(refused(slots, window), None);
    }
    let windows = [4_097, u32::MAX / 2, u32::MAX / 3, 0];
    for (slots, window) in [(2_049, own), (0, own)]
        .into_iter()
        .chain(windows.map(|window| (3, window)))
    {
        let why = format!("client: the buffers of {slots} slots of {window} fragments");
        assert_eq!(refused(slots, window), Some(Cut::new(why)));
    }
    let batched = |batch: u32| {
        let caps = Caps {
            slots: 3,
            window: 1,
        };
        let owner = OwnerConfig {
            caps,
            batch,
            ..endpoint
        };
        config(&owner, 1).map(|configured| (configured.fetch.boxes, configured.batch))
    };
    assert_eq!(batched(u32::MAX - 3), Ok((3, u32::MAX - 3)));
    let why = Cut::new("client: the buffers of 3 slots of 1 fragments");
    assert_eq!(batched(u32::MAX - 2), Err(why));
}

/// A client's places are its share of the owner's places for PUTs. The endpoint of a fixture's owner counts every PUT as a
/// large one and gives its one client all eight. Where an endpoint sorts its PUTs into two classes, the places are the
/// lesser of the client's two shares, since a fill of either class can come: of eight, 2 small ones beside 6 large ones give
/// 2, 7 beside 1 give 1, and a client with no place of one class has none.
#[test]
fn a_client_s_places_are_its_share_of_the_owner_s_places_for_puts() {
    let endpoint = endpoint(&planned(&mixed(4)));
    let unclassed = (endpoint.put.small_puts, endpoint.put.peer_puts);
    assert_eq!((unclassed, places(&endpoint)), ((0, 8), 8));
    let classed = |peer_small_puts: u32| {
        let put = PutConfig {
            small_puts: 8,
            peer_small_puts,
            ..endpoint.put
        };
        places(&OwnerConfig { put, ..endpoint })
    };
    assert_eq!([2, 7, 8, 0].map(classed), [2, 1, 0, 0]);
}

/// A request that no tape holds starts no flight and is a cut that names it: one of a class that the objects lack, and an
/// invalidation.
#[test]
fn a_request_that_no_tape_holds_starts_no_flight() {
    standing(&mut |client, at, objects| {
        let unnamed = Request {
            class: SIZES.len(),
            ..request(Op::Get, 0)
        };
        for (asked, why) in [
            (unnamed, "client: key 0 names no class"),
            (
                request(Op::Invalidate, 0),
                "client: a tape holds no invalidation",
            ),
        ] {
            let started = client.start((at, at), asked, objects);
            assert_eq!((started, client.in_flight()), (Err(Cut::new(why)), 0));
        }
    });
}

/// A get names a key and no version, so a class whose bytes do not name the version starts no flight. Of 257 versions of a
/// key two share the first byte, so with one byte an object the get of the one hits on the bytes of the other. The client
/// refuses a list that holds such a class, for a get and for a fill, up to seven bytes. It takes eight, as metadata and body
/// together, and no two of the same 257 versions share those. A get and a fill of such a class each start.
#[test]
fn a_class_whose_bytes_do_not_name_their_version_starts_no_flight() {
    let bytes = |version, len| content(SEED, 0, version, len);
    let firsts = (1..=257).map(|version| (bytes(version, 1), version));
    let mut seen = BTreeMap::new();
    let twice = firsts.filter_map(|(first, version)| Some((seen.insert(first, version)?, version)));
    let (loaded, asked) = twice.last().expect("257 versions and 256 bytes");
    let one = Class {
        metadata: 0,
        body: 1,
    };
    let named = Request {
        version: asked,
        class: 0,
        ..request(Op::Get, 0)
    };
    let mut other = Handed::of(SEED, named, one);
    other.take((0, 1), &bytes(loaded, 1));
    let outcome = fetched(Fetched::Complete, &other);
    assert_eq!(outcome, Outcome::Hit, "premise: one byte names no version");
    let words: BTreeSet<_> = (1..=257).map(|version| bytes(version, 8)).collect();
    assert_eq!(words.len(), 257, "premise: eight bytes do");
    standing(&mut |client, at, objects| {
        for (metadata, body, taken) in [(0, 1, 0), (0, 7, 0), (6, 1, 0), (0, 8, 2), (7, 1, 4)] {
            let classes = [Class { metadata, body }];
            let objects = Objects {
                classes: &classes,
                ..objects
            };
            for op in [Op::Get, Op::Fill] {
                let started = client.start((at, at), Request { op, ..named }, objects);
                let refused = Err(Cut::new(UNFIT));
                let expected = if taken > 0 { Ok(()) } else { refused };
                assert_eq!(started, expected, "{op:?} of {classes:?}");
            }
            assert_eq!(client.in_flight(), taken, "{classes:?}");
        }
    });
}

/// Two seeds can give two versions of a key the same bytes, so a client takes the seed of its first flight for its life. The
/// pattern's state is the version against one word of the seed and the key. So version 1 against that word of both seeds is
/// the version whose bytes under the second seed are those of version 1 under the first, to the last one. A get of it would
/// hit on the loaded version 1. No flight starts for it, nor for a fill under the second seed, while a flight of the first
/// one stands and behind the end of each. A flight under the first seed starts as before, and a refused one sets no seed.
#[test]
fn a_flight_under_another_seed_than_the_client_s_first_is_a_cut() {
    const OTHER: u64 = SEED + 1;
    let word = |seed| SplitMix64::new(SplitMix64::new(seed).next_u64()).next_u64();
    let named = Request {
        version: 1 ^ word(SEED) ^ word(OTHER),
        ..request(Op::Get, 0)
    };
    let (metadata, body) = SIZES[0];
    let loaded = content(SEED, 0, 1, metadata + body);
    let mut other = Handed::of(OTHER, named, Class { metadata, body });
    other.take(SIZES[0], &loaded);
    let outcome = fetched(Fetched::Complete, &other);
    let collides = (named.version != 1, outcome);
    assert_eq!(collides, (true, Outcome::Hit), "premise: one object of two");
    standing(&mut |client, at, objects| {
        let under = Objects {
            seed: OTHER,
            ..objects
        };
        let unnamed = Request { class: 4, ..named };
        client.start((at, at), unnamed, under).unwrap_err();
        let refused = |client: &mut TapeClient<'_>, at, stand| {
            for op in [Op::Get, Op::Fill] {
                let started = client.start((at, at), Request { op, ..named }, under);
                let why = "client: key 0 under seed 6 and not the client's 5";
                assert_eq!((started, client.in_flight()), (Err(Cut::new(why)), stand));
            }
        };
        client
            .start((at, at), request(Op::Fill, 0), objects)
            .unwrap();
        refused(client, at, 1);
        client
            .start((at, at), request(Op::Get, 1), objects)
            .unwrap();
        let (at, end) = (at + WAIT_US, &mut |_, _, _| Ok(()));
        client.turn(&mut || Some(at), end).unwrap();
        refused(client, at, 0);
    });
}

/// A start is a reading of the client's clock: one below the client's last reading is a cut that starts nothing, and one
/// ahead of it is the last reading from then on. So a flight that is given up before the client took it ends at the reading of
/// its start and not ahead of it.
#[test]
fn a_start_is_a_reading_of_the_client_s_clock() {
    standing(&mut |client, at, objects| {
        let back = client.start((at, at - 1), request(Op::Get, 0), objects);
        assert_eq!((back, client.in_flight()), (Err(Cut::new("clock")), 0));
        let start = at + 5;
        client
            .start((at, start), request(Op::Get, 0), objects)
            .unwrap();
        client.withdraw();
        let mut ends = Vec::new();
        let end = &mut |flight: Flight, outcome, end_us| {
            ends.push((flight.start_us, outcome, end_us));
            Ok(())
        };
        client.turn(&mut || Some(at + 9), end).unwrap();
        assert_eq!(ends, [(start, Outcome::Error, start)]);
    });
}

/// Each turn whose poll finds the link failed is a cut that names the link's error, and the flight that stands stays the
/// client's. Once the link carries again, a turn goes on.
#[test]
fn a_turn_over_a_link_that_failed_is_a_cut() {
    standing(&mut |client, at, objects| {
        client
            .start((at, at), request(Op::Get, 0), objects)
            .unwrap();
        let failing = Faults {
            error: 100,
            ..Faults::default()
        };
        let named = format!("client: the link failed, {:?}", Some(libc::EIO));
        for (faults, turned) in [
            (failing, Err(Cut::new(&named))),
            (failing, Err(Cut::new(&named))),
            (Faults::default(), Ok(())),
        ] {
            client.net.borrow_mut().set_faults(0, faults);
            let end = &mut |_, outcome, _| panic!("the get ended {outcome:?}");
            assert_eq!(client.turn(&mut || Some(at), end), turned);
            assert_eq!(client.in_flight(), 1);
        }
    });
}

/// The opening of a session that the owner answers nothing sends its first frame 51 times, 20 ms apart, and has failed 20 ms
/// behind the last one. Each turn from there on is a cut, also once the owner's answer to the last of those frames stands in
/// the link: no such turn takes the answer, sends a CONFIRM or opens the session.
#[test]
fn a_session_that_does_not_open_is_a_cut_behind_its_fiftieth_resend() {
    let mut begun = None;
    watched(&mixed(4), &mut |turn| {
        let client = &mut *turn.client.borrow_mut();
        let failed = Err(Cut::new("client: no session"));
        let end = &mut |_, _, _| Ok(());
        let Some((at, last)) = begun else {
            let at = now_us();
            for sent in 0..53 {
                let turned = client.turn(&mut || Some(at + sent * 20_000), end);
                let expected = if sent > 50 { failed.clone() } else { Ok(()) };
                assert_eq!(turned, expected, "{sent}");
            }
            let sent = frames(&client.net, 1);
            let hellos = sent.iter().filter(|frame| frame.kind == Kind::Hello);
            assert_eq!((hellos.count(), sent.len()), (51, 51));
            begun = Some((at, sent[50].sequence));
            return false;
        };
        // An answer holds the sequence of the frame that it answers.
        let answers = frames(&client.net, 0);
        if answers.last().is_none_or(|frame| frame.sequence != last) {
            return false;
        }
        assert!(answers.iter().all(|frame| frame.kind == Kind::Challenge));
        for turn in 53..56 {
            let turned = client.turn(&mut || Some(at + turn * 20_000), end);
            assert_eq!(
                turned, failed,
                "a turn with the owner's answers in the link"
            );
        }
        let stand = (frames(&client.net, 0).len(), frames(&client.net, 1).len());
        assert_eq!(stand, (answers.len(), 0), "an answer taken, a frame sent");
        assert!(!client.ready());
        true
    });
}

/// A fill is acknowledged although its owner is unheard until the fill's 22nd BEGIN has left: every frame toward the
/// client is dropped until then, and twenty resends would have ended the fill behind its 21st. Its `PutResult` frame is
/// read in a turn whose two readings stand a microsecond ahead of its deadline. The fill behind it ends failed although the
/// owner published it: the turn that reads its `PutResult` opens a microsecond ahead of its deadline too, and the reading
/// that ends it stands at the deadline. Each of the two ends comes from a turn that took the fill's own `PutResult`: the
/// frame stands in the link ahead of that turn and no more behind it, and the end is handed the turn's second reading. So
/// a client that ends a fill at the deadline with the frame unread, for another cause, fails the case. A fill that the owner
/// refuses, as it does ahead of its log's opening, is sent again behind the refusal that the client hands over. Each fill that
/// was started has one end, a refused one among them, and has no second one in the turn of the first, in a later fill's time
/// or in the three turns behind the last end.
#[test]
fn a_fill_outlasts_a_silent_owner_and_an_acknowledgment_read_past_its_deadline_is_no_success() {
    let sized = mixed(2);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (mut ahead_us, mut begun_us, mut begins) = (0, 0, 0);
    let (mut asked, mut ends) = (None, Vec::new());
    // The number of each fill goes with it as its intended time.
    let (mut started, mut open, mut idle) = (0, None, 0);
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let key = ends.len() as u64;
        let mut readings = [now_us() + ahead_us; 2];
        idle += u32::from(ends.len() == 2);
        if client.ready() && client.in_flight() == 0 && idle == 0 {
            assert_eq!(open, None, "a fill that left with no end");
            (begun_us, begins, asked) = (readings[0], 0, None);
            (started, open) = (started + 1, Some(started + 1));
            let begin = (started, begun_us);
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
        let stood = stands && frames(&client.net, 0).iter().any(published);
        if stood {
            let last = begun_us + WAIT_US - 1;
            let ahead = (last + key).checked_sub(readings[0]);
            ahead_us += ahead.expect("the host ran past the fill's deadline ahead of its answer");
            readings = [last, last + key];
        }
        let mut ended = Vec::new();
        let end = &mut |flight: Flight, outcome, end_us: u64| {
            let fill = Some(flight.intended_us);
            assert_eq!(open.take(), fill, "a second end, {outcome:?}");
            if outcome != Outcome::Refused {
                ended.push((flight.request.key, outcome, end_us - begun_us));
            }
            Ok(())
        };
        let mut readings = readings.into_iter();
        client.turn(&mut || readings.next(), end).unwrap();
        let taken = stood && !frames(&client.net, 0).iter().any(published);
        let ended = ended.into_iter();
        ends.extend(ended.map(|(key, outcome, behind_us)| (key, outcome, taken, behind_us)));
        let sent = frames(&client.net, 1).into_iter();
        let sent = sent.filter(|frame| frame.kind == Kind::PutBegin);
        let begun: Vec<_> = sent.map(|frame| frame.request).collect();
        asked = begun.last().copied().or(asked);
        // The owner takes the frames of both calls behind the second one, so each stands in the link there once.
        begins += if turn.behind { begun.len() } else { 0 };
        idle == 3
    });
    let in_time = (0, Outcome::Acked, true, WAIT_US - 1);
    let late = (1, Outcome::Error, true, WAIT_US);
    assert_eq!(ends, [in_time, late]);
}

/// Whether an end that a turn hands out of one of two fills is that fill's own. `asked` holds the wire ID of each BEGIN that
/// the link showed toward the owner, with its key, and `stood` the wire ID and the kind of each `PutResult` and `PutError`
/// that stood in the link toward the client ahead of the turn. An acknowledgment is a fill's own where the `PutResult` of
/// its one request stood there, and a refusal where the `PutError` of that request did. No other end is.
///
/// # Errors
///
/// The text names a key with no request of its own, an end that is neither an acknowledgment nor a refusal, or the frame
/// that did not stand.
fn own_end(
    asked: &BTreeMap<u64, [u8; 32]>,
    stood: &[(u64, Kind)],
    key: u64,
    outcome: Outcome,
) -> Result<(), String> {
    let named = key_bytes(key);
    let mut ids = asked.iter().filter(|(_, asked)| **asked == named);
    let (Some((&id, _)), None) = (ids.next(), ids.next()) else {
        return Err(format!("key {key} has not the one request of its own"));
    };
    let kind = match outcome {
        Outcome::Acked => Kind::PutResult,
        Outcome::Refused => Kind::PutError,
        other => return Err(format!("key {key} ended {other:?}")),
    };
    match stood.contains(&(id, kind)) {
        true => Ok(()),
        false => Err(format!(
            "key {key} ended {outcome:?} with no {kind:?} of its request {id} among {stood:?}"
        )),
    }
}

/// Hands `case` a client with two fills in flight, of keys 3 and 7, whose `PutResult` frames both stand in the link unread,
/// one of each fill by the wire IDs of their BEGINs, and the fills' common deadline. The two are of one fragment and leave
/// together, so the client takes no turn while one of the frames stands alone. The two frames answer the two fills one to
/// one: each key has one wire ID, by a BEGIN of this attempt's version, and the `PutResult` of that ID stands. A fill that
/// left under another key or version fails the case. Where the owner refuses one, as it does ahead
/// of its log's opening, or answers apart, both are sent again under a next version, once each has had its one end. That end
/// is the fill's own ([`own_end`]): any other fails the case.
fn two_results(case: &mut dyn FnMut(&mut TapeClient<'_>, u64, Objects<'_>)) {
    let sized = mixed(8);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (mut begun_us, mut version, mut waits) = (0, 0, 0);
    let (mut open, mut asked) = (BTreeSet::new(), BTreeMap::new());
    watched(&sized, &mut |turn| {
        let client = &mut *turn.client.borrow_mut();
        let now = now_us();
        if client.ready() && client.in_flight() == 0 {
            assert!(open.is_empty(), "fills that left with no end: {open:?}");
            (begun_us, version, waits) = (now, version + 1, 0);
            asked.clear();
            for key in [3, 7] {
                let fill = Request {
                    version,
                    ..request(Op::Fill, key)
                };
                client.start((now, now), fill, objects).unwrap();
                open.insert(key);
            }
        }
        let stand = frames(&client.net, 0).into_iter();
        let ends = stand.filter(|frame| matches!(frame.kind, Kind::PutResult | Kind::PutError));
        let ends = ends.filter(|frame| asked.contains_key(&frame.request));
        let stood: Vec<(u64, Kind)> = ends.map(|frame| (frame.request, frame.kind)).collect();
        let results = stood.iter().filter(|(_, kind)| *kind == Kind::PutResult);
        let results: BTreeSet<u64> = results.map(|(id, _)| *id).collect();
        if open.len() == 2 && results.len() == 2 {
            for key in [3, 7] {
                own_end(&asked, &stood, key, Outcome::Acked).unwrap();
            }
            case(client, begun_us + WAIT_US, objects);
            return true;
        }
        if open.len() == 2 && results.len() == 1 && waits < 1_000 {
            waits += 1;
            return false;
        }
        let end = &mut |flight: Flight, outcome, _| {
            let key = flight.request.key;
            assert!(open.remove(&key), "a second end");
            own_end(&asked, &stood, key, outcome).unwrap();
            Ok(())
        };
        client.turn(&mut || Some(now), end).unwrap();
        // A BEGIN names its fill's version, so each wire ID here is of a fill of this attempt.
        let sent = frames(&client.net, 1).into_iter();
        let sent = sent.filter(|frame| frame.kind == Kind::PutBegin && frame.offset == version);
        asked.extend(sent.map(|frame| (frame.request, frame.key)));
        false
    });
}

/// The helper of the two fills takes an end for the frame of the fill's own request alone. The link showed the BEGIN of the
/// fill of key 3 under one wire ID and that of key 7 under another. Where the result of key 3 alone stood ahead of a turn,
/// an acknowledgment of key 3 is its own. One of key 7 is not, though a result stood, and neither is a refusal of either
/// key, since no `PutError` stood. Where the refusal of key 7 stood beside that result, a refusal of key 7 is its own, and
/// an acknowledgment of it and a refusal of key 3 are not. An end that is neither kind, and one of a key that no BEGIN
/// named, are no fill's own.
#[test]
fn an_end_of_one_of_two_fills_is_taken_for_the_frame_of_its_own_request_alone() {
    let asked = BTreeMap::from([(11, key_bytes(3)), (12, key_bytes(7))]);
    let result_of_3 = [(11, Kind::PutResult)];
    assert_eq!(own_end(&asked, &result_of_3, 3, Outcome::Acked), Ok(()));
    for (key, outcome) in [
        (7, Outcome::Acked),
        (3, Outcome::Refused),
        (7, Outcome::Refused),
    ] {
        let taken = own_end(&asked, &result_of_3, key, outcome);
        assert!(
            taken.is_err(),
            "key {key} {outcome:?} on the result of key 3"
        );
    }
    let refusal_of_7 = [(11, Kind::PutResult), (12, Kind::PutError)];
    assert_eq!(own_end(&asked, &refusal_of_7, 7, Outcome::Refused), Ok(()));
    for (key, outcome) in [
        (7, Outcome::Acked),
        (3, Outcome::Refused),
        (3, Outcome::Error),
        (5, Outcome::Acked),
    ] {
        let taken = own_end(&asked, &refusal_of_7, key, outcome);
        assert!(
            taken.is_err(),
            "key {key} {outcome:?} beside a refusal of key 7"
        );
    }
}

/// One poll reads the acknowledgments of two fills, both a microsecond ahead of their deadline, and the caller cuts the turn
/// at the first end. The second end keeps the poll's own reading: the next turn, which opens behind the deadline, hands it
/// out as acknowledged and with that reading, and not as a fill whose end came late.
#[test]
fn an_end_that_a_cut_left_keeps_the_reading_of_the_poll_that_read_it() {
    two_results(&mut |client, deadline, _| {
        let mut ends = Vec::new();
        for (readings, cuts) in [
            ([deadline - 2, deadline - 1], true),
            ([deadline + 5; 2], false),
        ] {
            let cut = || Err(Cut::new("the caller's own"));
            let end = &mut |flight: Flight, outcome, end_us| {
                ends.push((flight.request.key, outcome, end_us));
                if cuts { cut() } else { Ok(()) }
            };
            let mut readings = readings.into_iter();
            let turned = client.turn(&mut || readings.next(), end);
            assert_eq!(turned, if cuts { cut() } else { Ok(()) });
            assert_eq!(client.in_flight(), usize::from(cuts));
        }
        assert_eq!(ends, [3, 7].map(|key| (key, Outcome::Acked, deadline - 1)));
    });
}

/// A poll takes its batch from the link and then sends, so a send of it can fail behind the answers that it read. Here one
/// poll reads the acknowledgments of two fills a microsecond ahead of their deadline, and the frame of a get that was started
/// meanwhile fails at the link. The turn is a cut that names the link's error and hands nothing out. The next turn, which
/// opens behind the deadline over a link that carries again, hands both fills out as acknowledged, each at the reading behind
/// the poll that read it, and not as fills whose end came late.
#[test]
fn an_end_that_a_poll_read_ahead_of_its_failed_send_keeps_the_reading_of_that_poll() {
    two_results(&mut |client, deadline, objects| {
        let begin = (deadline - 2, deadline - 2);
        client.start(begin, request(Op::Get, 0), objects).unwrap();
        let failing = Faults {
            error: 100,
            ..Faults::default()
        };
        let why = format!("client: the link failed, {:?}", Some(libc::EIO));
        let mut ends = Vec::new();
        for (faults, readings, turned, stand) in [
            (failing, [deadline - 2, deadline - 1], Err(Cut::new(why)), 3),
            (Faults::default(), [deadline + 5; 2], Ok(()), 1),
        ] {
            client.net.borrow_mut().set_faults(1, faults);
            let end = &mut |flight: Flight, outcome, end_us| {
                ends.push((flight.request.key, outcome, end_us));
                Ok(())
            };
            let mut readings = readings.into_iter();
            assert_eq!(client.turn(&mut || readings.next(), end), turned);
            assert_eq!(client.in_flight(), stand);
        }
        assert_eq!(ends, [3, 7].map(|key| (key, Outcome::Acked, deadline - 1)));
    });
}

/// A turn whose second reading fails has no time for the end that its poll read. That end is an error in the next turn, at
/// the reading that opened the turn which read it: here a get whose miss stood in the link, which would else be a miss at a
/// reading behind which the owner served once more.
#[test]
fn an_end_with_no_reading_behind_its_poll_is_an_error() {
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let now = now_us();
        let stand = frames(&client.net, 0).into_iter();
        if stand.filter(|frame| frame.kind == Kind::Error).count() == 0 {
            if client.ready() && client.in_flight() == 0 {
                client
                    .start((now, now), request(Op::Get, 0), objects)
                    .unwrap();
            }
            let end = &mut |_: Flight, outcome, _| panic!("the get ended {outcome:?}");
            client.turn(&mut || Some(now), end).unwrap();
            return false;
        }
        let mut ends = Vec::new();
        for (readings, turned) in [
            ([Some(now), None], Err(Cut::new("clock"))),
            ([Some(now + 7); 2], Ok(())),
        ] {
            assert_eq!(client.in_flight(), 1);
            let end = &mut |_: Flight, outcome, end_us| {
                ends.push((outcome, end_us));
                Ok(())
            };
            let mut readings = readings.into_iter();
            assert_eq!(client.turn(&mut || readings.next().flatten(), end), turned);
        }
        assert_eq!(ends, [(Outcome::Error, now)]);
        true
    });
}

/// A get whose last bytes come in a poll that opens a microsecond ahead of its deadline hits, although the reading that
/// ends its sample stands at the deadline. The product's client expires a get by the reading that opens the turn alone, and
/// what it completed there was whole and in time. A client that held a get's end to the deadline, as it holds a fill's,
/// would lose such a hit. The end that the caller is handed is that of the get, at the deadline and not at the reading that
/// opened the turn, and the get's last frame stood in the link ahead of that turn and stands there no more behind it. The
/// fill ahead of the get is sent again behind a refusal that the client hands over, and behind no other end.
#[test]
fn a_get_whose_last_bytes_come_ahead_of_its_deadline_hits_though_its_sample_ends_at_it() {
    let sized = mixed(1);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let (mut next, mut begun_us, mut asked) = (Some(Op::Fill), 0, None);
    let mut ends = Vec::new();
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let mut readings = [now_us(); 2];
        if client.ready() && client.in_flight() == 0 {
            let op = next.take().expect("a request that left with no end");
            begun_us = readings[0];
            let begin = (begun_us, begun_us);
            client.start(begin, request(op, 0), objects).unwrap();
        }
        // The object has two fragments, so one poll reads both of them.
        let last = |frame: &Header| {
            let whole = frame.kind != Kind::Data || frame.index + 1 == frame.count;
            frame.kind == Kind::Data && whole && Some(frame.request) == asked
        };
        let stood = frames(&client.net, 0).iter().any(last);
        if stood {
            let deadline = begun_us + WAIT_US;
            readings = [deadline - 1, deadline];
        }
        let mut ended = Vec::new();
        let end = &mut |flight: Flight, outcome, end_us: u64| {
            match (flight.request.op, outcome) {
                (Op::Fill, Outcome::Acked) => next = Some(Op::Get),
                (Op::Fill, Outcome::Refused) => next = Some(Op::Fill),
                (Op::Fill, other) => panic!("the case's fill ended {other:?}"),
                (op, outcome) => ended.push((op, outcome, end_us - begun_us)),
            }
            Ok(())
        };
        let mut readings = readings.into_iter();
        client.turn(&mut || readings.next(), end).unwrap();
        let taken = stood && !frames(&client.net, 0).iter().any(last);
        ends.extend(ended.into_iter().map(|end| (end, taken)));
        let sent = frames(&client.net, 1).into_iter();
        let gets = sent.filter(|frame| frame.kind == Kind::Get);
        asked = gets.map(|frame| frame.request).next_back().or(asked);
        !ends.is_empty()
    });
    assert_eq!(ends, [((Op::Get, Outcome::Hit, WAIT_US), true)]);
}

/// Eight fills of the largest class, 30 fragments each, all send the fragments of their first grant, a window, while the client
/// hears of no receipt: each receipt is dropped, so no buffer of a fill comes free, and no fill can wait for another one's.
/// Each fill's own fragments are those of its first grant and no other, so none stalls behind another one's.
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
    let window = endpoint(&planned(&sized)).put.window;
    let granted = 8 * window as usize;
    let mut started = None;
    let mut sending = BTreeMap::<_, BTreeSet<u32>>::new();
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let now = started.unwrap_or_else(now_us);
        if client.ready() && started.is_none() {
            started = Some(now);
            for classes in &unfit {
                let refused = Objects { classes, ..objects };
                let refused = client.start((now, now), request(Op::Get, 0), refused);
                let why = Err(Cut::new(UNFIT));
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
        for frame in sent.filter(|frame| frame.kind == Kind::PutData) {
            sending
                .entry(frame.request)
                .or_default()
                .insert(frame.index);
        }
        sending.values().map(BTreeSet::len).sum::<usize>() >= granted
    });
    let grant: BTreeSet<u32> = (0..window).collect();
    assert_eq!(sending.len(), 8, "fills that sent data");
    for (request, sent) in &sending {
        assert_eq!(sent, &grant, "{request:?}");
    }
}

/// A tenure whose watch stops it while a get's data stands in the link, and turns the client no more, still drains and
/// ends clean: the link gives the owner's buffers back at the teardown. [`watched`] asserts the end. The fill ahead of the
/// get is sent again behind a refusal that the client hands over, and behind no other end.
#[test]
fn a_tenure_that_stops_with_a_get_s_data_in_the_link_ends_clean() {
    let sized = mixed(4);
    let objects = Objects {
        seed: SEED,
        classes: &sized.0.classes,
    };
    let mut next = Some(Op::Fill);
    watched(&sized, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        let arrived = frames(&client.net, 0);
        if arrived.iter().any(|frame| frame.kind == Kind::Data) {
            assert!(client.net.borrow().nic_held() > 0, "no buffer is held");
            return true;
        }
        let now = now_us();
        if client.ready() && client.in_flight() == 0 {
            let op = next.take().expect("a request that left with no end");
            client.start((now, now), request(op, 2), objects).unwrap();
        }
        let end = &mut |flight: Flight, outcome, _| {
            next = match (flight.request.op, outcome) {
                (Op::Fill, Outcome::Acked) => Some(Op::Get),
                (Op::Fill, Outcome::Refused) => Some(Op::Fill),
                other => panic!("{other:?} ahead of the data"),
            };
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
        assert_eq!(outcome, Outcome::Mismatched, "byte {at}");
    }
    let long = content(SEED, 2, 1, LARGEST.staged() + 1);
    for other in [&bytes[..bytes.len() - 1], &long] {
        assert_eq!(complete(&handed(other)), Outcome::Mismatched);
    }
    let mut split = Handed::of(SEED, request(Op::Get, 2), LARGEST);
    split.take((0, LARGEST.staged()), &bytes);
    assert_eq!(complete(&split), Outcome::Mismatched);
}

/// What a turn does behind each refusal of the product's client to take a fill's PREPARE or a fragment. One that passes
/// leaves the fill for a later turn, and an index that is held or receipted, or that is not the one that the last free slot
/// waits for, sends it on to another index. One that no later turn gets past is a cut that names it.
#[test]
fn a_refusal_of_a_fill_s_prepare_or_fragment_that_does_not_pass_is_a_cut() {
    let cut = |what: &str| Err(Cut::new(format!("client: a fill's {what}")));
    for (answer, taken) in [
        (Ok(()), Ok(true)),
        (Err(PrepareRefused::Phase), Ok(false)),
        (Err(PrepareRefused::Mismatch), cut("PREPARE, Mismatch")),
        (Err(PrepareRefused::Ttl), cut("PREPARE, Ttl")),
    ] {
        assert_eq!(prepares(answer), taken, "{answer:?}");
    }
    for (refused, next) in [
        (SupplyRefused::NotReady, None),
        (SupplyRefused::Slots, None),
        (SupplyRefused::Index, Some(8)),
        (SupplyRefused::Prefix(3), Some(3)),
        (SupplyRefused::Prefix(7), None),
    ] {
        assert_eq!(offers(refused, 7), Ok(next), "{refused:?}");
    }
    let length = offers(SupplyRefused::Length, 7).expect_err("a fragment of another length");
    assert_eq!(length, Cut::new("client: a fill's fragment, Length"));
}

/// A refusal for want of room leaves its flight for a later turn only while other requests hold each slot of the client.
/// With a slot free it is a cut that names it, with no request held and with one short of all: the client's wire IDs are spent
/// for its life, which no end of a request changes. So a get beside a fill that took the last one does not stand in silence up
/// to their common deadline. No case can bring a client to its last wire ID, since only the module of the product's client can
/// set the first one.
#[test]
fn a_refusal_for_want_of_room_with_a_slot_free_is_a_cut() {
    let refusals: [(&dyn Debug, &str); 3] = [
        (&GetRefused::ReceivePressure, "ReceivePressure"),
        (&GetRefused::RequestPressure, "RequestPressure"),
        (&PutRefused::RequestPressure, "RequestPressure"),
    ];
    for (refused, named) in refusals {
        assert_eq!(waits(refused, (3, 3)), Ok(()), "{named}");
        for held in [0, 1, 2] {
            let why = format!("client: a request, {named} with {held} of 3 slots held");
            assert_eq!(waits(refused, (held, 3)), Err(Cut::new(why)));
        }
    }
}

/// Each end that the product's client reads of a get and of a fill, as the cell's outcome and as the io2 module counts
/// it. A refusal and a failure stand apart, and neither is a success: a get's refusal is the owner's pressure ahead of
/// any byte, and behind handed-out bytes the same status is a failure. A get that handed out other bytes than the
/// object's, or more than its last one, is counted with the failed gets, whatever ended it. The split counts for a complete
/// get alone. A fill is refused by the six statuses that can pass, and any other status is a failure, so a load ends there
/// and does not send such a fill again. A fill whose end is read at its deadline or behind it failed, whatever the end: a
/// refusal among them.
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
    let mismatched = Outcome::Mismatched;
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
        (Fetched::Missing, &other, mismatched, failed),
        (Fetched::Pressure(pressure), &other, mismatched, failed),
        (Fetched::Failed(pressure), &long, mismatched, failed),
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
    let refused = one(|c| &mut c.fills_refused);
    let failed = one(|c| &mut c.fills_failed);
    let passing = [
        Status::Contended,
        Status::InProgress,
        Status::LeasePressure,
        Status::ObjectPressure,
        Status::RequestPressure,
        Status::StoragePressure,
    ];
    let statuses: Vec<Status> = (0..=64).filter_map(Status::from_wire).collect();
    assert!(statuses.len() >= 28, "{statuses:?}");
    let statuses = statuses.into_iter().map(|status| {
        let (outcome, count) = match passing.contains(&status) {
            true => (Outcome::Refused, refused),
            false => (Outcome::Error, failed),
        };
        (UploadOutcome::Failed(status), outcome, count)
    });
    for (end, outcome, count) in statuses.chain([
        (UploadOutcome::Published, Outcome::Acked, answered),
        (UploadOutcome::Unknown, Outcome::Error, failed),
        (UploadOutcome::NotStarted, Outcome::Error, failed),
    ]) {
        assert_eq!(uploaded(end, false), outcome, "{end:?}");
        assert_eq!(uploaded(end, true), Outcome::Error, "{end:?} read late");
        assert_eq!(counted(Op::Fill, outcome), count, "{end:?}");
    }
}
