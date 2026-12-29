//! With `volume_iops` and `volume_bytes_per_sec` set, `ebs` issues concurrent read commands for a record larger
//! than one read buffer and a single command for a record that fits.

use std::sync::atomic::Ordering;

use super::{
    Config, DeviceKind, Fetched, LIMITS, Plan, Role, Round, SLOTS, Upload, UploadOutcome, Volume,
    VolumeRecord, configured, created, first_generation, fresh_tests, get, media, nvme_facts,
    object_key, planned, planned_on, put, shared_table, single, single_reach_tenure_on, tenure,
    volume_record,
};
use crate::failover::records::Reach;
use crate::host::Exit;
use crate::net::RequestId;
use crate::net::owner_tests::OWNER;
use crate::storage::device::sim::Captured;
use crate::storage::{Operation, PoolKind};

fn stated(operations: u64, bytes: u64) -> Config {
    Config {
        volume_iops: Some(operations),
        volume_bytes_per_sec: Some(bytes),
        volume_bytes: 1 << 27,
        keys_max: 64,
        endpoint: OWNER.endpoint,
        ..configured()
    }
}

const LARGE: usize = 253_888;
/// `RECORD` spans 497 512-byte blocks and exceeds `LARGE` by 576 bytes.
const RECORD: u32 = 254_464;
const SMALL: usize = 1_024;

#[derive(Debug, Default, PartialEq, Eq)]
struct Standing {
    /// `ended` counts GETs that completed while the device held commands.
    ended: usize,
    /// `reads` lists each held read command length in ascending order with its count.
    reads: Vec<(u32, usize)>,
    /// `whole` counts the GETs that returned the `LARGE` object's bytes and the `SMALL` object's bytes.
    whole: (usize, usize),
}

/// The plan of `config` on a fresh volume: over a device of `kind` `nvme` with a shard record of single reach, and over the shared volume of `ebs` otherwise.
fn laid(kind: DeviceKind, config: &Config) -> (Plan, Volume) {
    if kind != DeviceKind::Nvme {
        let plan = planned(config).expect("the configuration plans");
        let volume = Volume::fresh(&plan, config.volume_bytes);
        return (plan, volume);
    }
    let plan = planned_on(config, kind).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    (plan, volume)
}

