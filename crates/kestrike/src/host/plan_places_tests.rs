//! A rated `ebs` plan over a volume that keeps 96 slots free holds 48 PUTs at once.

use std::sync::atomic::Ordering;

use super::{
    Config, DeviceKind, ENGINE_BYTES, Fetched, LIMITS, ROUND_LASTS_US, ROUND_US, Role, Round,
    SLOTS, Upload, UploadOutcome, Volume, configured, domain, fresh_tests, get, journal_at_rest,
    numbered, object_key, planned, planned_on, put, rated, tenure, turning_key, volume_record,
};
use crate::failover::records::{Layout, VolumeRecord};
use crate::host::Exit;
use crate::host::config::RESERVATION_COMMANDS;
use crate::native::rx_ring_for;
use crate::net::Status;
use crate::net::owner_tests::OWNER;
use crate::storage::owner_fixture::write_tokens;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Operation, PoolKind, REPORT_SERVICE_US, ReservationLimits, WorkBudget};

/// The keys of a volume of 98,304 slots: the layout holds 64 slots beyond its keys.
const KEYS: u64 = 98_240;

/// The lab configuration over `keys_max` keys and an `io2` volume of 32,000 operations a second, whose 6 ms
/// are the 192 commands of the queue.
fn rated_lab(keys_max: u64) -> Config {
    Config {
        keys_max,
        volume_iops: Some(32_000),
        endpoint: OWNER.endpoint,
        ..configured()
    }
}

