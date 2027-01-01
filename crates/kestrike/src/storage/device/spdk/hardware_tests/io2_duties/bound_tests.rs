//! The bound volume's side of a measured run, with no volume: the plan of its tenure, what its rig brings, and the whole
//! run of both spans over the simulated rig.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::{Value, json};

use super::super::TICK;
use super::super::cell::device::{self, Spdk};
use super::super::cell::inputs::Workload;
use super::super::cell::owner::{CellRig, Cut, ENGINE_BUDGET, Shape};
use super::super::cell::phases;
use super::super::cell::shape::Planner;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::super::cell::tools::sha256_of;
use super::bound::{Asked, Bound, Local, cut_by, most, played, shaped};
use super::client_tests::now_us;
use super::fill::FillLeft;
use super::fill_tests::filled;
use super::hit::Left;
use super::passes::Flight;
use super::sizing::Plan;
use super::span::Spanned;
use super::span_tests::spanned;
use super::tenure::{Adapter, timed};
use super::tenure_tests::doubled;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::storage::owner_fixture::TestPlatform;

/// The sizes, the rates and the durations of the kind's sealed workload, whose file the start commit's tree does not hold.
fn sealed() -> Value {
    json!({
        "kind": "io2",
        "inputs": [{"path": "a", "sha256": "0".repeat(64)}],
        "sizes": {
            "object_bytes": [8192, 15_743, 241_011, 8076],
            "metadata_bytes": [48, 48, 48, 0],
            "weights": [1, 1, 1, 1],
            "large_object_bytes": 241_011,
            "volume_gib": 64,
            "population_objects": 600_000,
            "keys": "uniform",
        },
        "rates": {
            "concurrency": 8,
            "requests_per_second": 1000,
            "miss_share": 0.05,
            "raw_flush": false,
        },
        "durations": {
            "steady_s": 300,
            "saturation_s": 60,
            "restart_span_s": 60,
            "refill_cap_s": 1800,
        },
        "seeds": [1, 2, 3, 4, 5],
    })
}

/// The text of the sealed workload with each member of `changed`, by its group and its name, in the place of its own.
fn text(changed: &[(&str, &str, u64)]) -> String {
    let mut whole = sealed();
    for (group, member, value) in changed {
        assert!(whole[group][member].is_u64(), "{group}.{member}");
        whole[group][member] = json!(value);
    }
    whole.to_string()
}

fn workload(text: &str) -> Workload {
    Workload::parse(text.as_bytes()).unwrap()
}

/// The time between two unit writes of a pass over the simulated rig, under which a pass of the small workload lasts five
/// seconds.
pub(super) const PACE_NS: u64 = 1_250_000_000;

/// The name of the run that [`small`] is planned for.
pub(super) const RUN: &str = "made-run-1";
/// The population of [`small`].
const KEYS: u64 = 130;

/// The workload file of [`small`], which the header of its tape names by its digest.
pub(super) fn small_text() -> String {
    text(&[
        ("sizes", "population_objects", KEYS),
        ("rates", "requests_per_second", 50),
        ("durations", "steady_s", 11),
    ])
}

/// A workload of 130 objects whose steady span is 11 seconds at 50 requests a second, planned on 64 MiB, and its tape.
/// The open section reads the keys in turn, and ten rows of each 140 name a new key that is none of the population. The
/// tape's other sections hold the least that its form admits.
pub(super) fn small() -> (phases::Plan, Tape) {
    let limit_us = now_us() + 90_000_000;
    let plan = workload(&small_text()).plan(RUN, 64 << 20, limit_us);
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"io2\",\"seed\":5,\"workload_sha256\":\"{}\"}}\n",
        sha256_of(small_text().as_bytes())
    );
    writeln!(text, "{{\"section\":\"load\",\"rows\":{KEYS}}}").unwrap();
    for key in 0..KEYS {
        writeln!(text, "[null,\"fill\",{key},{},1]", key % 4).unwrap();
    }
    text.push_str("{\"section\":\"open\",\"rows\":550,\"rate\":50}\n");
    let mut absent = KEYS..;
    for nth in 0..550 {
        let key = nth * 37 % (KEYS + 10);
        let key = match key < KEYS {
            true => key,
            false => absent.next().unwrap(),
        };
        writeln!(text, "[{},\"get\",{key},{},1]", nth * 20_000, key % 4).unwrap();
    }
    writeln!(text, "{{\"section\":\"saturation\",\"rows\":{KEYS}}}").unwrap();
    for key in 0..KEYS {
        writeln!(text, "[null,\"get\",{key},{},1]", key % 4).unwrap();
    }
    (plan, Tape::parse(&text).unwrap())
}

