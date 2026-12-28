use std::time::Instant;

use super::*;
use crate::host::plan::StorageCharges;

type SlowTurn = (u64, usize, u128, (u32, u32, u64));

fn set(name: &str, default: u64) -> u64 {
    let value = std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok());
    value.unwrap_or(default)
}

fn key_counts() -> Vec<u64> {
    let listed = std::env::var("LO_KEYS").unwrap_or_else(|_| "1533858".to_owned());
    let counts = listed
        .split(',')
        .map(|count| count.parse().expect("a key count"));
    counts.collect()
}

#[test]
#[ignore]
fn lo_plan_rows() {
    let object = set("LO_OBJECT", super::super::OBJECT_LIMIT);
    let units_a_key = set("LO_UNITS_A_KEY", 17);
    for keys in key_counts() {
        let largest = object + super::super::METADATA_CAP as u64;
        let layout = match super::super::layout(keys, largest, super::super::SPARE) {
            Ok(layout) => layout,
            Err(refusal) => {
                println!("LO plan keys={keys} layout refused: {refusal}");
                continue;
            }
        };
        let volume_units = keys * units_a_key + layout.units + 1024;
        let volume = set("LO_VOLUME", volume_units * IO_UNIT as u64);
        let (prefix, slot, cap) = (layout.units, layout.slot_units, layout.entries);
        println!(
            "LO plan keys={keys} object={object} volume_bytes={volume} layout_units={prefix} slot_units={slot} \
             entries={cap}"
        );
        let plan = match sized(volume, object, keys) {
            Ok(plan) => plan,
            Err(refused) => {
                println!(
                    "LO plan keys={keys} REFUSED keys={:?}: {}",
                    refused.keys, refused.refusal
                );
                continue;
            }
        };
        let charges = StorageCharges::of(&plan.storage, Some(&plan.index)).expect("the charges");
        let total = charges.total().expect("a total");
        let slots = plan.storage.volume().slot_count;
        let payload = (volume / IO_UNIT as u64 - layout.units) as usize;
        println!(
            "LO engine keys={keys} root={} control={} index={} startup={} total={total} a_key={:.1} slots={slots} \
             payload_units={payload}",
            charges.root,
            charges.control,
            charges.index,
            charges.startup,
            total as f64 / keys as f64
        );
        let guard = (slots.div_ceil(64) + payload.div_ceil(64)) * 8;
        let limits = LoadLimits {
            payload_start: 0,
            payload_end: payload as u64,
            reserve_units: 1,
            slot_count: slots,
            n_max: slots,
            record_chunk_len: 8192,
        };
        let named = NamedCheckpoint {
            units: layout.slot_units,
            ..NamedCheckpoint::default()
        };
        let blocks = delta_blocks(&layout);
        let full = Suffix {
            session: 1,
            start: 0,
            certified: blocks,
            end: blocks,
        };
        let read =
            SlotReader::estimate(&layout, (named, 0, &[full][..]), (&limits, 1), (262_144, 2));
        let bare = SlotReader::estimate(&layout, (named, 0, &[][..]), (&limits, 1), (262_144, 2));
        let mut side = EngineBudget::new(usize::MAX);
        let policy = CapturePolicy::new(plan.capture, 0, &mut side);
        let side_bytes = side.used();
        println!(
            "LO start keys={keys} guard={guard} read_estimate={read:?} read_no_suffix={bare:?} delta_blocks={blocks} \
             attach_at_136={} side_list={side_bytes} policy_ok={}",
            slots * 136,
            policy.is_ok()
        );
        if let Ok(read) = read {
            let sum = read + slots * 136 + 2 * guard + side_bytes;
            println!(
                "LO start keys={keys} sum={sum} a_key={:.1} of_budget={:.3}",
                sum as f64 / keys as f64,
                sum as f64 / super::super::BUDGET as f64
            );
        }
        let empty = crate::storage::volume_fixture::fenced(&[]);
        println!(
            "LO coverage keys={keys} ceiling={} copy_at_ceiling={} copy_at_keys={}",
            super::super::coverage_ceiling(),
            empty.successor_bytes(super::super::coverage_ceiling() as usize, false),
            empty.successor_bytes(keys as usize, false)
        );
    }
}

