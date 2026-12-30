//! With `volume_iops` and `volume_bytes_per_sec` set, `ebs` issues concurrent read commands for a record larger
//! than one read buffer and a single command for a record that fits.

use std::sync::atomic::Ordering;

use super::{
    Config, Fetched, LIMITS, Role, Round, SLOTS, Upload, UploadOutcome, Volume, configured, get,
    object_key, planned, put, tenure,
};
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

/// Each of two clients sends `large` GETs of the `LARGE` object and, `behind` rounds later, `small` GETs of the
/// `SMALL` object. At `held == behind + 300`, `hits_at_once` counts held reads by length and then releases the
/// device.
fn hits_at_once(config: &Config, large: usize, (small, behind): (usize, u64)) -> Standing {
    let plan = planned(config).expect("the configuration plans");
    SLOTS.set(Some((large + small) as u32 + 1));
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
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
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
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
            hits_at_once(&four, each, (0, 0)),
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
        hits_at_once(&one, 8, (0, 0)),
        Standing {
            ended: 0,
            reads: vec![(RECORD - 512, 16)],
            whole: (16, 0),
        }
    );
}

#[test]
fn one_hundred_and_twenty_eight_hits_of_a_small_object_each_stand_at_the_device_in_one_command() {
    assert_eq!(
        hits_at_once(&stated(256_000, 4_000_000_000), 0, (64, 0)),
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
    let beside = hits_at_once(&config, 8, (50, 0));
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
    let behind = hits_at_once(&config, 8, (50, 100));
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
fn uploads_at_once(config: &Config, each: usize) -> (Vec<(u32, usize)>, usize) {
    let plan = planned(config).expect("the configuration plans");
    SLOTS.set(Some(2 * each as u32 + 1));
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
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
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    let ended = lanes.iter().flatten().map(|(_, end)| *end);
    let published = ended.filter(|end| *end == Some(UploadOutcome::Published));
    (writes, published.count())
}

/// A record of 63 units is three commands of 65,536 bytes and one of 61,440 where the stated rates afford four, and one of 258,048 where they afford one. The 61 write slots and the one metadata slot hold the parts of 15 whole records, so 60 of the 64 parts of 16 uploads stand at the device: the sixteenth record waits for a command for each of its parts. The 128 read slots stay with the hits.
#[test]
fn uploads_of_the_largest_object_stand_at_the_device_in_the_commands_the_stated_rates_afford() {
    let four = stated(256_000, 4_000_000_000);
    assert_eq!(
        uploads_at_once(&four, 4),
        (vec![(61_440, 8), (65_536, 24)], 8)
    );
    let (writes, published) = uploads_at_once(&four, 8);
    let commands: usize = writes.iter().map(|(_, count)| count).sum();
    assert_eq!((commands, published), (60, 16), "{writes:?}");
    let one = stated(16_000, 4_000_000_000);
    assert_eq!(uploads_at_once(&one, 4), (vec![(258_048, 8)], 8));
}

/// How the records of a load left: `runs[n]` counts the ones whose four parts stand in the queue in `n` runs with other records' parts between, and `ended` the uploads that were published.
#[derive(Debug, Default)]
struct Left {
    runs: [usize; 5],
    ended: usize,
    charged: f64,
    /// The rounds that the longest large and the longest small upload took.
    longest: [u64; 2],
}

/// Each of two clients keeps sixteen uploads in flight for 6,000 rounds, `small` of them of the `SMALL` object and the others of the `LARGE` one, over a device that charges as an `io2` volume at its limit was read to: a command is one operation, and a write of 16,384 bytes or more is 0.06 where the last such write ahead of it in the queue is another part of its record. The device ends `rate` operations a round, oldest first, and no command ahead of the fifth round behind its submit.
fn uploads_at_the_limit(rate: f64, small: usize) -> Left {
    const ROUNDS: u64 = 6_000;
    const EACH: usize = 16;
    let config = Config {
        keys_max: 1024,
        volume_bytes: 1 << 29,
        ..stated(64_000, 4_194_304_000)
    };
    let plan = planned(&config).expect("the configuration plans");
    SLOTS.set(Some(EACH as u32 + 1));
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let objects = [vec![0xC3_u8; LARGE], vec![0x5A_u8; SMALL]];
    // Each lane's upload, the round one that is under way began in, and the number of the next.
    let mut lanes: [Vec<(Upload, Option<u64>, usize)>; 2] =
        std::array::from_fn(|_| (0..EACH).map(|_| (None, None, 0)).collect());
    let (mut left, mut now, mut credit) = (Left::default(), 0_u64, 0.0_f64);
    // The large writes in the order of the queue, and for each command its place there and its round.
    let mut queue: Vec<(u64, u32)> = Vec::new();
    let mut sent = std::collections::HashMap::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        now += 1;
        round.pace.set(u64::MAX);
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (lane, (upload, begun, next)) in lanes[peer].iter_mut().enumerate() {
                *begun = begun.or((now <= ROUNDS).then_some(now));
                let Some(since) = *begun else {
                    continue;
                };
                let class = usize::from(lane >= EACH - small);
                let key = object_key(((peer * EACH + lane) * 4 + *next % 4) as u8);
                if let Some(end) = put(client, upload, (key, 0), &objects[class], round.now).0 {
                    assert_eq!(end, UploadOutcome::Published);
                    left.ended += usize::from(now <= ROUNDS);
                    left.longest[class] = left.longest[class].max(now - since);
                    (*upload, *begun, *next) = (None, None, *next + 1);
                }
            }
        }
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in &capture.events {
            if let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = event
            {
                let large = *operation == Operation::Write && device.byte_len() >= 16_384;
                sent.insert(token.raw(), (large.then_some(queue.len()), now));
                if large {
                    queue.push((device.start(), device.byte_len()));
                }
            }
        }
        round.control.clear_capture();
        credit = (credit + rate).min(4.0);
        for command in round.control.held() {
            let known = sent.get(&command.token.raw()).copied();
            if command.posted || known.is_some_and(|(_, at)| now < at + 5) {
                continue;
            }
            let joined = known.and_then(|(place, _)| place).is_some_and(|place| {
                let ahead = place.checked_sub(1).map(|ahead| queue[ahead].0);
                ahead.is_some_and(|ahead| ahead.abs_diff(queue[place].0) <= 3 * 65_536)
            });
            let cost = if joined { 0.06 } else { 1.0 };
            if credit < cost {
                break;
            }
            credit -= cost;
            left.charged += if now <= ROUNDS { cost } else { 0.0 };
            round.control.execute(command.token);
            round.control.post(command.token);
        }
        if now > ROUNDS && lanes.iter().flatten().all(|(_, begun, _)| begun.is_none()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(
        exit,
        Exit::Stopped,
        "each upload ends once no new one begins"
    );
    // The fourth part of a record is the one of 61,440 bytes; the others are the nearest writes at its record's places.
    for (place, &(start, _)) in (queue.iter().enumerate()).filter(|(_, part)| part.1 == 61_440) {
        let near = place.saturating_sub(400)..(place + 400).min(queue.len());
        let mut parts = vec![place];
        parts.extend((1..=3).map(|n| {
            let part = near
                .clone()
                .filter(|&at| queue[at] == (start - n * 65_536, 65_536));
            part.min_by_key(|at| at.abs_diff(place))
                .expect("a part of the record")
        }));
        parts.sort_unstable();
        left.runs[1 + parts
            .windows(2)
            .filter(|pair| pair[1] != pair[0] + 1)
            .count()] += 1;
    }
    left
}

/// At the volume's limit nine in ten records leave whole and the volume charges a record at most 1.3 operations, the journal's among them. An owner whose uploads split where a turn's commands or the free ones end inside a record left four in ten whole here, at 1.95 operations each.
#[test]
fn at_the_limit_nine_in_ten_large_uploads_leave_in_four_parts_side_by_side() {
    for rate in [0.12, 0.16] {
        let left = uploads_at_the_limit(rate, 0);
        let records: usize = left.runs.iter().sum();
        assert!(10 * left.runs[1] >= 9 * records, "{rate}: {left:?}");
        assert!(left.charged <= 1.3 * left.ended as f64, "{rate}: {left:?}");
    }
}

/// Twenty-four large uploads and eight small ones of 1,024 bytes are in flight. The 31 that can be older than one ask at most 1.18 operations each and one for their journal block, 68 in all, which the device ends in 423 rounds; 600 leave the rest to the steps of an upload. Where a whole record held back every other upload, the next one waited by the time it left, and a small upload stood behind them for as long as the load ran.
#[test]
fn an_upload_at_the_limit_waits_for_the_uploads_older_than_it_and_for_no_other() {
    let left = uploads_at_the_limit(0.16, 4);
    assert!(left.longest.iter().all(|rounds| *rounds < 600), "{left:?}");
}
