//! The writer shuts down after journaled fills. A second storage uses the same plan and the last committed shard record to open warm against the journal blocks the writer left on the device.

use std::time::{Duration, Instant};

use super::super::super::cell::binding::{
    begin_replay, cold_authority, planned_record, window_open,
};
use super::super::super::cell::owner::{CellRig, EVENTS, idle};
use super::super::super::cell::shape::Planner;
use super::*;
use crate::failover::records::{ShardRecord, Suffix};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::recovery::delta_replay::bytes as replay_bytes;
use crate::storage::volume_fixture::fenced;
use crate::storage::warm_cycle::warmed;
use crate::storage::{Readiness, Volume, WarmSource};

const UNIT: u64 = IO_UNIT as u64;

/// `POLLS` bounds the polls of one wait.
const POLLS: usize = 1 << 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Packing {
    /// The journal seals full blocks and keeps the partial block in memory until shutdown.
    Packed,
    /// The journal seals a block after each fill.
    Block,
}

#[derive(Debug, Clone, Copy)]
struct Scene {
    /// `pre` counts the keys filled before the log opens and named by the first checkpoint.
    pre: u64,
    fills_behind_the_opening: u64,
    journal_blocks_asked: u64,
    packing: Packing,
    attach_budget: usize,
    one_maintenance_buffer: bool,
    /// When `sampled` is true, each warm-open poll samples process resident size and the calling thread's live heap bytes.
    sampled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Restarted {
    journal: u64,
    cut: u64,
    suffix: Suffix,
    checkpoint_units: u32,
    logged_at_the_shut: Logged,
    warm_charge: usize,
    cold_charge: usize,
    replay_bound: usize,
    attach_refusal: Option<String>,
    outcome: Option<MetadataOutcome>,
    installed: u64,
    tails: u32,
    damage: u32,
    dropped: u64,
    unread: u64,
    device_reads: usize,
    reads_peak: u32,
    polls: usize,
    certified_ends_by_session: Vec<(u64, u64)>,
    live: bool,
    open: Duration,
    resident_kb_at_attach: u64,
    resident_kb_peak: u64,
    /// `heap_peak_above_attach` measures the peak increase in live bytes during the load relative to the attach baseline. It records zero when the wrapping difference exceeds `usize::MAX / 2`.
    heap_peak_above_attach: usize,
}

fn shape_of(scene: &Scene) -> Shape {
    let class = Class {
        metadata: 64,
        body: 3072,
    };
    let keys = (scene.pre.checked_add(scene.fills_behind_the_opening))
        .and_then(|keys| keys.checked_add(8));
    let mut shape = Shape {
        bytes: UNIT,
        keys: keys.expect("the scene's keys"),
        classes: vec![class],
        ..shape()
    };
    let prefix = shape.layout().expect("a layout").units;
    let payload = (shape.keys.checked_add(64)).and_then(|units| units.checked_mul(2));
    let units = (prefix.checked_add(scene.journal_blocks_asked))
        .and_then(|units| units.checked_add(64))
        .and_then(|units| units.checked_add(payload?));
    shape.bytes = (units.and_then(|units| units.checked_mul(UNIT))).expect("the scene's bytes");
    shape
}

fn small(key: u64) -> Request {
    Request {
        op: Op::Fill,
        key,
        version: 1,
        class: 0,
    }
}

fn resident_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("the process's status");
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    let kilobytes = line.and_then(|line| line.trim().strip_suffix("kB"));
    let kilobytes = kilobytes.expect("a VmRSS line in kilobytes").trim();
    kilobytes.parse().expect("a resident size")
}

fn acknowledged<'a, R: Rig<'a>>(ops: &mut Journaled<'_, '_, 'a, R>, request: Request) {
    for _ in 0..4096 {
        if acked(&sent(ops, &[request])) {
            return;
        }
        idled(ops);
    }
    panic!("{request:?} stays refused");
}

