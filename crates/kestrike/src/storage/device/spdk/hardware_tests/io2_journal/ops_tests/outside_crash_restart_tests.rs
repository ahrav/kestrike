//! These cases exercise a warm restart from a checkpoint and the journal blocks a tenure's writer left on the device.

use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use super::super::super::cell::binding::{begin_replay, planned_record, window_open};
use super::super::super::cell::owner::{CellRig, EVENTS, idle};
use super::super::layout::HEADROOM;
use super::*;
use crate::failover::records::ShardRecord;
use crate::storage::os::clock_ticks;
use crate::storage::recovery::delta_replay::{FILTER_MIX, SPAN_CHECK};
use crate::storage::volume_fixture::fenced;
use crate::storage::warm_cycle::warmed;
use crate::storage::{CONVERTED, LATE_ORDER, Maintained, RAN, Readiness, WarmSource, WorkBudget};

const UNIT: u64 = IO_UNIT as u64;
const POLLS: usize = 1 << 26;
const RAISED_BUDGET: usize = 1 << 40;
const SPARE_SLOTS: u64 = 256;
const FULL_POOL_SPARE_SLOTS: u64 = 4096;
const RETIRED_OBJECTS: u64 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    NewKeys,
    CheckpointKeysAtVersionTwo,
    NewKeysOnAFullPool,
}

#[derive(Debug, Clone, Copy)]
struct Scene {
    members: u64,
    fills_behind_the_opening: u64,
    source: Source,
    journal_blocks_asked: u64,
    late_order: u8,
    span_check: u8,
    filter_mix: u8,
    read_back_every: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Restarted {
    journal_blocks: u64,
    checkpoint_units: u32,
    logged_at_the_shut: Option<Logged>,
    attach_refusal: Option<String>,
    outcome: Option<MetadataOutcome>,
    installed: u64,
    tails: u32,
    damage: u32,
    dropped: u64,
    unread: u64,
    device_reads: usize,
    polls: usize,
    live: bool,
    open: Duration,
    thread_and_process_cpu_ns: [u64; 2],
    converted: [u64; 5],
    ran: [u64; 8],
    hits_at_one_hits_at_two_misses_and_other_ends: [u64; 4],
}

fn shape_of(scene: &Scene) -> Shape {
    let class = Class {
        metadata: 64,
        body: 3072,
    };
    let full = scene.source == Source::NewKeysOnAFullPool;
    let spare = if full {
        FULL_POOL_SPARE_SLOTS
    } else {
        SPARE_SLOTS
    };
    let mut shape = Shape {
        bytes: UNIT,
        keys: scene.members.checked_add(spare).expect("the scene's keys"),
        classes: vec![class],
        ..shape()
    };
    let prefix = shape.layout().expect("a layout").units;
    let payload = match full {
        true => scene.members.checked_add(64),
        false => (shape.keys.checked_add(64)).and_then(|units| units.checked_mul(2)),
    };
    let units = (prefix.checked_add(scene.journal_blocks_asked))
        .and_then(|units| units.checked_add(64))
        .and_then(|units| units.checked_add(payload?));
    shape.bytes = (units.and_then(|units| units.checked_mul(UNIT))).expect("the scene's bytes");
    shape
}

fn small(op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: 0,
    }
}

fn acknowledged<'a, R: Rig<'a>>(
    ops: &mut Journaled<'_, '_, 'a, R>,
    request: Request,
    evicting: Option<&Storage<TestPlatform>>,
) {
    for _ in 0..4096 {
        if let Some(storage) = evicting {
            let maintained = storage.maintain(&mut WorkBudget::new(1 << 20));
            assert!(
                matches!(maintained, Ok(Maintained::Open(_))),
                "{maintained:?}"
            );
        }
        if acked(&sent(ops, &[request])) {
            return;
        }
        idled(ops);
    }
    panic!("{request:?} stays refused");
}

struct Headroom;

impl Headroom {
    fn set(allowance: Option<u64>) -> Self {
        HEADROOM.set(allowance);
        Self
    }
}