/// The table's depth and the small PUTs stand beside the rule, at volumes of 67,584, 98,304 and 978,469
/// slots, which keep 66, 96 and 955 free. At 32,000 operations a second the table is the queue's: 33 PUTs in
/// a table of 192, then 48 in 179, and a small PUT takes a place for each two free slots past those the large
/// PUTs take, none at 66 and at 96 free slots and the 208 that 48 leave of 256 at 955. At 16,000 operations
/// the table holds the 96 commands of 6 ms, whose 23 write commands hold 23 PUTs at every size, and the
/// small PUTs take the free slots past the 64 spare ones: one place of 66 counts as none, 16 of 96, and the
/// 233 that 23 leave of 256 at 955. With no rate the 4 PUTs stand beside no small one, 16 and 252.
///
/// A ceiling that stayed at 32 fails the first side. A rule that read no free slots gives the lab's plan 48
/// PUTs. A receive pool, an index or marks that kept the figures of 32 fail at their members. Small PUTs
/// counted from the spare slots alone give the plan of 98,304 slots 16 beside its 48, 64 PUTs over 96 free
/// slots, and a need left out of the table gives 16,000 operations the 48 PUTs of the queue.
#[test]
fn a_rated_plan_takes_48_puts_over_98_304_slots_47_over_one_slot_fewer_and_32_over_the_lab_s() {
    let plan = planned(&rated_lab(KEYS)).expect("98,304 slots plan");
    assert_eq!(plan.layout().entries, 98_304 + 6_144);
    assert_eq!(plan.grant().free_slots, Some(96));
    let shaped = plan.shaped();
    let members = (
        shaped.shape.table_depth,
        shaped.shape.read_ops,
        shaped.shape.read_commands,
    );
    assert_eq!(members, (179, 128, 128));
    assert_eq!((shaped.write_commands, shaped.open_writes), (48, 48));
    assert_eq!((shaped.gets, shaped.puts, shaped.maintain), (128, 48, 4));
    assert_eq!((plan.depth(), plan.spdk().queue_depth), (179, 179));
    let tick = plan.tick();
    assert_eq!((tick.submit_burst, tick.terminal_burst), (179, 179));
    assert_eq!(
        (plan.storage.lease_limit(), plan.storage.object_rights()),
        (368, 177)
    );
    let marks = plan.storage.volume().maintenance.expect("watermarks");
    assert_eq!(plan.storage.largest_geometry().total_units(), 63);
    assert_eq!(
        (marks.apart_units, marks.retired_units, marks.low_units),
        (11_151, 6_049 + 1_638, 9_074 + 1_638)
    );
    assert_eq!(marks.min_free_slots, 64 + 6_144);
    assert_eq!(plan.index.fills(), [48], "a fill record for each PUT");
    let storage = plan
        .storage(TestPlatform::heap(4096))
        .expect("the storage initializes");
    let owner = plan.owner(&storage).expect("the plan's caps");
    let shares = (owner.caps.slots, owner.peer_requests, owner.request_slots);
    assert_eq!((shares, owner.common_gets), ((120, 56, 176), 64));
    assert_eq!(
        (owner.put.puts, owner.put.peer_puts, owner.peer_put_reserve),
        (48, 24, 24)
    );
    assert_eq!((owner.serve.slots, owner.serve.replies), (120, 176));
    assert_eq!(owner.maintain_work, 4 * storage.maintain_minimum());
    let dataplane = plan.dataplane();
    let arena = dataplane.arena.validate().expect("the arena validates");
    let pool = |kind| (arena.pool(kind).count, arena.pool(kind).buffer_len);
    assert_eq!(pool(PoolKind::ReadResponse), (256, 262_144));
    assert_eq!(pool(PoolKind::ReceiveWrite), (96, 262_144));
    assert_eq!(pool(PoolKind::PacketReceive), (2_136, 16_384));
    assert_eq!((plan.receive(), dataplane.reserve), (2_136, 600));
    assert_eq!(plan.backing(), Ok(64 << 21));

    let fewer = planned(&rated_lab(KEYS - 1)).expect("98,303 slots plan");
    let shaped = fewer.shaped();
    assert_eq!(fewer.grant().free_slots, Some(95));
    assert_eq!(
        (shaped.puts, shaped.write_commands, fewer.depth()),
        (47, 49, 180)
    );
    assert_eq!(fewer.index.fills(), [47]);
    assert_eq!(fewer.receive(), 600 + 47 * 32);

    let lab = planned(&rated_lab(1_024)).expect("the lab's keys plan");
    let shaped = lab.shaped();
    assert_eq!(lab.grant().free_slots, Some(64));
    assert_eq!(
        (shaped.puts, shaped.write_commands, lab.depth()),
        (32, 61, 192)
    );
    assert_eq!((lab.receive(), lab.backing()), (1_624, Ok(60 << 21)));
    let storage = lab
        .storage(TestPlatform::heap(4096))
        .expect("the storage initializes");
    let owner = lab.owner(&storage).expect("the plan's caps");
    assert_eq!(owner.maintain_work, 4 * storage.maintain_minimum());

    let unstated = Config {
        volume_iops: None,
        ..rated_lab(KEYS)
    };
    let unrated = planned(&unstated).expect("no rate plans");
    let shaped = unrated.shaped();
    assert_eq!((shaped.puts, unrated.depth(), shaped.maintain), (4, 16, 4));
    let unrated_marks = unrated.storage.volume().maintenance.expect("watermarks");
    assert_eq!(unrated_marks.min_free_slots, 64 + 6_144);
    assert_eq!(unrated.receive(), 1_024);
    let storage = unrated
        .storage(TestPlatform::heap(4096))
        .expect("the storage initializes");
    let owner = unrated.owner(&storage).expect("the plan's caps");
    assert_eq!(owner.maintain_work, 4 * storage.maintain_minimum());
    assert_eq!(unrated.layout(), plan.layout());

    let rows = [
        (Some(32_000), 67_520, (33, 0, 192)),
        (Some(32_000), KEYS, (48, 0, 179)),
        (Some(32_000), 978_405, (48, 208, 179)),
        (Some(16_000), 67_520, (23, 0, 96)),
        (Some(16_000), KEYS, (23, 16, 96)),
        (Some(16_000), 978_405, (23, 233, 96)),
        (None, 67_520, (4, 0, 16)),
        (None, KEYS, (4, 16, 16)),
        (None, 978_405, (4, 252, 16)),
    ];
    for (volume_iops, keys_max, held) in rows {
        let config = Config {
            volume_iops,
            ..rated_lab(keys_max)
        };
        let plan = planned(&config).expect("the row plans");
        let shaped = plan.shaped();
        assert_eq!(
            (shaped.puts, shaped.small_puts, plan.depth()),
            held,
            "{volume_iops:?} operations over {keys_max} keys"
        );
    }
}