/// Plays both spans of `asked` over the simulated rig, under a host-local record that the module wrote itself.
pub(super) fn over_the_rig(asked: &Asked<'_>) -> (Left, FillLeft) {
    let setup = owner_setup();
    let host = owner_records(&setup).host;
    let pair = Adapter::<Sim<'_>>::pair(&doubled());
    std::fs::remove_file(setup.state.join("authority")).unwrap();
    let local = Local::written(&setup.lock, pair).unwrap();
    let arena = asked.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &asked.shape);
    let records = local.records(&setup.lock, host);
    let clock = &mut || Some(now_us());
    let both = played(&mut rig, &doubled(), records, asked, clock).unwrap();
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    both
}

/// The bound volume's rig carries the tenure of the sealed workload: the stand's arena holds the plan's pools and the
/// reservation's buffers, the attach runs dry over them inside the stand's budget, and the gated owner's limits pass the
/// tenure's bounds. The plan holds each object of the population and the 15,000 or so that the misses of 300,000 steady
/// rows add, and no plan holds one pass more. The tenure registers the key by which the cell clears the volume's
/// reservation behind each run of the kind.
#[test]
fn the_stand_s_arena_and_the_gated_limits_carry_the_plan_of_the_most_passes() {
    let cell = workload(&text(&[])).plan("a-run", 64 << 30, 0);
    let keys = 615_000;
    let shape = Shape {
        keys,
        ..shaped(&cell).unwrap()
    };
    let residents = [keys / 4; 4];
    let plan = most(|passes| Plan::new(&shape, &residents, keys, passes)).unwrap();
    let slots = plan.layout.slots;
    println!("{slots} passes of {} units", plan.layout.slot_units);
    assert!(slots >= 206 + 2, "{slots} passes");
    assert!(Plan::new(&shape, &residents, keys, slots + 1).is_err());
    let bound = Bound::new().unwrap();
    let key = Adapter::<Spdk<'_, '_>>::pair(&bound).key;
    assert_eq!(key.encode(), 0x1_0000_0001);
    let limits = Adapter::<Spdk<'_, '_>>::limits(&bound);
    timed(limits).unwrap();
    let arena = device::arena(&shape, TestPlatform::heap(4096)).unwrap();
    let planner = Planner {
        table_depth: shape.values().table_depth,
        tick: TICK,
        budget: ENGINE_BUDGET,
    };
    plan.carried((64 << 30, &planner), &arena, limits).unwrap();
    let storage = plan.storage().unwrap();
    plan.attachable(&storage, &arena, (&planner, limits))
        .unwrap();
}