fn serve(
    kind: DeviceKind,
    (plan, volume): (&Plan, &Volume),
    bytes: u64,
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> Exit {
    if kind == DeviceKind::Nvme {
        return single_reach_tenure_on((kind, nvme_facts(bytes)), plan, bytes, volume, script);
    }
    tenure(plan, bytes, (Role::Fresh, volume), (2, false), script).0
}

/// Each of two clients sends `large` GETs of the `LARGE` object and, `behind` rounds later, `small` GETs of the
/// `SMALL` object. At `held == behind + 300`, `hits_at_once` counts held reads by length and then releases the
/// device.
fn hits_at_once(
    (kind, config): (DeviceKind, &Config),
    large: usize,
    (small, behind): (usize, u64),
) -> Standing {
    let (plan, volume) = laid(kind, config);
    SLOTS.set(Some((large + small) as u32 + 1));
    LIMITS.set(Some(config.limits));
    let objects = [vec![0xC3_u8; LARGE], vec![0x5A_u8; SMALL]];
    let mut seeds: [(Upload, Option<UploadOutcome>); 2] = [(None, None), (None, None)];
    type Fetch = Option<(RequestId, Vec<u8>)>;
    type Got = Option<(Fetched, Vec<u8>)>;
    let each = small + large;
    let mut fetches: [Vec<Fetch>; 2] = [vec![None; each], vec![None; each]];
    let mut gets: [Vec<Got>; 2] = [vec![None; each], vec![None; each]];
    let (mut held, mut standing) = (0_u64, Standing::default());
    let script = &mut |round: &mut Round<'_, '_>| {
        if seeds.iter().any(|(_, end)| end.is_none()) {
            let client = &mut round.clients[0];
            for (key, ((upload, end), object)) in (1..).zip(seeds.iter_mut().zip(&objects)) {
                if end.is_none() {
                    *end = put(client, upload, (object_key(key), 0), object, round.now).0;
                }
            }
            return;
        }
        round.pace.set(u64::MAX);
        for (peer, client) in round.clients.iter_mut().enumerate() {
            let lanes = gets[peer].iter_mut().zip(&mut fetches[peer]);
            for (lane, (got, fetch)) in lanes.enumerate() {
                if got.is_none() && (lane >= small || held >= behind) {
                    let key = object_key(if lane < small { 2 } else { 1 });
                    *got = get(client, fetch, key, round.now);
                }
            }
        }
        held += 1;
        if held == behind + 300 {
            standing.ended = gets.iter().flatten().flatten().count();
            let mut lens: Vec<u32> = (round.control.held().iter())
                .filter(|command| command.operation == Operation::Read)
                .map(|command| command.len)
                .collect();
            lens.sort_unstable();
            for len in lens {
                match standing.reads.last_mut() {
                    Some((last, count)) if *last == len => *count += 1,
                    _ => standing.reads.push((len, 1)),
                }
            }
        }
        if held >= behind + 300 {
            round.pace.set(1);
        }
        if gets.iter().flatten().all(Option::is_some) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = serve(kind, (&plan, &volume), config.volume_bytes, script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        seeds.map(|(_, end)| end),
        [Some(UploadOutcome::Published); 2],
        "premise: both objects are published"
    );
    for got in gets.iter().flatten().flatten() {
        let read = |object: &Vec<u8>| *got == (Fetched::Complete, object.clone());
        standing.whole.0 += usize::from(read(&objects[0]));
        standing.whole.1 += usize::from(read(&objects[1]));
    }
    standing
}

fn read_pool(config: &Config) -> (u8, u32, u32, u16, (u32, u32)) {
    let plan = planned(config).expect("the configuration plans");
    let shaped = plan.shaped();
    let pools = plan.dataplane().arena.validate();
    let pool = pools
        .expect("the arena validates")
        .pool(PoolKind::ReadResponse);
    (
        shaped.shape.read_ahead,
        shaped.gets,
        shaped.shape.read_commands,
        plan.depth(),
        (pool.count, pool.buffer_len),
    )
}

#[test]
fn hits_of_the_largest_object_stand_at_the_device_in_the_commands_the_stated_rates_afford() {
    let four = stated(256_000, 4_000_000_000);
    assert_eq!(
        read_pool(&four),
        (3, 128, 128, 192, (1_024, 65_536)),
        "256,000 x 262,144 / 4,000,000,000 = 16.7 commands a buffer, so four: 64 MiB hold 1,024 read \
         buffers of 65,536 bytes, and the table keeps its 128 reads and 128 GETs"
    );
    let last = RECORD - 3 * 65_536;
    for each in [8, 16] {
        assert_eq!(
            hits_at_once((DeviceKind::Ebs, &four), each, (0, 0)),
            Standing {
                ended: 0,
                reads: vec![(last, 2 * each), (65_536, 6 * each)],
                whole: (2 * each, 0),
            },
            "{each} hits of each client: three commands of 65,536 bytes and one of 57,856 for each \
             hit, 64 read commands for 16 hits and all 128 for 32"
        );
    }
    let one = stated(16_000, 4_000_000_000);
    assert_eq!(
        read_pool(&one),
        (0, 70, 70, 96, (256, 262_144)),
        "16,000 x 262,144 / 4,000,000,000 = 1.05 commands a buffer, so one"
    );
    assert_eq!(
        hits_at_once((DeviceKind::Ebs, &one), 8, (0, 0)),
        Standing {
            ended: 0,
            reads: vec![(RECORD, 16)],
            whole: (16, 0),
        }
    );
}

#[test]
fn one_hundred_and_twenty_eight_hits_of_a_small_object_each_stand_at_the_device_in_one_command() {
    assert_eq!(
        hits_at_once(
            (DeviceKind::Ebs, &stated(256_000, 4_000_000_000)),
            0,
            (64, 0)
        ),
        Standing {
            ended: 0,
            reads: vec![(1_536, 128)],
            whole: (0, 128),
        },
        "a record of three blocks is one command, and the plan's 128 GETs hold its 128 read commands"
    );
}

/// The read commands a hit's further parts take are the ones that stand free. 100 small hits and 16 large ones
/// of one round ask 164 commands: each small hit holds one and the large hits the 28 left. 16 large hits that
/// stand whole hold 64, so 64 of 100 small hits behind them stand at the device and 36 wait for a command's end.
/// Behind the hold each hit reads its object.
#[test]
fn small_hits_beside_large_ones_share_the_128_read_commands_and_each_reads_its_object() {
    let config = stated(256_000, 4_000_000_000);
    let beside = hits_at_once((DeviceKind::Ebs, &config), 8, (50, 0));
    let small = |standing: &Standing| {
        (standing.reads.iter())
            .find(|(len, _)| *len == 1_536)
            .copied()
    };
    let commands =
        |standing: &Standing| standing.reads.iter().map(|(_, count)| count).sum::<usize>();
    assert_eq!(
        (
            beside.ended,
            small(&beside),
            commands(&beside),
            beside.whole
        ),
        (0, Some((1_536, 100)), 128, (16, 100)),
        "{beside:?}"
    );
    let behind = hits_at_once((DeviceKind::Ebs, &config), 8, (50, 100));
    assert_eq!(
        behind,
        Standing {
            ended: 0,
            reads: vec![(1_536, 64), (RECORD - 3 * 65_536, 16), (65_536, 48)],
            whole: (16, 100),
        }
    );
}

/// Each of two clients sends `each` PUTs of the `LARGE` object to a device that ends nothing for 300 rounds. The first result lists the held write commands above one unit by length, ascending, each with its count; the second counts the published objects behind the hold.
fn uploads_at_once(
    (kind, config): (DeviceKind, &Config),
    each: usize,
) -> (Vec<(u32, usize)>, usize) {
    let (plan, volume) = laid(kind, config);
    SLOTS.set(Some(2 * each as u32 + 1));
    LIMITS.set(Some(config.limits));
    let object = vec![0xC3_u8; LARGE];
    type Lane = (Upload, Option<UploadOutcome>);
    let mut lanes: [Vec<Lane>; 2] =
        std::array::from_fn(|_| (0..each).map(|_| (None, None)).collect());
    let (mut held, mut writes) = (0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        round.pace.set(if held < 300 { u64::MAX } else { 1 });
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (lane, (upload, end)) in lanes[peer].iter_mut().enumerate() {
                if end.is_none() {
                    let key = object_key((peer * each + lane) as u8 + 1);
                    *end = put(client, upload, (key, 0), &object, round.now).0;
                }
            }
        }
        held += 1;
        if held == 300 {
            let mut lens: Vec<u32> = (round.control.held().iter())
                .filter(|command| command.operation == Operation::Write && command.len > 4_096)
                .map(|command| command.len)
                .collect();
            lens.sort_unstable();
            writes = lens
                .chunk_by(|a, b| a == b)
                .map(|run| (run[0], run.len()))
                .collect();
        }
        if lanes.iter().flatten().all(|(_, end)| end.is_some()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = serve(kind, (&plan, &volume), config.volume_bytes, script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    let ended = lanes.iter().flatten().map(|(_, end)| *end);
    let published = ended.filter(|end| *end == Some(UploadOutcome::Published));
    (writes, published.count())
}

/// A record of 63 units is three commands of 65,536 bytes and one of 61,440 where the stated rates afford four, and one of 258,048 where they afford one. The 61 write slots and the one metadata slot hold every part, so 62 of the 64 parts of 16 uploads stand at the device and the 128 read slots stay with the hits.
#[test]
fn uploads_of_the_largest_object_stand_at_the_device_in_the_commands_the_stated_rates_afford() {
    let four = stated(256_000, 4_000_000_000);
    assert_eq!(
        uploads_at_once((DeviceKind::Ebs, &four), 4),
        (vec![(61_440, 8), (65_536, 24)], 8)
    );
    let (writes, published) = uploads_at_once((DeviceKind::Ebs, &four), 8);
    let commands: usize = writes.iter().map(|(_, count)| count).sum();
    assert_eq!((commands, published), (62, 16), "{writes:?}");
    let one = stated(16_000, 4_000_000_000);
    assert_eq!(
        uploads_at_once((DeviceKind::Ebs, &one), 4),
        (vec![(258_048, 8)], 8)
    );
}

/// A local drive states no rate. A record of 63 units is three commands of 65,536 bytes and one of 61,440: 8 uploads fill the 24 open writes of the plan with the parts that carry no header, and the header's parts follow them. Each upload then publishes.
#[test]
fn on_a_local_drive_an_upload_of_the_largest_object_stands_at_the_device_in_four_write_commands() {
    let config = Config {
        volume_iops: None,
        volume_bytes_per_sec: None,
        ..stated(0, 0)
    };
    let drive = (DeviceKind::Nvme, &config);
    assert_eq!(
        uploads_at_once(drive, 2),
        (vec![(61_440, 4), (65_536, 12)], 4)
    );
    let (writes, published) = uploads_at_once(drive, 4);
    let commands: usize = writes.iter().map(|(_, count)| count).sum();
    assert!(writes.iter().all(|(len, _)| *len <= 65_536), "{writes:?}");
    assert_eq!((commands, published), (24, 8), "{writes:?}");
}

/// A local drive reads the largest object in two commands of its largest transfer, whatever its writes were cut to.
#[test]
fn on_a_local_drive_a_hit_of_the_largest_object_stands_at_the_device_in_two_read_commands() {
    let config = Config {
        volume_iops: None,
        volume_bytes_per_sec: None,
        ..stated(0, 0)
    };
    assert_eq!(
        hits_at_once((DeviceKind::Nvme, &config), 4, (0, 0)),
        Standing {
            ended: 0,
            reads: vec![(RECORD - 131_072, 8), (131_072, 8)],
            whole: (8, 0),
        }
    );
}

/// For one get of the `LARGE` object against a device that answers nothing for 50 turns of the owner: the turn and the length of each read command, in the order of their submits.
fn reads_by_turn(kind: DeviceKind, config: &Config) -> Vec<(u64, u32)> {
    let (plan, volume) = laid(kind, config);
    SLOTS.set(Some(1));
    LIMITS.set(Some(config.limits));
    let object = vec![0xC3_u8; LARGE];
    let (mut upload, mut stored): (Upload, _) = (None, None);
    let (mut fetch, mut asked, mut reads) = (None, 0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let client = &mut round.clients[0];
        if stored.is_none() {
            stored = put(client, &mut upload, (object_key(1), 0), &object, round.now).0;
            round.control.clear_capture();
            return;
        }
        asked += 1;
        round.pace.set(if asked < 50 { u64::MAX } else { 1 });
        for event in &round.control.capture().events {
            if let Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } = event
                && device.byte_len() > 4_096
            {
                reads.push((asked, device.byte_len()));
            }
        }
        round.control.clear_capture();
        if let Some(got) = get(client, &mut fetch, object_key(1), round.now) {
            assert!(got == (Fetched::Complete, object.clone()));
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = serve(kind, (&plan, &volume), config.volume_bytes, script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(stored, Some(UploadOutcome::Published), "premise");
    reads
}

/// Every read of one hit is submitted in one turn, while the device has answered none of them. An owner whose shape kept one command ahead beside four parts sends two and asks the third behind the first one's bytes.
#[test]
fn a_hit_of_the_largest_object_submits_its_reads_in_one_turn_of_the_owner() {
    let local = Config {
        volume_iops: None,
        volume_bytes_per_sec: None,
        ..stated(0, 0)
    };
    let rated = stated(256_000, 4_000_000_000);
    let two = vec![131_072, RECORD - 131_072];
    let four = vec![65_536, 65_536, 65_536, RECORD - 3 * 65_536];
    for (kind, config, lens) in [
        (DeviceKind::Nvme, &local, two),
        (DeviceKind::Ebs, &rated, four),
    ] {
        let reads = reads_by_turn(kind, config);
        let first = reads.first().expect("a read").0;
        assert!(first < 50, "{kind}: premise: the device answers nothing");
        let owed: Vec<_> = lens.into_iter().map(|len| (first, len)).collect();
        assert_eq!(reads, owed, "{kind}");
    }
}
