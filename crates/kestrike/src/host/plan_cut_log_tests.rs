//! Starts of an owner behind a power cut: one that came `LEFT` blocks before the end of the delta region, and several in
//! a row over the smallest region, each ahead of the tenure's first checkpoint.

use super::*;
use crate::storage::test_platform::{LOADS, plant_checkpoint, plant_journal, replayed_live};
use crate::storage::{WAIT_RECOVERY, WorkBudget, session_at};

const KEYS: u64 = 2_000_000;
const VOLUME: u64 = 64 << 30;
const MEMBERS: u64 = 4_096;
const RECORDS: u64 = 24;
/// The tenure left the region's last `LEFT` blocks unwritten.
const LEFT: u64 = 1_000;

#[derive(Debug, PartialEq, Eq)]
struct Start {
    outcome: MetadataOutcome,
    installed: u64,
    reads: u64,
    out: u32,
    reads_away_from_the_last_one_s_end: u64,
    bytes: u64,
    loads: u64,
    slots: Slots,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Slots {
    at_last_record_ahead_of_cut: u64,
    at_the_record_before_it: u64,
    at_first_record_behind_cut: u64,
}

/// `Helpers::Threads` plans recovery using up to eight CPUs from the calling thread's affinity mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Helpers {
    Inline,
    Threads,
}

fn eight_cpus() -> CpuSet {
    let permitted = CpuSet::current().expect("the thread's affinity mask");
    let cpus: Vec<usize> = permitted.cpus().take(8).collect();
    CpuSet::from_cpus(&cpus).expect("CPUs inside the set's width")
}