/// A run of the module's own parts over the simulated rig plays both spans whole: the tenure takes the host-local record
/// that the module wrote, the hit span plays the tape's steady rows of loaded keys, and the fill span behind it all of the
/// steady rows. Each of its gets of a new key is answered by an acknowledged fill, and no loaded key misses. The plan that
/// the module chose holds each key that the tape itself names, by its class, and a fill of it, and the volume has no room
/// for one pass more than that plan has. The passes used are fewer than the ones planned. A run whose time ends ahead of its
/// first span's end is cut there, and the tenure stops clean.
#[test]
fn a_run_plays_its_spans_under_the_record_it_wrote_and_ends_at_its_limit() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    assert_eq!(
        (asked.plan.paced_unit_ns, asked.plan.timed),
        (100_000, true)
    );
    let loaded = tape.open().iter().filter(|row| row.request.key < 130);
    assert_eq!(asked.hits.len(), loaded.count());
    let added = 550 - asked.hits.len() as u64;
    let named = tape.load().iter().chain(tape.open()).map(|row| row.request);
    let keys: BTreeMap<u64, usize> = named.map(|asks| (asks.key, asks.class)).collect();
    assert_eq!(keys.len() as u64, 130 + added);
    let mut residents = vec![0; 4];
    keys.values().for_each(|class| residents[*class] += 1);
    let (held, slots) = (keys.len() as u64, asked.plan.layout.slots);
    assert_eq!(asked.shape.keys, held);
    let of = |passes| Plan::new(&asked.shape, &residents, held, passes);
    assert_eq!(asked.plan.layout, of(slots).unwrap().layout);
    let more = of(slots + 1).map(|plan| plan.layout);
    assert!(more.is_err(), "{slots} passes, and {more:?} of one more");
    asked.plan.paced_unit_ns = PACE_NS;
    let hits = asked.hits.len() as u64;
    let (hit, fill) = over_the_rig(&asked);
    assert_eq!(hit.span.withheld(), None, "{:?}", hit.span);
    assert_eq!(hit.span.counts.hits, hits);
    assert_eq!(fill.span.withheld(), None, "{:?}", fill.span);
    let measured = |flight: &Result<Flight, String>| flight.as_ref().unwrap().idle.is_some();
    let spans = [&hit.span.flight, &fill.span.span.flight];
    assert_eq!(spans.map(measured), [false, true]);
    let counts = fill.span.span.counts;
    assert_eq!((counts.completed, counts.hits), (550 + added, hits));
    assert!(fill.used > hit.used && fill.used < asked.plan.layout.slots);
    asked.limit_us = now_us() + 3_000_000;
    let (hit, fill) = over_the_rig(&asked);
    assert_eq!(hit.span.withheld(), Some("cut"), "{:?}", hit.span);
    assert_eq!(fill.span.withheld(), Some("cut"), "{:?}", fill.span);
    let cut = hit.span.cut.unwrap();
    let ended = cut.what.starts_with("the tenure ended while the span ");
    assert_eq!((ended, cut.unproven), (true, false), "{cut:?}");
}

/// The end of a tenure that nobody asked to stop cuts the span that it stood in. Behind a hit span that had closed it cuts
/// the fill span alone, and the hit span stands as it ended. Where the hit span was cut, or had not ended, the tenure's end
/// stands behind that span's own cut, and the fill span keeps the text of the wait that it never left.
///
/// A tenure whose driver's stop is unproven leaves that word on the cut of the span that it stood in, whether that span was
/// cut already or not, and on no other.
#[test]
fn a_tenure_that_ends_in_the_fill_span_cuts_that_span_alone() {
    let ended = |cut: Option<&str>, waits: Option<&str>| {
        let (mut hit, mut fill) = (spanned(), filled().span);
        (hit.cut, fill.cut) = (cut.map(Cut::new), waits.map(Cut::new));
        let mut unproven = (hit.clone(), fill.clone());
        cut_by(Cut::new("the tenure: Fault"), (&mut hit, &mut fill));
        cut_by(
            Cut::unproven("the tenure: Fault"),
            (&mut unproven.0, &mut unproven.1),
        );
        let proven = [&hit, &fill].map(|span| span.cut.as_ref().is_some_and(|cut| cut.unproven));
        assert_eq!(proven, [false, false]);
        let what = |span: Spanned| span.cut.map(|cut| cut.what);
        let left = [&unproven.0, &unproven.1];
        let left = left.map(|span| span.cut.as_ref().is_some_and(|cut| cut.unproven));
        let told = (what(hit), what(fill));
        assert_eq!(told, (what(unproven.0), what(unproven.1)));
        (told, left)
    };
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(
        ended(None, None),
        ((None, text("the tenure: Fault")), [false, true])
    );
    assert_eq!(
        ended(None, Some("plays")),
        ((None, text("plays; stop the tenure: Fault")), [false, true])
    );
    assert_eq!(
        ended(Some("loads"), Some("waits")),
        (
            (text("loads; stop the tenure: Fault"), text("waits")),
            [true, false]
        )
    );
}