/// A fence is known to end 186 open writes on a volume whose driver keeps 192 commands, and every plan of the
/// three kinds stays under that count: at most 172 open writes, in a table of at most 192. An `ebs` plan of
/// 32 PUTs at 32,000 stated operations a second or more and every `nvme` plan ask the 192. The greatest count
/// of open writes is that of the `ebs` plan of 32 PUTs at 64,000 operations and 4,194,304,000 bytes a second:
/// its 61 write slots and its metadata slot.
///
/// A plan whose open writes take every idle read slot, with no bound by its PUTs' commands, lets 189 stand
/// open, and an `ebs` driver asked for a queue of 256 gives a table of 195.
#[test]
fn no_plan_of_a_kind_asks_over_192_commands_or_lets_over_172_writes_stand_open() {
    const RATES: [u64; 9] = [
        356, 1_000, 2_834, 16_000, 32_000, 64_000, 172_856, 256_000, 2_000_000,
    ];
    const BYTES: [Option<u64>; 4] = [None, Some(131_072_000), Some(4_194_304_000), Some(1 << 40)];
    let mut stated = vec![(None, None)];
    stated.extend((RATES.iter()).flat_map(|&rate| BYTES.map(|bytes| (Some(rate), bytes))));
    let reached = |kind, rates: &[(Option<u64>, Option<u64>)]| {
        let mut greatest = (0, 0);
        for &(volume_iops, volume_bytes_per_sec) in rates {
            for keys_max in [1_024, KEYS, 978_405] {
                for (object_bytes, deadline_us) in
                    [(1_024, 100_000), (253_888, 100_000), (253_888, 1_000_000)]
                {
                    let limits =
                        ReservationLimits::new(8, RESERVATION_COMMANDS, deadline_us, 200_000);
                    let config = Config {
                        keys_max,
                        object_bytes,
                        volume_bytes: 1 << 40,
                        engine_bytes: 32 * ENGINE_BYTES,
                        volume_iops,
                        volume_bytes_per_sec,
                        limits: limits.expect("the limits validate"),
                        ..configured()
                    };
                    let Ok(plan) = planned_on(&config, kind) else {
                        continue;
                    };
                    let (asked, open) = (plan.spdk().queue_depth, plan.shaped().open_writes);
                    assert!(
                        asked <= 192 && open <= 172,
                        "{kind}: {asked} and {open}: {config:?}"
                    );
                    greatest = (greatest.0.max(asked), greatest.1.max(open));
                }
            }
        }
        greatest
    };
    let unstated = &stated[..1];
    assert_eq!(reached(DeviceKind::Ebs, &stated), (192, 62));
    assert_eq!(reached(DeviceKind::Nvme, unstated), (192, 24));
    assert_eq!(reached(DeviceKind::Hdd, unstated), (48, 29));
}

#[test]
fn the_port_s_receive_ring_and_a_batch_fit_the_reserve_of_every_kind_and_stated_rate() {
    let stated = |keys_max, volume_iops| Config {
        volume_iops,
        ..rated_lab(keys_max)
    };
    let rates = [None, Some(3_000), Some(16_000), Some(32_000), Some(256_000)];
    let mut most = 0;
    for keys in [1_024, KEYS] {
        let volumes = rates.map(|rate| (DeviceKind::Ebs, rate));
        let drives = [(DeviceKind::Nvme, None), (DeviceKind::Hdd, None)];
        for (kind, rate) in volumes.into_iter().chain(drives) {
            let named = format!("{kind:?} of {keys} keys at {rate:?}");
            let plan = planned_on(&stated(keys, rate), kind).expect(&named);
            most = most.max(plan.receive());
            let dataplane = plan.dataplane();
            let ring = rx_ring_for(dataplane.receive, 16_384);
            let wanted = if kind == DeviceKind::Nvme { 1_024 } else { 512 };
            assert_eq!(ring, wanted, "{named}");
            assert!(
                usize::from(ring) + dataplane.batch <= dataplane.reserve as usize,
                "{named}: a ring of {ring} and a batch of {} over a reserve of {}",
                dataplane.batch,
                dataplane.reserve
            );
        }
    }
    assert!(most > 2_047, "no pool passes 2,047 buffers: {most}");
}

/// The configuration of the cases that run a tenure of 48 PUTs: 98,240 keys of 16 KiB objects on 256 MiB,
/// under the Report deadline of [`rated`], which leaves the table 50 microseconds. A volume of 4,000,000
/// operations a second ends 200 commands in them, so the queue of 192 binds the table.
fn of_48_puts() -> Config {
    Config {
        keys_max: KEYS,
        volume_bytes: 1 << 28,
        ..rated(4_000_000)
    }
}