fn started(
    (kind, rates): (DeviceKind, Option<(u64, u64)>),
    region: u64,
    helpers: Helpers,
) -> Start {
    let cut = region - LEFT;
    let config = Config {
        keys_max: KEYS,
        volume_bytes: VOLUME,
        object_bytes: 1 << 10,
        engine_bytes: 32 * ENGINE_BYTES,
        volume_iops: rates.map(|rates| rates.0),
        volume_bytes_per_sec: rates.map(|rates| rates.1),
        ..configured()
    };
    let threads = helpers == Helpers::Threads;
    let recovery = if threads { eight_cpus() } else { cpus() };
    let recorded = topped(KEYS, region - 3);
    let plan = Plan::recorded(&config, recovery, Some(&mapped(kind)), &recorded);
    let plan = plan.map(AskedTwice::paced).expect("the sizing plans");
    let (bytes, arena, layout) = (VOLUME, arena_of(&plan), plan.layout());
    assert_eq!(delta_blocks(&layout), region, "{kind}");
    let (transfer, facts) = match kind {
        DeviceKind::Nvme => (131_072, nvme_facts(bytes)),
        DeviceKind::Hdd => (262_144, hdd_facts(bytes)),
        DeviceKind::Ebs => (262_144, facts_for(bytes, 262_144)),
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
        (checkpoint, 0),
        &entries,
    );
    // Record `n` replaces the entry of slot `n % MEMBERS`. An earlier tenure wrote the blocks from the cut on.
    let turn = |n: u64| n / MEMBERS + 2;
    for lsn in 0..region {
        let led = if lsn < cut { writer } else { older };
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
        certified: cut - 100,
        end: region,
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
    let run = || {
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
        let (mut away, mut end) = (0, 0);
        let mut out = Vec::with_capacity(16);
        let began = std::time::Instant::now();
        while volume.readiness().initializing() {
            assert!(now < 60_000_000, "the load never ended");
            now = match helpers {
                Helpers::Inline => now + 1,
                Helpers::Threads => now.max(began.elapsed().as_micros() as u64),
            };
            if threads || now % 4 == 0 {
                control.tick(64);
            }
            set_clock(&storage, &[Some(now * 1_000)]);
            let _ = volume.poll_storage(now, &mut out);
            for event in control.capture().events {
                if let Captured::Submitted {
                    operation: Operation::Read,
                    device,
                    ..
                } = event
                {
                    away += u64::from(device.start() != end);
                    end = device.end();
                    (reads, read) = (reads + 1, read + u64::from(device.byte_len()));
                }
            }
            control.clear_capture();
        }
        let (outcome, loads) = (volume.metadata_outcome(), LOADS.get());
        let report = volume.recovery_report();
        let (installed, most) = (report.warm.installed, report.warm_reads_peak);
        let mut slots = Slots::default();
        if outcome == MetadataOutcome::Open {
            replayed_live(&mut volume);
            let mut reader = storage.register().expect("a reader registers");
            let mut found = |slot: u64, turn: u64| {
                let mut work = WorkBudget::new(1_024);
                u64::from(reader.lookup(&key(slot, turn), 4, &mut work).is_ok())
            };
            for slot in 0..MEMBERS {
                let ahead = (cut * RECORDS).saturating_sub(slot).div_ceil(MEMBERS);
                let last = 1 + ahead;
                slots.at_last_record_ahead_of_cut += found(slot, last);
                slots.at_the_record_before_it += found(slot, last - 1);
                slots.at_first_record_behind_cut += found(slot, last + 1);
            }
        }
        Start {
            outcome,
            installed,
            reads,
            out: most,
            reads_away_from_the_last_one_s_end: away,
            bytes: read,
            loads,
            slots,
        }
    };
    if !threads {
        return inline(run);
    }
    let waits = WAIT_RECOVERY.replace(false);
    let start = run();
    WAIT_RECOVERY.set(waits);
    start
}

#[test]
fn a_start_behind_a_log_cut_at_the_end_of_its_region_takes_each_record_ahead_of_the_cut_and_none_behind()
 {
    let stated = Some((256_000, 4_000_000_000));
    let held = Slots {
        at_last_record_ahead_of_cut: MEMBERS,
        ..Slots::default()
    };
    let (inline, threads) = (Helpers::Inline, Helpers::Threads);
    let rows = [
        (DeviceKind::Ebs, None, 65_539, 1_025, inline, 500),
        (DeviceKind::Ebs, stated, 262_147, 4_097, inline, 1_270),
        (DeviceKind::Nvme, None, 262_147, 8_193, inline, 1_270),
        (DeviceKind::Nvme, None, 262_147, 8_193, threads, 1_270),
        (DeviceKind::Hdd, None, 65_539, 1_025, inline, 500),
    ];
    on_threads(rows, |(kind, rates, region, commands, helpers, mib)| {
        let _memory = holding_mib(mib);
        let start = started((kind, rates), region, helpers);
        let words = format!("{kind} over {region}, {helpers:?}: {start:?}");
        assert_eq!(start.outcome, MetadataOutcome::Open, "{words}");
        if helpers == inline {
            assert_eq!(
                (start.reads_away_from_the_last_one_s_end, start.out),
                (3, 16),
                "the log, the checkpoint and the blocks at the cut once more: {words}"
            );
        }
        assert_eq!((&start.slots, start.installed), (&held, MEMBERS), "{words}");
        assert!(
            (commands..commands + 64).contains(&start.reads)
                && start.bytes <= (region + 2 * LEFT + 256) * IO_UNIT as u64
                && start.loads <= 4 * MEMBERS,
            "a command for each length of the region, the blocks at the cut once more, and four loads an entry: \
             {words}"
        );
    });
}

/// Four tenures in a row over a plan of `keys_max` keys, whose log starts at the reserved end of the one before it, so a
/// cut gives up the blocks between that one's head and its reserved end. Each writes its `blocks` one at a time, PUTs and
/// then an INVALIDATE, and is cut once a step certified them. The first publishes four PUTs more ahead of its first
/// checkpoint, behind which its log opens empty. The others are cut ahead of any checkpoint of their own, so a PUT that
/// waits for one fails here.
///
/// Returns the plan's region and each tenure's start, certified end and reserved end.
fn cuts_in_a_row(keys_max: u64, blocks: [u32; 4]) -> (u64, Vec<(u64, u64, u64)>) {
    let _block = super::BlockAChange::held();
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max,
        volume_bytes: 1 << 27,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    assert_eq!((plan.suffix.step, plan.suffix.margin), (64, 32), "premise");
    let mut volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1_024];
    let mut sent = 0_u32;
    let mut ends = Vec::new();
    for (life, blocks) in blocks.into_iter().enumerate() {
        let named = volume.shard().checkpoint;
        let ahead = if life == 0 { 4 } else { 0 };
        let puts = ahead + blocks.saturating_sub(1);
        let (mut upload, mut published) = (None, 0_u32);
        let (mut asked, mut answered) = (blocks == 0, blocks == 0);
        let mut cut = None::<(Volume, Suffix, bool)>;
        let script = &mut |round: &mut Round<'_, '_>| {
            if cut.is_some() {
                return;
            }
            let checkpoint = volume.shard().checkpoint;
            let log = round.storage.with_suffix(|log| {
                let settled = log.idle() && log.recorded().certified == log.head();
                (log.is_open(), settled, log.recorded())
            });
            let (open, settled, own) = log.expect("the log");
            if published == ahead && life == 0 && !(open && checkpoint.is_some()) {
                return;
            }
            if published < puts {
                let key = (turning_key(sent % 8), u64::from(1 + sent / 8));
                if let Some(end) =
                    put(&mut round.clients[0], &mut upload, key, &object, round.now).0
                {
                    assert_eq!(end, UploadOutcome::Published, "tenure {life}, PUT {sent}");
                    (published, sent) = (published + 1, sent + 1);
                }
                return;
            }
            let client = &mut round.clients[0];
            let (key, version) = (turning_key((sent - 1) % 8), u64::from(1 + (sent - 1) / 8));
            asked = asked || client.invalidate(key, 0, version).is_ok();
            answered |= client.take_invalidated().is_some();
            if open && settled && checkpoint.is_some() && answered {
                round.control.cut(7);
                cut = Some((volume.copied(), own, checkpoint == named));
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let role = match life {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        let stepping = Stepping {
            store_us: 20_000,
            ..LAB
        };
        let held = (role, &volume);
        let (_, warm) = tenure_under(
            &plan,
            config.volume_bytes,
            held,
            (1, Some(stepping)),
            script,
        );
        let (behind, own, unpublished) = cut.expect("the tenure answers its requests");
        assert_eq!((warm, unpublished), (life > 0, life > 0), "tenure {life}");
        ends.push((own.start, own.certified, own.end));
        volume = behind;
    }
    (delta_blocks(&plan.layout()), ends)
}

/// Over the smallest region that a plan makes the certifications of two tenures of 31 blocks leave the reserved end where
/// the open set it, 33 blocks past the head. A step that raised it there would end them at 159 and 254. The next would
/// start five blocks below the capacity, where its log cannot open, and its PUT would wait for a checkpoint.
#[test]
fn a_put_is_published_ahead_of_a_checkpoint_behind_two_cuts_over_the_smallest_region() {
    let (region, ends) = cuts_in_a_row(64, [0, 31, 31, 2]);
    assert_eq!(region, 259, "premise");
    assert_eq!(ends[..3], [(0, 0, 64), (64, 95, 128), (128, 159, 192)]);
}

/// Two tenures of 32 blocks reach the margin of their reserved end, so each takes a step and a margin, 96 blocks. The
/// fourth still publishes its first PUT ahead of a checkpoint.
///
/// Over 267 blocks a first tenure that certified 10 leaves its reserved end at 64. A form that asks for four steps of room
/// alone raises it to 74, the next two end at 170 and 266, and the fourth has one block. Over 395 blocks a first tenure
/// of 11 stands at the bound: four steps and four margins, 384 blocks, lie above its head, and its certification raises
/// the end to 75. The fourth then has 128 blocks.
#[test]
fn a_put_is_published_ahead_of_a_checkpoint_behind_three_cuts_of_which_two_reached_the_margin() {
    let rows = [
        (66, 10, 267, [(0, 10, 64), (64, 96, 160), (160, 192, 256)]),
        (98, 11, 395, [(0, 11, 75), (75, 107, 171), (171, 203, 267)]),
    ];
    for (keys, first, blocks, left) in rows {
        let (region, ends) = cuts_in_a_row(keys, [first, 32, 32, 2]);
        assert_eq!(region, blocks, "premise: {keys} keys");
        assert_eq!(ends[..3], left, "{keys} keys: {ends:?}");
    }
}