struct Start {
    reads: u64,
    read_bytes: u64,
    installed: u64,
    start_charge: usize,
    wall_us: u128,
    polls: u64,
    poll_us: u128,
    longest_us: u128,
    longest_at: u64,
    sim_us: u64,
    resident_kb: u64,
}

fn resident_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with("VmRSS:"));
    let field = line.and_then(|line| line.split_whitespace().nth(1));
    field.and_then(|kb| kb.parse().ok()).unwrap_or(0)
}

fn lo_start(plan: &Plan, bytes: u64, members: u32, hold_us: u64) -> Start {
    const STEP_US: u64 = 50;
    let arena = arena_of(plan);
    let platform = match set("LO_LINUX", 0) {
        0 => TestPlatform::heap(4096),
        _ => TestPlatform::linux(),
    };
    platform.ticks(&[Some(1)]);
    let mut storage = plan.storage(platform).expect("the storage");
    let (k0, k1) = HASH_PAIRS[1];
    storage.install_hasher(KeyHasher::with_key_pair(k0, k1));
    let layout = plan.layout();
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let store = media(bytes);
    let device = || sim_attached(sim, Rc::clone(&store), facts_for(bytes, 262_144));
    let formatter = ServingAuthority::fixture();
    let writer = formatter.session().get();
    let start_budget = super::super::lifted("LO_START", BUDGET);
    inline(|| {
        let formatted = plan.storage(TestPlatform::heap(4096)).expect("the storage");
        let (disk, control) = device();
        let attach = Attached::attach(
            &formatted,
            &arena,
            disk,
            ScriptedClock::trusted(),
            formatter,
            plan.depth(),
            TICK,
            &mut EngineBudget::new(start_budget),
        );
        let mut volume = attach.map_err(|(error, _)| error).expect("the attach");
        let (mut asked, mut out) = (false, Vec::with_capacity(16));
        for round in 0..100_000 {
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
    let authority = ServingAuthority::fixture();
    let session = authority.session();
    let early = set("LO_EXPIRY", 0) != 0;
    let entry = |at: u32| {
        let mut key = [0xC7_u8; 32];
        key[..4].copy_from_slice(&at.to_le_bytes());
        CaptureEntry {
            key,
            allocation: u64::from(at) << 32 | 1,
            session: writer,
            version: 1,
            deadline_ns: TEST_EARLIEST
                + if early && at + 1 == members {
                    600_000_000_000
                } else {
                    1_800_000_000_000
                },
            lifetime_ms: 3_600_000,
            extents: vec![ExtentLocator::new(u64::from(at), 1).unwrap().bits()],
            ..CaptureEntry::default()
        }
    };
    let checkpoint = Checkpoint {
        shard: session.shard(),
        session: writer,
        capture: 1,
    };
    let units = {
        let entries: Vec<CaptureEntry> = (0..members).map(entry).collect();
        let encoding = Instant::now();
        let units = encode(Crc32c::detect(), checkpoint, &entries, layout.slot_units)
            .expect("the entries encode");
        println!(
            "LO encode members={members} units={} encode_us={}",
            units.len(),
            encoding.elapsed().as_micros()
        );
        units
    };
    for (unit, encoded) in (0..).zip(&units) {
        let at = layout.prefix_unit(0, unit).expect("a unit of slot 0") as usize * IO_UNIT;
        store.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&encoded[..]);
    }
    let named_units = units.len() as u32;
    drop(units);
    let record = ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        checkpoint: Some(NamedCheckpoint {
            slot: 0,
            session: writer,
            capture: 1,
            units: named_units,
        }),
        ..fresh_tests::shard_record(0)
    };
    let source = WarmSource::new(&record, layout, session, &fenced(&[])).unwrap();
    let mut authority = carrying(authority, source);
    authority.capturing(true);
    let (disk, control) = device();
    inline(|| {
        let clock = ScriptedClock::trusted();
        let mut budget = EngineBudget::new(start_budget);
        let began = Instant::now();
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
        let (mut now, mut reads, mut read_bytes) = (0_u64, 0_u64, 0_u64);
        let (mut holds, mut out, mut read_end) = (Vec::new(), Vec::with_capacity(16), 0_u64);
        let (mut polls, mut poll_us, mut longest_us, mut longest_at) =
            (0_u64, 0_u128, 0_u128, 0_u64);
        let mut peak = 0_usize;
        let (mut slow, mut read_wall) = (Vec::new(), 0_u128);
        while volume.readiness().initializing() {
            assert!(now < 3_600_000_000, "the load never ended");
            now += STEP_US;
            holds.retain(|&(token, due)| {
                let ended = now >= due;
                if ended {
                    control.release(token);
                }
                !ended
            });
            if control.outstanding() > 0 {
                read_end = now;
                read_wall = began.elapsed().as_micros();
            }
            control.tick(64);
            set_clock(&storage, &[Some(now * 1_000)]);
            let turn = Instant::now();
            let _ = volume.poll_storage(now, &mut out);
            let took = turn.elapsed().as_micros();
            polls += 1;
            poll_us += took;
            if took > 1_000 {
                slow.push((polls, took));
            }
            if took > longest_us {
                (longest_us, longest_at) = (took, polls);
            }
            peak = peak.max(budget.used());
            for event in control.capture().events {
                let Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } = event
                else {
                    continue;
                };
                reads += 1;
                read_bytes += u64::from(device.byte_len());
                if hold_us > 0 {
                    control.hold(token);
                    holds.push((token, now + hold_us));
                }
            }
            control.clear_capture();
        }
        let wall_us = began.elapsed().as_micros();
        let tail = slow.len().saturating_sub(48);
        println!(
            "LO start slow_polls={} read_wall_us={read_wall} after_reads_us={} last={:?}",
            slow.len(),
            wall_us - read_wall,
            &slow[tail..]
        );
        let report = volume.recovery_report();
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Open,
            "{report:?}"
        );
        if early {
            lo_expiry(&storage);
        }
        println!(
            "LO start report peak_input={} peak_output={} phases={:?}",
            report.peak_input_bytes, report.peak_output_bytes, report.phases
        );
        Start {
            reads,
            read_bytes,
            installed: report.warm.installed,
            start_charge: peak,
            wall_us,
            polls,
            poll_us,
            longest_us,
            longest_at,
            sim_us: read_end,
            resident_kb: resident_kb(),
        }
    })
}