/// 48 PUTs stand in flight at once, each is published, and the 49th is refused by name. The plan over 98,304
/// slots holds 48 PUTs and gives each of two clients 24. Each client sends 24 PUTs of 1,024 bytes, each of a
/// key of its own, while the device answers nothing: the owner then holds the bytes of all 48, and no PUT has
/// ended. A 25th PUT of the first client is refused `RequestPressure`, for its client's places. Behind the hold
/// each of the 48 is published.
///
/// A plan that kept 32 PUTs refuses the first client's 17th, and an index of 32 fill records leaves the 33rd PUT
/// no record.
#[test]
fn forty_eight_puts_in_flight_are_each_published_and_the_forty_ninth_is_refused_for_its_place() {
    const EACH: usize = 24;
    let config = of_48_puts();
    let mut plan = planned(&config).expect("the configuration plans");
    plan.owner.put.ahead = 1;
    let caps = (plan.owner.put.puts, plan.owner.put.peer_puts);
    assert_eq!(
        (plan.shaped().puts, caps, plan.depth()),
        (48, (48, 24), 192)
    );
    SLOTS.set(Some(EACH as u32 + 1));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; 1024];
    let mut uploads: [[Upload; EACH]; 2] = [[None; EACH]; 2];
    let mut ended: [[Option<UploadOutcome>; EACH]; 2] = [[None; EACH]; 2];
    let (mut extra, mut refused): (Upload, Option<UploadOutcome>) = (None, None);
    // The PUTs whose one fragment had left their client and the PUTs that had ended when the 49th was refused.
    let mut standing = None::<(usize, usize)>;
    let mut rounds = 0_u64;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if standing.is_none() {
            round.pace.set(u64::MAX);
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let puts = uploads[peer].iter_mut().zip(&mut ended[peer]);
            for (fill, (upload, end)) in (0_u32..).zip(puts) {
                if end.is_none() {
                    let key = turning_key((peer as u32) << 20 | fill);
                    *end = put(client, upload, (key, 0), &object, round.now).0;
                }
            }
        }
        let supplied = uploads.iter().flatten();
        let supplied = supplied.filter(|upload| matches!(upload, Some((_, true, 1))));
        let supplied = supplied.count();
        if standing.is_none() && supplied == 2 * EACH {
            let key = (turning_key(1 << 24), 0);
            let client = &mut round.clients[0];
            refused = refused.or(put(client, &mut extra, key, &object, round.now).0);
            if refused.is_some() {
                let over = ended.iter().flatten().flatten().count();
                standing = Some((supplied, over));
                round.pace.set(1);
            }
        }
        if ended.iter().flatten().all(Option::is_some) || rounds == 100_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        standing,
        Some((48, 0)),
        "the bytes of each of the 48 PUTs are sent, and none has ended: {rounds} rounds"
    );
    assert_eq!(
        refused,
        Some(UploadOutcome::Failed(Status::RequestPressure)),
        "the 49th PUT"
    );
    assert_eq!(
        ended,
        [[Some(UploadOutcome::Published); EACH]; 2],
        "{rounds} rounds"
    );
}

/// What a load of PUTs on a full volume showed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Loaded {
    /// The counted PUTs that were published.
    published: usize,
    /// The counted PUTs that were refused for want of a slot (`ObjectPressure`), for want of a run
    /// (`StoragePressure`) and with any other end.
    refused: [usize; 3],
    /// The fewest free slots a round read behind the first eviction.
    least_free: usize,
    /// The victims the owner's maintenance evicted.
    evicted: u64,
}