fn restart(scene: &Scene) -> Restarted {
    let shape = shape_of(scene);
    let plan = Planned::new(&shape, scene.journal_blocks_asked).expect("a plan");
    let platform = TestPlatform::heap(4096);
    let arena = match scene.one_maintenance_buffer {
        true => shape.arena(platform),
        false => shape.cell_arena(platform),
    };
    let dir = Dir::new();
    let mut rig = Sim::new(&arena, shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut || Ok(()));
    let mut tenure = tenure.expect("the cold tenure");
    let storage = tenure.volume.storage();
    {
        let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).expect("the operations");
        for key in 0..scene.pre {
            acknowledged(&mut ops, small(key));
        }
    }
    tenure.log(&mut rig, &mut || Ok(())).expect("the log opens");
    let record = *tenure.record().expect("the store's record");
    let logged = {
        let mut ops = Journaled::new(&mut rig, &mut tenure, SEED).expect("the operations");
        for nth in 0..scene.fills_behind_the_opening {
            acknowledged(&mut ops, small(scene.pre + nth));
            if scene.packing == Packing::Block {
                storage.with_suffix(|log| log.seal_cut()).expect("the log");
            }
        }
        let logged = until(&mut ops, |log| log.written == log.sealed);
        assert_eq!(logged.written, logged.sealed, "{logged:?}");
        logged
    };
    shut(&mut rig, tenure.volume).expect("the shut");
    reopened(scene, &plan, &mut rig, record, logged)
}

fn reopened(
    scene: &Scene,
    plan: &Planned,
    rig: &mut Sim<'_>,
    record: ShardRecord,
    logged: Logged,
) -> Restarted {
    let storage = plan.storage().expect("the second storage");
    let cold = cold_authority(rig.authority().expect("an authority"), plan.layout);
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
    let suffix = *record.ancestry.as_slice().last().expect("a suffix");
    let range = crate::storage::recovery::delta_replay::lsns(&suffix, record.cut, &plan.layout);
    let Planner {
        table_depth, tick, ..
    } = rig.planner();
    let (arena, disk) = (rig.arena(), rig.driver().expect("a driver"));
    let clock = ScriptedClock::trusted();
    let charge = |authority: &crate::storage::ServingAuthority| {
        Volume::attach_charge(
            &storage,
            arena,
            &disk,
            &*clock,
            authority,
            table_depth,
            tick,
        )
        .expect("the attach's charge")
    };
    let (warm_charge, cold_charge) = (charge(&loading), charge(&cold));
    rig.stop_driver(disk).expect("the driver stops");
    let mut read = Restarted {
        journal: plan.journal(),
        cut: record.cut,
        suffix,
        checkpoint_units: record.checkpoint.expect("a named checkpoint").units,
        logged_at_the_shut: logged,
        warm_charge,
        cold_charge,
        replay_bound: replay_bytes(range.end.saturating_sub(range.start)).expect("the bound"),
        attach_refusal: None,
        outcome: None,
        installed: 0,
        tails: 0,
        damage: 0,
        dropped: 0,
        unread: 0,
        device_reads: 0,
        reads_peak: 0,
        polls: 0,
        certified_ends_by_session: Vec::new(),
        live: false,
        open: Duration::ZERO,
        resident_kb_at_attach: 0,
        resident_kb_peak: 0,
        heap_peak_above_attach: 0,
    };
    rig.budget = scene.attach_budget;
    crate::instrument::reset_peak();
    let base = crate::instrument::live_bytes();
    if scene.sampled {
        read.resident_kb_at_attach = resident_kb();
        read.resident_kb_peak = read.resident_kb_at_attach;
    }
    let started = Instant::now();
    let mut volume = match rig.try_attach(&storage, loading) {
        Ok(volume) => volume,
        Err(refused) => {
            read.attach_refusal = Some(refused.code);
            return read;
        }
    };
    let control = rig.control().expect("an attached disk").clone();
    let mut out = Vec::with_capacity(EVENTS);
    while volume.readiness().initializing() {
        assert!(read.polls < POLLS, "the load stays initializing");
        idle(rig, &mut volume, &mut out);
        read.polls += 1;
        if scene.sampled {
            read.resident_kb_peak = read.resident_kb_peak.max(resident_kb());
        }
    }
    read.open = started.elapsed();
    let peak = crate::instrument::peak_bytes().wrapping_sub(base);
    read.heap_peak_above_attach = if peak <= usize::MAX / 2 { peak } else { 0 };
    let report = volume.recovery_report();
    read.outcome = Some(volume.metadata_outcome());
    read.installed = report.warm.installed;
    (read.tails, read.damage) = (report.warm.suffix_tails, report.warm.suffix_damage);
    (read.dropped, read.unread) = (report.warm.suffix_dropped, report.warm.suffix_unread);
    read.device_reads = control.accepted(Operation::Read);
    read.reads_peak = report.warm_reads_peak;
    read.certified_ends_by_session = volume.certified().unwrap_or_default();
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
    shut(rig, volume).expect("the second shut");
    read
}