impl Drop for Headroom {
    fn drop(&mut self) {
        HEADROOM.set(None);
    }
}

fn cpu_ns() -> [u64; 2] {
    let clocks = [
        libc::CLOCK_THREAD_CPUTIME_ID,
        libc::CLOCK_PROCESS_CPUTIME_ID,
    ];
    clocks.map(|clock| clock_ticks(clock).expect("a processor clock"))
}

fn restart(scene: &Scene) -> Restarted {
    let full = scene.source == Source::NewKeysOnAFullPool;
    let _headroom = Headroom::set(full.then_some(RETIRED_OBJECTS));
    let shape = shape_of(scene);
    let plan = Planned::new(&shape, scene.journal_blocks_asked).expect("a plan");
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let dir = Dir::new();
    let mut rig = Sim::new(&arena, shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.expect("the cold tenure");
    let storage = tenure.volume.storage();
    let fills = scene.fills_behind_the_opening;
    let checkpointed = match scene.source {
        Source::NewKeys => scene.members.checked_sub(fills).expect("the members"),
        Source::CheckpointKeysAtVersionTwo | Source::NewKeysOnAFullPool => scene.members,
    };
    let evicting = full.then_some(storage);
    {
        let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).expect("the operations");
        for key in 0..checkpointed {
            acknowledged(&mut ops, small(Op::Fill, key, 1), evicting);
        }
    }
    tenure.log(&mut rig, &mut || Ok(())).expect("the log opens");
    let record = *tenure.record().expect("the store's record");
    let logged = {
        let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).expect("the operations");
        let stride = scene.members.checked_div(fills).unwrap_or(1).max(1);
        for nth in 0..fills {
            let request = match scene.source {
                Source::NewKeys | Source::NewKeysOnAFullPool => {
                    small(Op::Fill, checkpointed + nth, 1)
                }
                Source::CheckpointKeysAtVersionTwo => small(Op::Fill, nth * stride, 2),
            };
            acknowledged(&mut ops, request, evicting);
        }
        storage.with_suffix(|log| log.seal_cut()).expect("the log");
        let logged = until(&mut ops, |log| log.written == log.sealed);
        assert_eq!(logged.written, logged.sealed, "{logged:?}");
        logged
    };
    shut(&mut rig, tenure.volume).expect("the shut");
    let mut read = Restarted {
        journal_blocks: plan.journal(),
        checkpoint_units: record.checkpoint.expect("a named checkpoint").units,
        logged_at_the_shut: Some(logged),
        ..Restarted::default()
    };
    reopened(scene, &plan, &mut rig, (record, dir.path()), &mut read);
    read
}

struct Readers;

impl Readers {
    fn set(scene: &Scene) -> Self {
        LATE_ORDER.store(scene.late_order, Relaxed);
        SPAN_CHECK.store(scene.span_check, Relaxed);
        FILTER_MIX.store(scene.filter_mix, Relaxed);
        Self
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        LATE_ORDER.store(0, Relaxed);
        SPAN_CHECK.store(0, Relaxed);
        FILTER_MIX.store(0, Relaxed);
    }
}