/// A tenure under `config`'s plan in which each of two clients keeps 24 PUTs in flight, each of a key of its
/// own, with bodies of `sizes` bytes in turn. With `seeded`, the storage first holds an object of that many
/// bytes for each key of the configuration, placed ahead of the first PUT. The load counts the `count` PUTs
/// that end behind the owner's first eviction, where the volume is full, and stops behind them.
fn puts_on_a_full_volume(
    config: &Config,
    sizes: &[usize],
    seeded: Option<usize>,
    count: usize,
) -> Loaded {
    const EACH: usize = 24;
    let plan = planned(config).expect("the configuration plans");
    assert_eq!(plan.shaped().puts as usize, 2 * EACH, "premise: 48 PUTs");
    SLOTS.set(Some(EACH as u32));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let bodies: Vec<Vec<u8>> = sizes.iter().map(|size| vec![0x5A_u8; *size]).collect();
    let mut lanes: Vec<(Upload, u32)> = vec![(None, 0); 2 * EACH];
    let (mut next, mut rounds, mut placed) = (0_u32, 0_u64, seeded.is_none());
    let mut seen = Loaded {
        least_free: usize::MAX,
        ..Loaded::default()
    };
    let (mut counted, mut other) = (0_usize, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if let (false, Some(body)) = (placed, seeded) {
            placed = true;
            let work = || WorkBudget::new(1 << 16);
            for n in 0..config.keys_max {
                let reserved = round.storage.reserve(Some(4), Some(body), &mut work());
                let claim = reserved.expect("a claim on a volume with room");
                let Ok(bound) = claim.complete(numbered(n), u64::MAX, &mut work()) else {
                    panic!("object {n} binds");
                };
                assert!(bound.publish(4, &mut work()).is_ok(), "object {n}");
            }
            return;
        }
        let (_, free_slots, _, evicted, _) = domain(round);
        let full = evicted > 0;
        seen.evicted = evicted;
        if full {
            seen.least_free = seen.least_free.min(free_slots);
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (upload, name) in &mut lanes[peer * EACH..][..EACH] {
                if upload.is_none() {
                    next += 1;
                    *name = next;
                }
                let body = &bodies[*name as usize % bodies.len()];
                let key = (turning_key(*name), 0);
                let Some(end) = put(client, upload, key, body, round.now).0 else {
                    continue;
                };
                if !full || counted == count {
                    continue;
                }
                counted += 1;
                match end {
                    UploadOutcome::Published => seen.published += 1,
                    UploadOutcome::Failed(Status::ObjectPressure) => seen.refused[0] += 1,
                    UploadOutcome::Failed(Status::StoragePressure) => seen.refused[1] += 1,
                    ended => {
                        seen.refused[2] += 1;
                        other.get_or_insert(ended);
                    }
                }
            }
        }
        if counted == count || rounds == 400_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        counted, count,
        "{rounds} rounds, {seen:?}, the first other end {other:?}"
    );
    seen
}

/// A full volume under 48 PUTs of the workload's four sizes refuses none for want of a run behind its first
/// turn. The bodies are 8,192, 15,743, 241,011 and 8,076 bytes in turn, each PUT of a key of its own, 24 at
/// once from each of two clients, on a volume of 256 MiB whose 98,304 slots let the plan take 48 PUTs. The
/// payload holds some 2,200 such objects, so the owner evicts from the first turn on. Of the 2,000 PUTs that
/// end behind the first eviction each is published: the low-unit mark and the retired allowance are the
/// plan's for 48 PUTs, and a turn's maintenance is funded with four times the storage's least work.
///
/// Marks that stayed at the figures of 32 PUTs keep too few units free for 48 of the largest size.
#[test]
fn a_full_volume_under_48_puts_of_the_four_sizes_refuses_none_for_want_of_a_run() {
    let config = Config {
        object_bytes: 241_011,
        ..of_48_puts()
    };
    let plan = planned(&config).expect("the configuration plans");
    let largest = plan.storage.largest_geometry().total_units();
    let rest = plan.storage.geometry().payload_units() / 32;
    assert_eq!(
        rest, 1_217,
        "one part in 32 of the payload, under the 1,638 of the least rate"
    );
    let marks = plan.storage.volume().maintenance.expect("watermarks");
    assert_eq!(
        (marks.retired_units, marks.low_units),
        (
            2 * 48 * largest + 1 + rest,
            1 + 48 * largest + 2 * 48 * largest + 1 + rest
        ),
        "the marks of 48 PUTs of {largest} units"
    );
    let seen = puts_on_a_full_volume(&config, &[8_192, 15_743, 241_011, 8_076], None, 2_000);
    assert_eq!((seen.published, seen.refused), (2_000, [0; 3]), "{seen:?}");
    assert!(seen.evicted > 1_000, "the volume turned over: {seen:?}");
}

/// 48 PUTs of one-unit objects on a full volume of 98,304 slots are refused no slot. The storage holds an
/// object of 3,000 bytes for each of its 98,240 keys, so its 64 spare slots and the 6,144 above them are free, the
/// 6,208 of the mark. Each of two clients keeps 24 PUTs of 1,024 bytes in flight, each of a key of its own. Of the
/// 3,000 PUTs that end behind the first eviction each is published, and every round behind it reads 6,160 free
/// slots or more: the 48 PUTs in flight hold one slot each.
///
/// A volume that kept its one slot in 1,024 alone, 96, reads 48 free at its least.
#[test]
fn forty_eight_puts_of_one_unit_objects_on_a_full_volume_of_98_304_slots_are_refused_no_slot() {
    let config = Config {
        volume_bytes: 1 << 30,
        object_bytes: 3_000,
        ..of_48_puts()
    };
    let plan = planned(&config).expect("the configuration plans");
    let marks = plan.storage.volume().maintenance.expect("watermarks");
    assert_eq!(
        (plan.layout().entries, marks.min_free_slots),
        (98_304 + 6_144, 64 + 6_144)
    );
    let seen = puts_on_a_full_volume(&config, &[1_024], Some(3_000), 3_000);
    assert_eq!((seen.published, seen.refused), (3_000, [0; 3]), "{seen:?}");
    assert!(seen.least_free >= 6_208 - 48, "{seen:?}");
}