const RAISED: usize = 1 << 40;

fn scene(fills: u64, asked: u64, budget: usize) -> Scene {
    Scene {
        pre: 8,
        fills_behind_the_opening: fills,
        journal_blocks_asked: asked,
        packing: Packing::Packed,
        attach_budget: budget,
        one_maintenance_buffer: false,
        sampled: false,
    }
}

#[test]
fn a_warm_open_behind_a_journaled_tenure_reads_each_window_of_the_reserved_range() {
    let (narrow, wide) = (
        restart(&scene(400, 64, RAISED)),
        restart(&scene(400, 256, RAISED)),
    );
    for read in [&narrow, &wide] {
        assert_eq!(
            (read.attach_refusal.as_deref(), read.live),
            (None, true),
            "{read:?}"
        );
        assert_eq!(read.outcome, Some(MetadataOutcome::Open), "{read:?}");
        let (start, end) = (read.cut, read.cut + read.journal);
        let reserved = (read.suffix.start, read.suffix.certified, read.suffix.end);
        assert_eq!(reserved, (start, start, end), "{read:?}");
        let written = read.logged_at_the_shut.written;
        assert!((3..read.journal).contains(&written), "{read:?}");
        assert_eq!(
            (read.tails, read.damage, read.unread),
            (1, 0, 0),
            "{read:?}"
        );
        let certified = [(read.suffix.session, start + written)];
        assert_eq!(read.certified_ends_by_session, certified, "{read:?}");
        assert!((9..=408).contains(&read.installed), "{read:?}");
        let bound = replay_bytes(1).unwrap() * read.journal as usize;
        assert_eq!(read.replay_bound, bound, "{read:?}");
        assert!(read.warm_charge - read.cold_charge >= bound, "{read:?}");
    }
    assert_eq!(narrow.installed, wide.installed);
    assert_eq!(narrow.logged_at_the_shut, wide.logged_at_the_shut);
    let window = u64::from(shape_of(&scene(400, 64, RAISED)).values().buffer_bytes) / UNIT;
    assert_eq!(window, 4);
    let more = (wide.journal - narrow.journal) / window;
    assert!(more >= 48, "{narrow:?} {wide:?}");
    assert_eq!(wide.device_reads - narrow.device_reads, more as usize);
}

