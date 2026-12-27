//! Scratch harness of the pair of ticket 4875; it never lands. The case prints the maintenance pool and the recovery
//! limits that the measuring cell takes from `host::plan` under the `hdd` kind's sealed workload and the st1 cell's
//! shape record, then restarts a clean stop warm over the simulated device and prints the restart's line.

use std::time::Instant;

use super::binding::attach_budget;
use super::inputs::Workload;
use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::owner::{Opened, Shape, Storages, Tenure, open, stop};
use super::owner_tests::{Scratch, clean_stop, zero};
use super::phases::restart_line;
use super::shape::{Arena, Record, arena_pages, charged, dry_checked};
use super::sim::Sim;
use crate::storage::PoolKind;
use crate::storage::test_platform::TestPlatform;

const RECORD: &[u8] = b"{\"read_ops\":8,\"read_commands\":4,\"read_ahead\":0,\"buffer_bytes\":262144,\"table_depth\":8,\"metadata_commands\":1}\n";
const RECORD_SHA256: &str = "29c3fcf79492f21ce8099dc6e727d5280ac8fe608aba5c836e2b24a9e3cee5a5";
const KEYS: u64 = 31_000;

fn recorded() -> Option<Record> {
    let record = Record::parse(RECORD).expect("the shape record");
    assert_eq!(record.json()["sha256"], RECORD_SHA256);
    Some(record)
}

/// Runs `op` over every key, one at a time, and counts those that ended `wanted`.
fn each<'a>(
    rig: &mut Sim<'a>,
    tenure: &mut Tenure<'_, 'a, <Sim<'a> as crate::storage::warm_cycle::Rig<'a>>::Disk>,
    shape: &Shape,
    (op, wanted): (Op, Outcome),
) -> u64 {
    let mut ops = Local::new(rig, tenure, 1, &shape.classes).expect("a reader");
    let (mut held, mut ended) = (0, Vec::new());
    for key in 0..KEYS {
        let request = Request {
            op,
            key,
            version: 1,
            class: 0,
        };
        let mut outcome = ops.start(key, request);
        for _ in 0..1 << 20 {
            if outcome.is_some() {
                break;
            }
            ops.step(&mut ended);
            outcome = ended.pop().map(|(_, outcome)| outcome);
        }
        held += u64::from(outcome == Some(wanted));
    }
    held
}

#[test]
fn s4875_the_cell_runs_under_the_plans_maintenance_pool_and_recovery_limits() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join("verification/measurement/targets/workload-hdd.json"))
        .expect("the workload file");
    let workload = Workload::parse(&bytes).expect("the workload");
    let mut plan = workload.plan("s4875", workload.volume_bytes(), u64::MAX);
    plan.shape.record = recorded();
    let (sealed, budget) = (&plan.shape, attach_budget(&workload.kind));
    let weighed = (Arena::of(&workload.kind).pools(sealed)).expect("the input check's pools");
    let pool = weighed.pool(PoolKind::Maintenance);
    let limits = |shape: &Shape| shape.plan(true).expect("the plan").1.volume().recovery;
    println!(
        "s4875 sealed: maintenance {} of {} bytes; {:?}; arena {} pages of 2 MiB",
        pool.count,
        pool.buffer_len,
        limits(sealed),
        arena_pages(&weighed)
    );
    println!(
        "s4875 sealed: the dry charge {:?} of {budget}, the input check {:?}",
        charged(sealed, Arena::Cell),
        dry_checked(sealed, budget, Arena::Cell)
    );

    let shape = Shape {
        bytes: 1 << 30,
        keys: KEYS,
        classes: vec![Class {
            metadata: 64,
            body: 2048,
        }],
        concurrency: 8,
        record: recorded(),
        cpus: None,
    };
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let built = arena.config().pool(PoolKind::Maintenance);
    let checked = Arena::Cell.pools(&shape).expect("the input check's pools");
    assert_eq!(built, checked.pool(PoolKind::Maintenance));
    assert_eq!(built, pool, "one pool, whatever the workload");
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::shaped(&arena, &shape);
    zero(&mut rig, dir, &shape).expect("the zeroing");
    let storages = Storages::default();
    let (cold, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert_eq!(cold.open, Opened::Cold, "{cold:?}");
    let mut tenure = tenure.expect("the load's tenure");
    let acked = each(&mut rig, &mut tenure, &shape, (Op::Fill, Outcome::Acked));
    let file = clean_stop(&mut rig, tenure).expect("the clean stop");
    drop(storages);
    println!(
        "s4875 simulated: {acked} fills acknowledged, a stop of {} checkpoint units and {} entries",
        file.captured.named.units, file.captured.entries
    );

    let (storages, begun) = (Storages::default(), Instant::now());
    let (warm, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let took = u64::try_from(begun.elapsed().as_micros()).ok();
    assert_eq!(warm.open, Opened::Warm, "{warm:?}");
    let mut tenure = tenure.expect("the restart's tenure");
    let report = tenure.volume().recovery_report();
    let line = restart_line(&shape, (built.count, built.buffer_len), &report, took);
    println!("s4875 simulated: {line}");
    let hits = each(&mut rig, &mut tenure, &shape, (Op::Get, Outcome::Hit));
    println!("s4875 simulated: {hits} hits of {KEYS} keys behind the restart");
    stop(&mut rig, tenure).expect("the restart's stop");
    assert_eq!((acked, hits), (KEYS, KEYS));
    assert_eq!(report.warm.installed, KEYS);
    let most = built.count.min(u32::from(shape.values().table_depth));
    assert!(report.warm_reads_peak <= most, "{line}");
}