/// The layout of 98,240 keys of one extent under no stated rate: an entry for each key and each of the 64 spare
/// slots, and 6,144 slots above them, one in 16.
const LAID: Layout = Layout {
    units: 26_592,
    slots: 4,
    slot_units: 2_549,
    entries: 98_304 + 6_144,
};

/// A plan that kept more spare slots for its 48 PUTs holds another layout than the one written out, and its
/// start refuses the volume's record.
#[test]
fn a_volume_laid_out_under_no_rate_starts_warm_under_48_puts_and_under_no_rate_again() {
    const OBJECTS: u8 = 10;
    let rated = of_48_puts();
    let unrated = Config {
        volume_iops: None,
        ..of_48_puts()
    };
    let old = planned(&unrated).expect("no rate plans");
    let new = planned(&rated).expect("the rate plans");
    assert_eq!((old.shaped().puts, old.depth()), (4, 16));
    assert_eq!((new.shaped().puts, new.depth()), (48, 192));
    assert_eq!((old.layout(), new.layout()), (LAID, LAID));
    let record = VolumeRecord {
        layout: LAID,
        ..volume_record()
    };
    let shard = fresh_tests::shard_record(0);
    assert_eq!(
        (old.vet(&record, &shard), new.vet(&record, &shard)),
        (Ok(()), Ok(()))
    );
    let bytes = rated.volume_bytes;
    let volume = Volume::fresh(&old, bytes);
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut published, mut cut) = (None, 0_u8, None::<Volume>);
    let (mut rounds, mut open) = (0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        if !open && rounds % 100 == 0 {
            open = super::opened(&volume);
        }
        if !open {
            assert!(rounds < super::CEILING_ROUNDS + 1_000, "no checkpoint");
            return;
        }
        if published < OBJECTS {
            let (key, client) = (object_key(published + 1), &mut round.clients[0]);
            match put(client, &mut upload, (key, 0), &object, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => published += 1,
                Some(other) => panic!("a PUT ended {other:?} behind {published} publications"),
            }
            return;
        }
        if journal_at_rest(round) {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    tenure(&old, bytes, (Role::Fresh, &volume), (1, true), script);
    let filled = cut.expect("the power was cut behind the ten PUTs");

    // A restart over `held` under `plan`: the entries its warm load installed, what it read of each object and
    // what its maintenance removed. It is cut once it named a checkpoint of its own and read every object.
    let restarted = |plan: &super::Plan, held: &Volume| {
        let session = |volume: &Volume| volume.shard().checkpoint.map(|named| named.session);
        let before = session(held);
        let (mut rounds, mut named, mut idle) = (0_u64, false, 0_u32);
        let (mut fetch, mut fetched) = (None, Vec::new());
        let (mut installed, mut removed, mut cut) = (None, None, None::<Volume>);
        let script = &mut |round: &mut Round<'_, '_>| {
            if cut.is_some() {
                return;
            }
            rounds += 1;
            installed = Some(round.installed);
            if !named {
                named = rounds % 100 == 0 && session(held) != before;
                assert!(rounds < super::CEILING_ROUNDS + 1_000, "no checkpoint");
                return;
            }
            if fetched.len() < usize::from(OBJECTS) {
                let key = object_key(fetched.len() as u8 + 1);
                fetched.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
                return;
            }
            idle += 1;
            if idle == 400 {
                let totals = round.storage.maintain_totals();
                removed = Some((totals.evicted, totals.expired));
                round.control.cut(7);
                cut = Some(held.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let (_, warm) = tenure(plan, bytes, (Role::Restart, held), (1, true), script);
        let cut = cut.expect("the restart was cut behind its reads");
        ((warm, installed, removed, fetched), cut)
    };
    let served = (Fetched::Complete, object);
    let whole = (
        true,
        Some(u64::from(OBJECTS)),
        Some((0, 0)),
        vec![served; usize::from(OBJECTS)],
    );
    let (under_48, turned) = restarted(&new, &filled);
    assert_eq!(under_48, whole, "the restart under 48 PUTs");
    let (under_4, _) = restarted(&old, &turned);
    assert_eq!(under_4, whole, "the restart under no rate again");
}

/// What a tenure under a load of PUTs showed of its Reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Beside {
    /// The most rounds a Report took from the poll that submitted it to the poll that applied it.
    waited: u64,
    /// The Reports the load's rounds applied.
    reports: usize,
    /// The most writes the device held at once.
    held: usize,
    /// The PUTs that ended, and those of them that were published.
    ended: (usize, usize),
}

/// A tenure of 3,000 rounds under `config`'s plan in which each of two clients keeps `each` PUTs of the
/// configuration's largest object in flight, each of a key of its own. The device ends the commands it holds every `pace` rounds, and a
/// Report waits behind the reads and writes the device held when the driver took it. The driver states
/// `config`'s reservation limits.
fn reports_beside_puts(config: &Config, each: usize, pace: u64) -> Beside {
    const LOAD: u64 = 3_000;
    SLOTS.set(Some(each as u32));
    LIMITS.set(Some(config.limits));
    let plan = planned(config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; config.object_bytes as usize];
    let mut lanes: Vec<(Upload, u32)> = vec![(None, 0); 2 * each];
    let mut seen = Beside {
        waited: 0,
        reports: 0,
        held: 0,
        ended: (0, 0),
    };
    // The Reports the driver had taken when the load began, the round each later one was first seen taken, and
    // the answers counted so far. The driver answers its Reports in the order it took them.
    let (mut before, mut taken, mut counted) = (None, Vec::<u64>::new(), 0_usize);
    let (mut rounds, mut next) = (0_u64, 0_u32);
    let script = &mut |round: &mut Round<'_, '_>| {
        let mut registry = volume.registry.borrow_mut();
        let (sent, answered) = (registry.reports(), registry.answered);
        let first = *before.get_or_insert_with(|| {
            registry.behind = Some(round.control.clone());
            round.pace.set(pace);
            counted = answered;
            sent
        });
        drop(registry);
        while first + taken.len() < sent {
            taken.push(rounds);
        }
        while counted < answered {
            if let Some(at) = counted.checked_sub(first) {
                seen.waited = seen.waited.max(rounds - taken[at]);
                seen.reports += 1;
            }
            counted += 1;
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (upload, name) in &mut lanes[peer * each..][..each] {
                if upload.is_none() {
                    next += 1;
                    *name = next;
                }
                let key = (turning_key(*name), 0);
                if let Some(end) = put(client, upload, key, &object, round.now).0 {
                    seen.ended.0 += 1;
                    seen.ended.1 += usize::from(end == UploadOutcome::Published);
                }
            }
        }
        let control = round.control;
        let writes = control.accepted(Operation::Write) - control.delivered(Operation::Write);
        seen.held = seen.held.max(writes);
        rounds += 1;
        if rounds == LOAD {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen
}

/// A Report beside 48 open writes returns inside half its deadline, in the rounds its bound gives the table,
/// as one beside 32 does.
///
/// The driver states a Report deadline of 70,000 microseconds. Half of it less the 5,000 of a Report's own
/// service is 30,000 microseconds, 300 rounds, in which a volume of 32,000 operations a second ends 960
/// commands, so the queue of 192 binds the table. Over 98,304 slots the plan holds 48 PUTs in a table of 179,
/// and over 4,160 slots 32 PUTs in a table of 192. An object of 253,888 bytes takes 63 units, so a command of 64
/// joins no two of them. The device ends the commands it holds every 300 rounds, which hold
/// time for the 31 fragments of each of 48 PUTs at the 16 datagrams of an owner's poll. Under each plan the
/// device holds a write for each PUT at once but one, whose run has room for the first unit of a next one and
/// waits. Each Report is applied 300 rounds behind its submit at the most, and each PUT that ends is published.
///
/// A poll that took 8 terminals would leave a Report's terminal behind the writes' and apply it polls later.
#[test]
fn each_report_beside_48_open_writes_returns_inside_half_its_deadline_as_beside_32() {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 70_000, 100).unwrap();
    let half = (limits.report_timeout() / 2 - REPORT_SERVICE_US) / super::ROUND_US;
    assert_eq!(half, 300);
    let stating = |keys_max: u64| Config {
        limits,
        keys_max,
        volume_bytes: 1 << 28,
        object_bytes: 253_888,
        ..rated(32_000)
    };
    let rows = [(KEYS, 24, (48, 179)), (4_096, 16, (32, 192))].map(|(keys, each, shape)| {
        let config = stating(keys);
        let plan = planned(&config).expect("the configuration plans");
        assert_eq!((plan.shaped().puts, plan.depth()), shape, "{keys} keys");
        let seen = reports_beside_puts(&config, each, half);
        assert!(
            (2 * each - 1..=2 * each).contains(&seen.held),
            "{keys} keys: {seen:?}"
        );
        assert!(seen.waited <= half && seen.reports >= 15, "{seen:?}");
        assert!(
            seen.ended.0 >= 200 && seen.ended.0 == seen.ended.1,
            "{keys} keys: {seen:?}"
        );
        seen.waited
    });
    assert!(rows.iter().all(|waited| *waited <= half), "{rows:?}");
}

/// The rounds of five microseconds between the first frame of each small upload and its answer. One upload begins every
/// `every` rounds on a volume that states `operations`. A write of another upload stands at the device throughout, and a
/// further upload has its grant and sends no byte, so company for each write is always on its way.
fn answers_beside_an_upload_on_its_way(operations: Option<u64>, every: u64) -> Vec<u64> {
    const STREAM: u64 = 6_000;
    let config = Config {
        volume_iops: operations,
        volume_bytes_per_sec: operations.and(rated_lab(KEYS).volume_bytes_per_sec),
        ..rated_lab(KEYS)
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    SLOTS.set(Some(16));
    LIMITS.set(Some(config.limits));
    ROUND_LASTS_US.set(5);
    let object = vec![0x5A_u8; 1_024];
    let (mut held, mut due) = (None, None);
    let mut stands = None;
    let mut before = None;
    let mut stream: Vec<(u64, Upload, u32)> = Vec::new();
    let (mut rounds, mut begun, mut answers) = (0_u64, 0_u32, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let [client, other] = round.clients else {
            unreachable!("two clients")
        };
        if rounds == STREAM {
            return;
        }
        let Some(token) = stands else {
            let _ = put(
                other,
                &mut held,
                (turning_key(1 << 20), 0),
                &object,
                round.now,
            );
            let accepted = round.control.accepted(Operation::Write);
            if *before.get_or_insert(accepted) < accepted {
                stands = write_tokens(round.control).last().copied();
                round.control.hold(stands.expect("the accepted write"));
                round.pace.set(1);
            } else {
                round.pace.set(8);
            }
            return;
        };
        if !matches!(due, Some((_, true, _))) {
            let _ = put(
                other,
                &mut due,
                (turning_key(2 << 20), 0),
                &object,
                round.now,
            );
            return;
        }
        rounds += 1;
        if rounds.is_multiple_of(every) {
            begun += 1;
            stream.push((rounds, None, begun));
        }
        stream.retain_mut(|(from, upload, key)| {
            let (end, _) = put(client, upload, (turning_key(*key), 0), &object, round.now);
            if let Some(end) = end {
                assert_eq!(end, UploadOutcome::Published);
                answers.push(rounds - *from);
            }
            end.is_none()
        });
        if rounds == STREAM {
            round.control.release(token);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    ROUND_LASTS_US.set(ROUND_US);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    answers
}

/// 32,000 stated operations are near from 24,000 a second on, 240 in the 10 milliseconds that the owner counts. An upload
/// every 9 rounds is 22,222 a second and one every 8 is 25,000. A write that waits for company leaves 25 microseconds
/// later, five rounds. The owner waits from the first window near the count on and never stops while the load stands.
#[test]
fn a_small_upload_waits_for_one_on_its_way_only_near_the_stated_operations_and_at_every_load_with_none_stated()
 {
    const ALONE: u64 = 5;
    const JOINED: u64 = ALONE + 5;
    for every in [24, 12, 9] {
        let answers = answers_beside_an_upload_on_its_way(Some(32_000), every);
        assert!(answers.len() > 200, "{} answers", answers.len());
        assert!(
            answers.iter().all(|&rounds| rounds == ALONE),
            "{every}: {answers:?}"
        );
    }
    for (operations, every, windows) in [(Some(32_000), 8, 2), (None, 12, 0)] {
        let answers = answers_beside_an_upload_on_its_way(operations, every);
        let first = answers.iter().position(|&rounds| rounds == JOINED);
        let first = first.expect("a write waits");
        let row = format!("{operations:?} every {every}: {answers:?}");
        assert!(first as u64 <= windows * 2_000 / every + 1, "{row}");
        assert!(
            answers[..first].iter().all(|&rounds| rounds == ALONE),
            "{row}"
        );
        assert!(
            answers[first..].iter().all(|&rounds| rounds == JOINED),
            "{row}"
        );
    }
}
