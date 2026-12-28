use std::path::Path;

use super::super::super::share::{Load, Metric};
use super::{Asked, Ceiling, Plan};
use crate::measure::workload::Workload;

const OBJECTS_PER_S: f64 = 100_000.0;
const SPAN: u64 = 64 << 30;

fn sizes() -> Vec<u8> {
    let path = "../../verification/measurement/targets/workload-nvme.json";
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path));
    bytes.expect("the sealed workload")
}

fn kind() -> Workload {
    Workload::read(&sizes()).expect("a workload")
}

fn planned(metric: Metric, load: Load, burst_s: u64, drives: u64) -> Result<Plan, String> {
    let kind = kind();
    let asked = Asked {
        kind: &kind,
        sizes: &sizes(),
        metric,
        load,
        burst_s,
        pairs: 10,
        read_ops: 48,
    };
    let ceiling = Ceiling {
        per_s: OBJECTS_PER_S * 68_255.5 * drives as f64,
        drives,
        in_flight: 64,
        queues: 2,
        span: SPAN,
    };
    Plan::of(&asked, &ceiling)
}

#[test]
fn a_load_s_rate_is_a_drive_s_part_of_the_ceiling_over_the_mean_object() {
    for (metric, load, rate) in [
        (Metric::Hit, Load::Half, 50_000),
        (Metric::Hit, Load::Ninety, 90_000),
        (Metric::Fill, Load::Ninety, 90_000),
        (Metric::Mixed, Load::Half, 50_000),
        (Metric::Mixed, Load::Saturation, 110_000),
        (Metric::Hit, Load::Saturation, 50_000),
    ] {
        for drives in [1, 2] {
            let plan = planned(metric, load, 20, drives).expect("a plan");
            assert_eq!(
                plan.requests_per_second, rate,
                "{metric:?} {load:?} {drives}"
            );
            assert_eq!(plan.concurrency, 48);
        }
    }
}

#[test]
fn a_population_and_its_new_keys_stay_within_the_volume_s_room() {
    const ROOM: u64 = 888_205;
    let plan = |metric, load| planned(metric, load, 20, 1).expect("a plan");
    let hits = plan(Metric::Hit, Load::Saturation);
    assert_eq!((hits.population, hits.miss_share), (600_000, "0"));
    assert_eq!(
        (hits.steady_s, hits.saturation_s, hits.limit_s),
        (5, 50, 670)
    );
    let fills = plan(Metric::Fill, Load::Half);
    assert_eq!((fills.population, fills.steady_s), (1_000, 17));
    assert!(fills.population + 50_000 * fills.steady_s <= ROOM);
    let mixed = plan(Metric::Mixed, Load::Saturation);
    assert_eq!((mixed.population, mixed.steady_s), (444_102, 50));
    assert!(mixed.population + 110_000 / 20 * mixed.steady_s <= ROOM);
}

#[test]
fn a_fill_whose_load_ends_inside_the_burst_is_refused_ahead_of_a_run() {
    let refused = planned(Metric::Fill, Load::Saturation, 20, 1).expect_err("8 s of keys");
    assert!(
        refused.contains("holds 8 s") && refused.contains("888205"),
        "{refused}"
    );
    let four = planned(Metric::Fill, Load::Saturation, 5, 1);
    assert!(four.is_err(), "3 s stand behind a burst of 5");
}

#[test]
fn the_written_workload_reads_and_keeps_the_kind_s_sizes() {
    let kind = kind();
    let asked = Asked {
        kind: &kind,
        sizes: &sizes(),
        metric: Metric::Mixed,
        load: Load::Ninety,
        burst_s: 20,
        pairs: 12,
        read_ops: 64,
    };
    let ceiling = Ceiling {
        per_s: OBJECTS_PER_S * 68_255.5,
        drives: 1,
        in_flight: 64,
        queues: 2,
        span: SPAN,
    };
    let plan = Plan::of(&asked, &ceiling).expect("a plan");
    let read = Workload::read(plan.workload(&asked, SPAN).as_bytes()).expect("a workload");
    assert_eq!(read.object_bytes(), kind.object_bytes());
    assert_eq!(read.metadata_bytes(), kind.metadata_bytes());
    assert_eq!(read.weights(), kind.weights());
    assert_eq!((read.kind(), read.volume_gib()), ("nvme", 64));
    assert_eq!((read.inputs().len(), read.seeds().len()), (0, 12));
    assert_eq!(
        read.miss_share().numerator() * 20,
        read.miss_share().denominator()
    );
}