fn reopened(
    scene: &Scene,
    plan: &Planned,
    rig: &mut Sim<'_>,
    (record, dir): (ShardRecord, &std::path::Path),
    read: &mut Restarted,
) {
    super::super::layout::WARM_LIMITS.set(true);
    let storage = plan.storage();
    super::super::layout::WARM_LIMITS.set(false);
    let storage = storage.expect("the second storage");
    let authority = rig.authority().expect("an authority");
    let named = ShardRecord {
        shard: authority.session().shard(),
        generation: authority.session().generation(),
        checkpoint: record.checkpoint,
        cut: record.cut,
        ancestry: record.ancestry,
        ..planned_record()
    };
    let source = WarmSource::new(&named, plan.layout, authority.session(), &fenced(&[]));
    let loading = warmed(authority, source.expect("a warm source"));
    rig.budget = RAISED_BUDGET;
    let readers = Readers::set(scene);
    for count in CONVERTED.iter().chain(&RAN) {
        count.store(0, Relaxed);
    }
    let (cpu, started) = (cpu_ns(), Instant::now());
    let mut volume = match rig.try_attach(&storage, loading) {
        Ok(volume) => volume,
        Err(refused) => {
            read.attach_refusal = Some(refused.code);
            return;
        }
    };
    let mut out = Vec::with_capacity(EVENTS);
    while volume.readiness().initializing() {
        assert!(read.polls < POLLS, "the load stays initializing");
        idle(rig, &mut volume, &mut out);
        read.polls += 1;
    }
    read.open = started.elapsed();
    let spent = cpu_ns();
    read.thread_and_process_cpu_ns = std::array::from_fn(|clock| spent[clock] - cpu[clock]);
    drop(readers);
    read.converted = CONVERTED.each_ref().map(|count| count.load(Relaxed));
    read.ran = RAN.each_ref().map(|count| count.load(Relaxed));
    let report = volume.recovery_report();
    read.outcome = Some(volume.metadata_outcome());
    read.installed = report.warm.installed;
    (read.tails, read.damage) = (report.warm.suffix_tails, report.warm.suffix_damage);
    (read.dropped, read.unread) = (report.warm.suffix_dropped, report.warm.suffix_unread);
    let control = rig.control().expect("an attached disk").clone();
    read.device_reads = control.accepted(Operation::Read);
    for _ in 0..POLLS {
        match volume.readiness() {
            Readiness::Loaded => {
                let begun = begin_replay(&mut volume, rig.records());
                assert!(matches!(begun, Ok(Some(true) | None)), "the replay begins");
            }
            Readiness::Replaying if window_open(&mut volume) => {
                read.live = volume.complete_replay() == Ok(Readiness::Live);
                break;
            }
            Readiness::Replaying => {}
            _ => break,
        }
        idle(rig, &mut volume, &mut out);
    }
    let mut tenure = Tenure::over(volume, plan, dir);
    if read.live && scene.read_back_every > 0 {
        let mut ops = Journaled::new(rig, &mut tenure, SEED).expect("the operations");
        assert!(ops.keeping(true), "the retention");
        let every = scene.read_back_every as usize;
        let asked = match scene.source {
            Source::NewKeysOnAFullPool => scene.members + scene.fills_behind_the_opening,
            _ => scene.members,
        };
        for key in (0..asked).step_by(every) {
            let outcome = sent(&mut ops, &[small(Op::Get, key, 1)]);
            let version = ops.verified.take().map(|verified| verified.version);
            let at = match (outcome.as_slice(), version) {
                ([Outcome::Hit], Some(1)) => 0,
                ([Outcome::Hit], Some(2)) => 1,
                ([Outcome::Miss], None) => 2,
                _ => 3,
            };
            read.hits_at_one_hits_at_two_misses_and_other_ends[at] += 1;
        }
    }
    shut(rig, tenure.volume).expect("the second shut");
}
fn scene(source: Source, (late_order, span_check, filter_mix): (u8, u8, u8)) -> Scene {
    Scene {
        members: 2000,
        fills_behind_the_opening: 500,
        source,
        journal_blocks_asked: 128,
        late_order,
        span_check,
        filter_mix,
        read_back_every: 1,
    }
}

