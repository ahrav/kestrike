//! A start behind a log that a power cut ended at the end of a full delta region, on the plan of an owner of
//! millions of keys.

use super::*;
use crate::storage::test_platform::{LOADS, plant_checkpoint, plant_journal, replayed_live};
use crate::storage::{WorkBudget, session_at};

/// The objects of the plan, whose slots the owner's tables hold.
const KEYS: u64 = 12_000_000;
const VOLUME: u64 = 64 << 30;
/// The objects that the checkpoint names.
const MEMBERS: u64 = 4_096;
/// The records of a block, two short of a full one.
const RECORDS: u64 = 24;
const REGION: u64 = 262_144 + 3;
/// The first block of the region that the tenure left unwritten.
const CUT: u64 = REGION - 1_000;

#[derive(Debug, PartialEq, Eq)]
struct Start {
    outcome: MetadataOutcome,
    installed: u64,
    reads: u64,
    bytes: u64,
    loads: u64,
    /// The slots whose last record ahead of the cut stands, those that still hold the record it replaced, and those
    /// that hold their first record behind the cut.
    stands: [usize; 3],
}

fn started(kind: DeviceKind, rates: Option<(u64, u64)>) -> Start {
    let config = Config {
        keys_max: KEYS,
        volume_bytes: VOLUME,
        object_bytes: 1 << 10,
        engine_bytes: 32 * ENGINE_BYTES,
        volume_iops: rates.map(|rates| rates.0),
        volume_bytes_per_sec: rates.map(|rates| rates.1),
        ..configured()
    };
    let plan = planned_on(&config, kind).expect("the sizing plans");
    let (bytes, arena, layout) = (VOLUME, arena_of(&plan), plan.layout());
    assert_eq!(delta_blocks(&layout), REGION, "{kind}");
    let (transfer, facts) = match kind {
        DeviceKind::Nvme => (131_072, nvme_facts(bytes)),
        _ => (262_144, facts_for(bytes, 262_144)),
    };
    let _assumed = assume_label(kind);
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: plan.spdk().queue_depth,
        max_transfer: transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let store = media(bytes);
    let device = || sim_attached(sim, Rc::clone(&store), facts.clone());
    let [older, formatter, authority] =
        [2, 3, 4].map(|attempts| ServingAuthority::fixture_under(session_at(1, attempts)));
    let older = older.session().get();
    let writer = formatter.session().get();
    inline(|| {
        let formatted = plan.storage(TestPlatform::heap(4096)).expect("the storage");
        let (disk, control) = device();
        let clock = ScriptedClock::trusted();
        let mut budget = EngineBudget::new(plan.allowance());
        let attach = Attached::attach(
            &formatted,
            &arena,
            disk,
            clock,
            formatter,
            plan.depth(),
            TICK,
            &mut budget,
        );
        let mut volume = attach.map_err(|(error, _)| error).expect("the attach");
        let (mut asked, mut out) = (false, Vec::with_capacity(16));
        for round in 0..1_000_000 {
            match volume.metadata_outcome() {
                MetadataOutcome::Open => break,
                MetadataOutcome::Unformatted if !asked => {
                    volume.format().expect("the format");
                    asked = true;
                }
                _ => {}
            }
            control.tick(64);
            let _ = volume.poll_storage(round, &mut out);
        }
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    });
    let platform = TestPlatform::heap(4096);
    platform.ticks(&[Some(1)]);
    let mut storage = plan.storage(platform).expect("the storage");
    let (k0, k1) = HASH_PAIRS[1];
    storage.install_hasher(KeyHasher::with_key_pair(k0, k1));
    let session = authority.session();
    let key = |slot: u64, turn: u64| {
        let mut key = [0xC7_u8; 32];
        key[..8].copy_from_slice(&slot.to_le_bytes());
        key[8..16].copy_from_slice(&turn.to_le_bytes());
        key
    };
    let entry = |slot: u64, turn: u64| CaptureEntry {
        key: key(slot, turn),
        allocation: slot << 32 | turn,
        session: writer,
        version: turn,
        deadline_ns: TEST_EARLIEST + 1_800_000_000_000,
        lifetime_ms: 3_600_000,
        extents: vec![ExtentLocator::new(slot, 1).unwrap().bits()],
        ..CaptureEntry::default()
    };
    let entries: Vec<CaptureEntry> = (0..MEMBERS).map(|slot| entry(slot, 1)).collect();
    let checkpoint = Checkpoint {
        shard: session.shard(),
        session: writer,
        capture: 1,
    };
    let write = facts.block_write;
    let units = plant_checkpoint(
        &mut store.borrow_mut(),
        &layout,
        write,
        checkpoint,
        &entries,
    );
    // Record `n` replaces the entry of slot `n % MEMBERS`. From the cut on the blocks are an earlier tenure's.
    let turn = |n: u64| n / MEMBERS + 2;
    for lsn in 0..REGION {
        let led = if lsn < CUT { writer } else { older };
        let change = |n: u64| {
            let (slot, turn) = (n % MEMBERS, turn(n));
            (entry(slot, turn - 1), entry(slot, turn))
        };
        let changes: Vec<_> = (lsn * RECORDS..(lsn + 1) * RECORDS).map(change).collect();
        plant_journal(
            &mut store.borrow_mut(),
            (&layout, write),
            (session.shard(), led, lsn),
            (lsn * RECORDS, &changes),
        );
    }
    let suffix = Suffix {
        session: writer,
        start: 0,
        certified: CUT - 100,
        end: REGION,
    };
    let record = ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        checkpoint: Some(NamedCheckpoint {
            slot: 0,
            session: writer,
            capture: 1,
            units,
        }),
        ancestry: Ancestry::new(&[suffix]).expect("one suffix"),
        ..fresh_tests::shard_record(0)
    };
    let source = WarmSource::new(&record, layout, session, &fenced(&[])).unwrap();
    let mut authority = carrying(authority, source);
    authority.capturing(Some(u64::MAX));
    let (disk, control) = device();
    inline(|| {
        LOADS.set(0);
        let clock = ScriptedClock::trusted();
        let mut budget = EngineBudget::new(plan.allowance());
        let attach = Attached::attach(
            &storage,
            &arena,
            disk,
            clock,
            authority,
            plan.depth(),
            TICK,
            &mut budget,
        );
        let mut volume = attach.map_err(|(error, _)| error).expect("the attach");
        let (mut now, mut reads, mut read) = (0_u64, 0_u64, 0_u64);
        let mut out = Vec::with_capacity(16);
        while volume.readiness().initializing() {
            assert!(now < 60_000_000, "the load never ended");
            now += 1;
            control.tick(64);
            set_clock(&storage, &[Some(now * 1_000)]);
            let _ = volume.poll_storage(now, &mut out);
            for event in control.capture().events {
                if let Captured::Submitted {
                    operation: Operation::Read,
                    device,
                    ..
                } = event
                {
                    (reads, read) = (reads + 1, read + u64::from(device.byte_len()));
                }
            }
            control.clear_capture();
        }
        let (outcome, loads) = (volume.metadata_outcome(), LOADS.get());
        let installed = volume.recovery_report().warm.installed;
        let mut stands = [0; 3];
        if outcome == MetadataOutcome::Open {
            replayed_live(&mut volume);
            let mut reader = storage.register().expect("a reader registers");
            let mut found = |slot: u64, turn: u64| {
                let mut work = WorkBudget::new(1_024);
                reader.lookup(&key(slot, turn), 4, &mut work).is_ok()
            };
            for slot in 0..MEMBERS {
                let ahead = (CUT * RECORDS).saturating_sub(slot).div_ceil(MEMBERS);
                let last = 1 + ahead;
                for (count, turn) in stands.iter_mut().zip([last, last - 1, last + 1]) {
                    *count += usize::from(found(slot, turn));
                }
            }
        }
        Start {
            outcome,
            installed,
            reads,
            bytes: read,
            loads,
            stands,
        }
    })
}

#[test]
fn a_start_behind_a_log_cut_at_the_end_of_262_144_blocks_takes_each_record_ahead_of_the_cut_and_none_behind()
 {
    let _memory = holding_mib(2_200);
    let stated = Some((256_000, 4_000_000_000));
    for (kind, rates, commands) in [
        (DeviceKind::Ebs, stated, 4_097),
        (DeviceKind::Nvme, None, 8_193),
    ] {
        let start = started(kind, rates);
        assert_eq!(start.outcome, MetadataOutcome::Open, "{kind}: {start:?}");
        assert_eq!(
            (start.stands, start.installed),
            ([MEMBERS as usize, 0, 0], MEMBERS),
            "{kind}: {start:?}"
        );
        assert!(
            (commands..commands + 64).contains(&start.reads)
                && start.bytes <= (REGION + 2 * (REGION - CUT) + 256) * IO_UNIT as u64
                && start.loads <= 4 * MEMBERS,
            "a command for each length of the region, the blocks at the cut once more, and four loads an entry: \
             {kind}: {start:?}"
        );
    }
}