#[test]
fn a_wide_volume_holds_the_owner_to_the_most_keys_that_ran_and_a_fill_counts_behind_its_burst() {
    let kind = kind();
    let asked = Asked {
        kind: &kind,
        sizes: &sizes(),
        metric: Metric::Fill,
        load: Load::Saturation,
        burst_s: 5,
        pairs: 10,
        read_ops: 64,
    };
    let ceiling = Ceiling {
        per_s: OBJECTS_PER_S * 68_255.5,
        drives: 1,
        in_flight: 64,
        queues: 2,
        span: 256 << 30,
    };
    let plan = Plan::of(&asked, &ceiling).expect("18 s of keys");
    assert_eq!(plan.population, 1_834_944);
}

#[test]
fn a_rate_that_the_raw_side_s_queues_cannot_offer_is_refused_ahead_of_a_run() {
    let kind = kind();
    let plan = |metric, objects_per_s: f64, queues, burst_s| {
        let asked = Asked {
            kind: &kind,
            sizes: &sizes(),
            metric,
            load: Load::Half,
            burst_s,
            pairs: 10,
            read_ops: 64,
        };
        let ceiling = Ceiling {
            per_s: objects_per_s * 68_255.5,
            drives: 1,
            in_flight: 64,
            queues,
            span: SPAN,
        };
        Plan::of(&asked, &ceiling).map(|plan| plan.requests_per_second)
    };
    assert_eq!(plan(Metric::Hit, 20_000.0, 1, 5), Ok(10_000));
    let low = plan(Metric::Hit, 140.0, 1, 5).expect_err("69 of 70");
    assert_eq!(
        low,
        "the raw side's queues offer 69 of 70 requests a second"
    );
    let none = plan(Metric::Mixed, 140.0, 1, 5).expect_err("no write a second");
    assert!(none.contains("under one request a second"), "{none}");
    let coarse = plan(Metric::Hit, 3.0, 1, 5).expect_err("2 for 1.5");
    assert!(coarse.contains("asks 2 requests"), "{coarse}");
}

#[test]
fn a_plan_that_a_side_s_tools_would_refuse_is_refused_ahead_of_a_run() {
    let kind = kind();
    let plan = |burst_s, read_ops| {
        let asked = Asked {
            kind: &kind,
            sizes: &sizes(),
            metric: Metric::Hit,
            load: Load::Saturation,
            burst_s,
            pairs: 10,
            read_ops,
        };
        let ceiling = Ceiling {
            per_s: 200.0 * 68_255.5,
            drives: 1,
            in_flight: 64,
            queues: 1,
            span: SPAN,
        };
        Plan::of(&asked, &ceiling)
    };
    assert_eq!(plan(5, 64).expect("a plan").saturation_s, 35);
    let long = plan(80_000, 64).expect_err("a limit of ten times the length");
    assert!(long.contains("passes the tools'"), "{long}");
    let idle = plan(5, 0).expect_err("no request in flight");
    assert!(idle.starts_with("the workload of this plan: "), "{idle}");
}

#[test]
fn several_drives_load_longer_ahead_of_a_paced_fill() {
    let one = planned(Metric::Fill, Load::Half, 5, 1).expect("a plan");
    assert_eq!(one.population, 1_000);
    let two = planned(Metric::Fill, Load::Half, 5, 2).expect("a plan");
    assert_eq!(
        two.population, 222_051,
        "a quarter of the room of 888205 keys"
    );
}

#[test]
fn each_bound_of_a_plan_binds_where_it_is_the_least() {
    let kind = kind();
    let plan = |metric, load, objects_per_s: f64, span| {
        let asked = Asked {
            kind: &kind,
            sizes: &sizes(),
            metric,
            load,
            burst_s: 20,
            pairs: 10,
            read_ops: 96,
        };
        let ceiling = Ceiling {
            per_s: objects_per_s * 68_255.5,
            drives: 1,
            in_flight: 64,
            queues: 2,
            span,
        };
        Plan::of(&asked, &ceiling).expect("a plan")
    };
    let rows = plan(Metric::Hit, Load::Saturation, 800_000.0, SPAN);
    assert_eq!(rows.saturation_s, 33, "2^25 rows at 1000000 a second");
    assert_eq!(rows.concurrency, 64, "the ceiling's own requests in flight");
    let room = plan(Metric::Hit, Load::Half, OBJECTS_PER_S, SPAN / 2);
    assert_eq!(room.population, 444_102, "half of 888205 objects");
    let keys = plan(Metric::Mixed, Load::Half, 800_000.0, SPAN);
    assert_eq!(keys.steady_s, 22, "444103 new keys at 20000 a second");
}