#[test]
#[ignore]
fn lo_start_rows() {
    let hold_us = set("LO_HOLD_US", 0);
    for keys in key_counts() {
        let layout = super::super::layout(keys, 1024 + 64, super::super::SPARE).expect("a layout");
        let bytes = (keys + layout.units + 4096).next_multiple_of(1 << 18) * IO_UNIT as u64;
        let config = Config {
            volume_bytes: bytes,
            keys_max: keys,
            object_bytes: 1 << 10,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        let members = set("LO_MEMBERS", keys) as u32;
        let before = resident_kb();
        let began = Instant::now();
        let start = lo_start(&plan, bytes, members, hold_us);
        println!(
            "LO start keys={keys} members={members} hold_us={hold_us} reads={} read_bytes={} installed={} \
             start_charge={} wall_us={} polls={} poll_us={} longest_us={} longest_at={} sim_us={} rss_kb={} \
             rss_before_kb={before} whole_us={}",
            start.reads,
            start.read_bytes,
            start.installed,
            start.start_charge,
            start.wall_us,
            start.polls,
            start.poll_us,
            start.longest_us,
            start.longest_at,
            start.sim_us,
            start.resident_kb,
            began.elapsed().as_micros()
        );
    }
}

#[test]
#[ignore]
fn lo_pass_rows() {
    let pace = set("LO_PACE", 10);
    for keys in key_counts() {
        let layout = super::super::layout(keys, 1024 + 64, super::super::SPARE).expect("a layout");
        let bytes = (keys + layout.units + 4096).next_multiple_of(1 << 18) * IO_UNIT as u64;
        let config = Config {
            endpoint: OWNER.endpoint,
            volume_bytes: bytes,
            keys_max: keys,
            object_bytes: 1 << 10,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        let layout = plan.layout();
        let (entries, slot_units) = (layout.entries, layout.slot_units);
        let volume = Volume::fresh(&plan, config.volume_bytes);
        WHOLE_SLOT.set(Some((slot_units, SlotRun::default())));
        let (mut writes, mut reads) = (Vec::new(), Vec::new());
        let (mut last, mut longest, mut rounds) = (Instant::now(), 0_u128, 0_u64);
        let (mut longest_walk, mut longest_write) = (0_u128, 0_u128);
        let began = Instant::now();
        let script = &mut |round: &mut Round<'_, '_>| {
            round.pace.set(pace);
            let took = last.elapsed().as_micros();
            rounds += 1;
            let run = WHOLE_SLOT.get().map(|(_, run)| run).unwrap_or_default();
            if rounds > 2 {
                longest = longest.max(took);
                match (run.started_us, run.given) {
                    (Some(_), None) => longest_walk = longest_walk.max(took),
                    (Some(_), Some(_)) => longest_write = longest_write.max(took),
                    _ => {}
                }
            }
            if let Some((_, slot, units)) = run.given {
                let first = layout.prefix_unit(slot, 0).expect("the slot's first unit");
                let start = first * IO_UNIT as u64;
                let slot = start..start + u64::from(units) * IO_UNIT as u64;
                for event in &round.control.capture().events {
                    match *event {
                        Captured::Submitted {
                            operation: Operation::Write,
                            device,
                            ..
                        } if slot.contains(&device.start()) => writes.push(device.byte_len()),
                        Captured::Submitted {
                            operation: Operation::Read,
                            device,
                            ..
                        } if slot.contains(&device.start()) => reads.push(device.byte_len()),
                        _ => {}
                    }
                }
            }
            round.control.clear_capture();
            last = Instant::now();
        };
        let fresh = (Role::Fresh, &volume);
        let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
        let wall_us = began.elapsed().as_micros();
        let (_, run) = WHOLE_SLOT.take().expect("the case set the slot's units");
        let bytes_of = |commands: &[u32]| commands.iter().map(|&len| u64::from(len)).sum::<u64>();
        println!(
            "LO pass keys={keys} entries={entries} slot_units={slot_units} pace={pace} exit={exit:?} run={run:?} \
             writes={} write_bytes={} reads={} read_bytes={} rounds={rounds} wall_us={wall_us} longest_round_us={longest} \
             longest_walk_us={longest_walk} longest_write_us={longest_write}",
            writes.len(),
            bytes_of(&writes),
            reads.len(),
            bytes_of(&reads)
        );
    }
}

fn lo_expiry(storage: &Storage<TestPlatform>) {
    use crate::storage::WorkBudget;
    let minimum = storage.maintain_minimum();
    let step = |ns: u64| {
        set_clock(storage, &[Some(ns)]);
        storage.expire_step(&mut WorkBudget::new(minimum))
    };
    let (mut below, mut at) = (0_u64, 1_u64 << 50);
    while at - below > 1_000_000_000 {
        let middle = below + (at - below) / 2;
        match step(middle) {
            Ok(report) if report.visited == 0 => below = middle,
            Ok(_) => at = middle,
            Err(error) => {
                println!("LO expiry search refused at {middle}: {error:?}");
                return;
            }
        }
    }
    let (mut calls, mut visited, mut longest_ns) = (0_u64, 0_u64, 0_u128);
    let mut held = 0_u64;
    let began = Instant::now();
    let ended = loop {
        let call = Instant::now();
        let report = step(at + 2_000_000_000);
        longest_ns = longest_ns.max(call.elapsed().as_nanos());
        calls += 1;
        match report {
            Ok(report) => {
                visited += report.visited as u64;
                held += (report.held + report.unpublished) as u64;
                if report.commit.is_some() || report.wrapped || report.visited == 0 {
                    break format!("{report:?}");
                }
            }
            Err(error) => break format!("{error:?}"),
        }
    };
    let walk_ns = began.elapsed().as_nanos();
    println!(
        "LO expiry minimum={minimum} bound_ns={at} calls={calls} visited={visited} held={held} walk_ns={walk_ns} \
         longest_call_ns={longest_ns} ended={ended}"
    );
}

#[test]
#[ignore]
fn lo_resident_pass_rows() {
    let pace = set("LO_PACE", 10);
    for keys in key_counts() {
        let keys_max = keys + 1_024;
        let sized =
            super::super::layout(keys_max, 1024 + 64, super::super::SPARE).expect("a layout");
        let bytes = (keys_max + sized.units + 4096).next_multiple_of(1 << 18) * IO_UNIT as u64;
        let config = Config {
            endpoint: OWNER.endpoint,
            volume_bytes: bytes,
            keys_max,
            object_bytes: 1 << 10,
            ..configured()
        };
        let plan = planned(&config).expect("the sizing plans");
        let layout = plan.layout();
        let volume = Volume::fresh(&plan, bytes);
        let (mut cut, mut rounds) = (None::<Volume>, 0_u64);
        let script = &mut |round: &mut Round<'_, '_>| {
            if cut.is_some() {
                return;
            }
            rounds += 1;
            let record = volume.shard();
            let open = record.checkpoint.is_some() && !record.ancestry.as_slice().is_empty();
            if (open && journal_at_rest(round)) || rounds == CEILING_ROUNDS + 1_000 {
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let (first, _) = tenure(&plan, bytes, (Role::Fresh, &volume), (1, true), script);
        let cut = cut.expect("the first tenure named a checkpoint");
        let record = cut.shard();
        let named = record.checkpoint.expect("a named checkpoint");
        let checkpoint = Checkpoint {
            shard: record.shard,
            session: named.session,
            capture: named.capture,
        };
        let members = set("LO_MEMBERS", keys) as u32;
        let entry = |at: u32| {
            let mut key = [0xC7_u8; 32];
            key[..4].copy_from_slice(&at.to_le_bytes());
            CaptureEntry {
                key,
                allocation: u64::from(at) << 32 | 1,
                session: named.session,
                version: 1,
                deadline_ns: TEST_EARLIEST + 1_800_000_000_000,
                lifetime_ms: 3_600_000,
                extents: vec![ExtentLocator::new(u64::from(at), 1).unwrap().bits()],
                ..CaptureEntry::default()
            }
        };
        let units = {
            let entries: Vec<CaptureEntry> = (0..members).map(entry).collect();
            encode(Crc32c::detect(), checkpoint, &entries, layout.slot_units)
                .expect("the entries encode")
        };
        for (unit, encoded) in (0..).zip(&units) {
            let at = layout
                .prefix_unit(named.slot, unit)
                .expect("a unit of the slot") as usize
                * IO_UNIT;
            cut.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&encoded[..]);
        }
        let slot_units = units.len() as u32;
        drop(units);
        let renamed = ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                units: slot_units,
                ..named
            }),
            ..record
        };
        let key = Key::Shard(record.shard);
        let expect = cut
            .store
            .0
            .borrow()
            .current(&key)
            .expect("a stored record")
            .version;
        let mut raw = cut.store.clone();
        let written = raw.write(
            &key,
            &Write::Exact {
                expect,
                value: renamed.encode(),
            },
        );
        println!(
            "LO resident first={first:?} named={named:?} slot_units={slot_units} written={written:?}"
        );
        let slots = u64::from(layout.entries);
        let walk_turns = slots.div_ceil(41) + 1;
        WHOLE_SLOT.set(Some((
            set("LO_FORCE", 0) as u32 * slot_units,
            SlotRun::default(),
        )));
        let (object, mut upload, mut outcome) = (vec![0x5A_u8; 1_000], None, None);
        let mut last = Instant::now();
        let (mut turn, mut installed, mut started_at, mut proved_at) =
            (0_u64, 0_u64, None::<u64>, None::<u64>);
        let mut phases = [(0_u64, 0_u128, 0_u128); 6];
        let fills_max = set("LO_FILLS", 0) as u32;
        let (mut fill, mut filled, mut fills_from) = (None, 0_u32, None::<(u64, u64)>);
        let (mut fill_outcomes, mut evicted) = ([0_u32; 2], 0_u64);
        let mut slow: Vec<SlowTurn> = Vec::new();
        let slow_ns = u128::from(set("LO_SLOW_NS", 200_000));
        let mut over = [[0_u32; 3]; 6];
        let (mut published_at, mut renamed_to) = (None::<u64>, None);
        let began = Instant::now();
        let script = &mut |round: &mut Round<'_, '_>| {
            round.pace.set(pace);
            let took = last.elapsed().as_nanos();
            turn += 1;
            installed = round.installed;
            let run = WHOLE_SLOT.get().map(|(_, run)| run).unwrap_or_default();
            if outcome.is_none() {
                let client = &mut round.clients[0];
                (outcome, _) = put(client, &mut upload, (object_key(1), 0), &object, round.now);
                last = Instant::now();
                return;
            }
            if run.started_us.is_some() && started_at.is_none() {
                started_at = Some(turn);
                println!("LO resident event started turn={turn} installed={installed}");
            }
            if run.proved.is_some() && proved_at.is_none() {
                proved_at = Some(turn);
                println!("LO resident event proved turn={turn} run={run:?}");
            }
            let phase = match (started_at, proved_at) {
                _ if fills_from.is_some() => 5,
                (None, _) => 0,
                (Some(from), None) if turn - from <= walk_turns => 1,
                (Some(from), None) if turn - from <= walk_turns + 3 => 2,
                (Some(_), None) => 3,
                (Some(_), Some(_)) => 4,
            };
            let (count, sum, most) = &mut phases[phase];
            *count += 1;
            *sum += took;
            *most = (*most).max(took);
            for (bucket, floor) in [50_000, 100_000, 200_000].into_iter().enumerate() {
                over[phase][bucket] += u32::from(took > floor);
            }
            if took > slow_ns {
                let mut ops = (0_u32, 0_u32, 0_u64);
                for event in &round.control.capture().events {
                    if let Captured::Submitted {
                        operation, device, ..
                    } = *event
                    {
                        match operation {
                            Operation::Write => ops.0 += 1,
                            _ => ops.1 += 1,
                        }
                        ops.2 += u64::from(device.byte_len());
                    }
                }
                slow.push((turn, phase, took, ops));
            }
            round.control.clear_capture();
            if let Some(at) = proved_at
                && published_at.is_none()
                && (turn - at).is_multiple_of(1_000)
            {
                let now = cut.shard().checkpoint;
                if now != renamed.checkpoint {
                    (published_at, renamed_to) = (Some(turn), now);
                    println!("LO resident event published turn={turn} now={now:?}");
                }
            }
            if published_at.is_some_and(|at| turn >= at + 5_000) {
                if filled == fills_max {
                    round.stop.store(true, Ordering::Relaxed);
                    if let Some((_, before)) = fills_from {
                        evicted = round.storage.maintain_totals().evicted - before;
                    }
                } else {
                    fills_from.get_or_insert((turn, round.storage.maintain_totals().evicted));
                    let client = &mut round.clients[0];
                    let key = turning_key(3_000_000_000 + filled);
                    let (ended, _) = put(client, &mut fill, (key, 0), &object, round.now);
                    if let Some(ended) = ended {
                        fill_outcomes[usize::from(ended != UploadOutcome::Published)] += 1;
                        filled += 1;
                    }
                }
            }
            last = Instant::now();
        };
        let restart = (Role::Restart, &cut);
        let (exit, warm) = tenure(&plan, bytes, restart, (1, true), script);
        let wall_us = began.elapsed().as_micros();
        let (_, run) = WHOLE_SLOT.take().expect("the case set the slot's units");
        let tail = slow.len().saturating_sub(40);
        println!(
            "LO resident keys={keys} members={members} slots={slots} exit={exit:?} warm={warm} installed={installed} \
             outcome={outcome:?} run={run:?} walk_turns={walk_turns} started_at={started_at:?} proved_at={proved_at:?} \
             published_at={published_at:?} renamed_to={renamed_to:?} turns={turn} wall_us={wall_us}"
        );
        println!(
            "LO resident keys={keys} fills={filled} published_and_other={fill_outcomes:?} evicted={evicted} from={fills_from:?}"
        );
        for (name, (count, sum, most)) in ["idle", "walk", "encode", "write", "publish", "fills"]
            .iter()
            .zip(phases)
        {
            let mean = if count == 0 {
                0
            } else {
                sum / u128::from(count)
            };
            println!(
                "LO resident keys={keys} phase={name} rounds={count} sum_ns={sum} mean_ns={mean} longest_ns={most}"
            );
        }
        println!("LO resident keys={keys} over_50_100_200_us={over:?}");
        println!(
            "LO resident keys={keys} slow_rounds={} last={:?}",
            slow.len(),
            &slow[tail..]
        );
    }
}