#[test]
fn the_cell_s_budget_refuses_the_warm_open_of_a_journal_its_plan_admits() {
    let budget = super::super::super::cell::owner::ENGINE_BUDGET;
    let refused = restart(&scene(64, 4096, budget));
    assert_eq!(
        refused.attach_refusal.as_deref(),
        Some("Envelope"),
        "{refused:?}"
    );
    assert_eq!((refused.device_reads, refused.polls), (0, 0), "{refused:?}");
    assert!(
        refused.cold_charge < budget && budget < refused.warm_charge,
        "{refused:?}"
    );
    let short = restart(&scene(64, 4096, refused.warm_charge - 1));
    assert_eq!(
        short.attach_refusal.as_deref(),
        Some("Envelope"),
        "{short:?}"
    );
    let exact = restart(&scene(64, 4096, refused.warm_charge));
    assert_eq!(
        (exact.attach_refusal.as_deref(), exact.live),
        (None, true),
        "{exact:?}"
    );
    assert_eq!(exact.outcome, Some(MetadataOutcome::Open), "{exact:?}");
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
fn outside_probe_prints_the_warm_open_behind_a_journaled_tenure() {
    let asked: String = setting("OUTSIDE_JR_ASKED", "64");
    let packing = match setting::<String>("OUTSIDE_JR_PACKING", "packed").as_str() {
        "packed" => Packing::Packed,
        "block" => Packing::Block,
        other => panic!("OUTSIDE_JR_PACKING: {other:?}"),
    };
    let attach_budget = match setting::<String>("OUTSIDE_JR_BUDGET", "raised").as_str() {
        "cell" => super::super::super::cell::owner::ENGINE_BUDGET,
        "raised" => RAISED,
        other => (other.parse()).unwrap_or_else(|_| panic!("OUTSIDE_JR_BUDGET: {other:?}")),
    };
    let one_maintenance_buffer = match setting::<String>("OUTSIDE_JR_ARENA", "cell").as_str() {
        "cell" => false,
        "one" => true,
        other => panic!("OUTSIDE_JR_ARENA: {other:?}"),
    };
    let sampled = match setting::<String>("OUTSIDE_JR_SAMPLED", "0").as_str() {
        "0" => false,
        "1" => true,
        other => panic!("OUTSIDE_JR_SAMPLED: {other:?}"),
    };
    let runs: usize = setting("OUTSIDE_JR_RUNS", "1");
    for asked in asked.split(',') {
        let journal_blocks_asked =
            (asked.parse()).unwrap_or_else(|_| panic!("OUTSIDE_JR_ASKED: {asked:?}"));
        let scene = Scene {
            pre: setting("OUTSIDE_JR_PRE", "0"),
            fills_behind_the_opening: setting("OUTSIDE_JR_FILLS", "64"),
            journal_blocks_asked,
            packing,
            attach_budget,
            one_maintenance_buffer,
            sampled,
        };
        for run in 0..runs {
            let read = restart(&scene);
            let (logged, suffix) = (read.logged_at_the_shut, read.suffix);
            println!(
                "pre {} fills {} packing {packing:?} arena_one {one_maintenance_buffer} budget {attach_budget} run {run} \
                 journal {} cut {} start {} certified {} end {} units {} records {} sealed {} written {} \
                 warm_charge {} cold_charge {} replay_bound {} refusal {:?} outcome {:?} installed {} tails {} \
                 damage {} dropped {} unread {} reads {} peak {} polls {} certified_to {:?} live {} open_us {} \
                 rss_kb_at_attach {} rss_kb_peak {} heap_peak {}",
                scene.pre,
                scene.fills_behind_the_opening,
                read.journal,
                read.cut,
                suffix.start,
                suffix.certified,
                suffix.end,
                read.checkpoint_units,
                logged.records,
                logged.sealed,
                logged.written,
                read.warm_charge,
                read.cold_charge,
                read.replay_bound,
                read.attach_refusal,
                read.outcome,
                read.installed,
                read.tails,
                read.damage,
                read.dropped,
                read.unread,
                read.device_reads,
                read.reads_peak,
                read.polls,
                read.certified_ends_by_session,
                read.live,
                read.open.as_micros(),
                read.resident_kb_at_attach,
                read.resident_kb_peak,
                read.heap_peak_above_attach,
            );
        }
    }
}