#[test]
fn a_warm_open_behind_a_crash_restores_every_member_at_its_newest_version() {
    for readers in [(0, 0, 0), (2, 0, 0), (0, 1, 0), (0, 0, 1), (2, 1, 1)] {
        let new = restart(&scene(Source::NewKeys, readers));
        let replaced = restart(&scene(Source::CheckpointKeysAtVersionTwo, readers));
        for read in [&new, &replaced] {
            assert_eq!(
                (read.attach_refusal.as_deref(), read.live),
                (None, true),
                "{read:?}"
            );
            assert_eq!(read.outcome, Some(MetadataOutcome::Open), "{read:?}");
            assert_eq!((read.installed, read.damage, read.unread), (2000, 0, 0));
            let logged = read.logged_at_the_shut.expect("the log's reading");
            assert_eq!(logged.records, 500, "{read:?}");
            assert!((1..read.journal_blocks).contains(&logged.written));
        }
        assert_eq!(
            new.hits_at_one_hits_at_two_misses_and_other_ends,
            [2000, 0, 0, 0]
        );
        assert_eq!(
            replaced.hits_at_one_hits_at_two_misses_and_other_ends,
            [1500, 500, 0, 0]
        );
        let full = restart(&scene(Source::NewKeysOnAFullPool, readers));
        assert_eq!(
            (full.attach_refusal.as_deref(), full.live),
            (None, true),
            "{full:?}"
        );
        assert_eq!(full.outcome, Some(MetadataOutcome::Open), "{full:?}");
        assert_eq!((full.damage, full.unread), (0, 0), "{full:?}");
        let [hits, at_two, misses, other] = full.hits_at_one_hits_at_two_misses_and_other_ends;
        assert_eq!((hits, at_two, other), (full.installed, 0, 0), "{full:?}");
        assert_eq!(hits + misses, 2500, "{full:?}");
        assert!((1000..2100).contains(&full.installed), "{full:?}");
    }
}

fn setting<T: std::str::FromStr>(variable: &str, default: &str) -> T {
    let text = match std::env::var(variable) {
        Ok(text) => text,
        Err(std::env::VarError::NotPresent) => default.to_owned(),
        Err(error) => panic!("{variable}: {error}"),
    };
    (text.parse()).unwrap_or_else(|_| panic!("{variable}: {text:?}"))
}

#[test]
fn outside_probe_prints_the_warm_open_behind_a_crash() {
    let source = match setting::<String>("OUTSIDE_CR_SOURCE", "new").as_str() {
        "new" => Source::NewKeys,
        "replaced" => Source::CheckpointKeysAtVersionTwo,
        "full" => Source::NewKeysOnAFullPool,
        other => panic!("OUTSIDE_CR_SOURCE: {other:?}"),
    };
    let scene = Scene {
        members: setting("OUTSIDE_CR_MEMBERS", "2000"),
        fills_behind_the_opening: setting("OUTSIDE_CR_FILLS", "500"),
        source,
        journal_blocks_asked: setting("OUTSIDE_CR_ASKED", "128"),
        late_order: setting("OUTSIDE_CR_LATE", "0"),
        span_check: setting("OUTSIDE_CR_SPANS", "0"),
        filter_mix: setting("OUTSIDE_CR_MIX", "0"),
        read_back_every: setting("OUTSIDE_CR_BACK", "0"),
    };
    for run in 0..setting::<usize>("OUTSIDE_CR_RUNS", "1") {
        let read = restart(&scene);
        let logged = read.logged_at_the_shut.expect("the log's reading");
        println!(
            "members {} fills {} source {source:?} late {} spans {} mix {} run {run} journal {} units {} records {} \
             sealed {} written {} refusal {:?} outcome {:?} installed {} tails {} damage {} dropped {} \
             unread {} reads {} polls {} live {} open_us {} thread_cpu_us {} process_cpu_us {} \
             converted {:?} ran {:?} back {:?}",
            scene.members,
            scene.fills_behind_the_opening,
            scene.late_order,
            scene.span_check,
            scene.filter_mix,
            read.journal_blocks,
            read.checkpoint_units,
            logged.records,
            logged.sealed,
            logged.written,
            read.attach_refusal,
            read.outcome,
            read.installed,
            read.tails,
            read.damage,
            read.dropped,
            read.unread,
            read.device_reads,
            read.polls,
            read.live,
            read.open.as_micros(),
            read.thread_and_process_cpu_ns[0] / 1000,
            read.thread_and_process_cpu_ns[1] / 1000,
            read.converted,
            read.ran,
            read.hits_at_one_hits_at_two_misses_and_other_ends,
        );
    }
}
