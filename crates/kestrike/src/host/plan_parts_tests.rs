//! With `volume_iops` and `volume_bytes_per_sec` set, `ebs` issues concurrent read commands for a record larger
//! than one read buffer and a single command for a record that fits.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    Config, Fetched, LIMITS, ROUND_US, Role, Round, SLOTS, TURNS, Upload, UploadOutcome, Volume,
    WINDOW, configured, get, object_key, planned, put, tenure,
};
use crate::host::Exit;
use crate::net::link::{Faults, Net, TxRelease};
use crate::net::owner_tests::OWNER;
use crate::net::{RequestId, Status};
use crate::storage::device::sim::{Attempt, Captured, Fault};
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
    /// `whole` counts the GETs of the `LARGE` object and those of the `SMALL` one that returned the bytes of the
    /// object that they asked for.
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
    for lanes in &gets {
        for (lane, got) in lanes.iter().enumerate() {
            let asked = usize::from(lane < small);
            let whole = [&mut standing.whole.0, &mut standing.whole.1];
            let same = (got.as_ref())
                .is_some_and(|(end, body)| *end == Fetched::Complete && *body == objects[asked]);
            *whole.into_iter().nth(asked).expect("two objects") += usize::from(same);
        }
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
    let eight = stated(256_000, 4_000_000_000);
    assert_eq!(
        read_pool(&eight),
        (7, 128, 128, 192, (1_024, 65_536)),
        "256,000 x 262,144 / 4,000,000,000 = 16.7 commands for the longest transfer, so the row's eight over the row's \
         four buffers: 64 MiB hold 1,024 of 65,536 bytes, and the table keeps its 128 reads and 128 GETs"
    );
    let last = RECORD - 7 * 32_768;
    for each in [4, 8] {
        assert_eq!(
            hits_at_once(&eight, each, (0, 0)),
            Standing {
                ended: 0,
                reads: vec![(last, 2 * each), (32_768, 14 * each)],
                whole: (2 * each, 0),
            },
            "{each} hits of each client: seven commands of 32,768 bytes and one of 25,088 for each hit, 64 read \
             commands for 8 hits and all 128 for 16"
        );
    }
    let four = stated(64_000, 4_000_000_000);
    assert_eq!(
        read_pool(&four),
        (3, 128, 128, 192, (1_024, 65_536)),
        "64,000 x 262,144 / 4,000,000,000 = 4.2 commands a buffer, so four: 64 MiB hold 1,024 read \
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
/// of one round ask 228 commands: each small hit holds one, three large hits the eight each that fit in the 28
/// left, and the fourth waits for eight. 8 large hits that stand whole hold 64, so 64 of 100 small hits behind
/// them stand at the device and 36 wait for a command's end. Behind the hold each hit reads its object.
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
        (0, Some((1_536, 100)), 124, (16, 100)),
        "{beside:?}"
    );
    let behind = hits_at_once(&config, 4, (50, 100));
    assert_eq!(
        behind,
        Standing {
            ended: 0,
            reads: vec![(1_536, 64), (RECORD - 7 * 32_768, 8), (32_768, 56)],
            whole: (8, 100),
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

/// A record of 63 units is seven commands of 32,768 bytes and one of 28,672 where at most 16 other writes stand open or are owed on a volume of 256,000 operations. It is three of 65,536 and one of 61,440 beside more and on a volume of 64,000, and one of 258,048 where the rates afford one. Of eight uploads that arrive together three find 0, 8 and 16 others and leave in eight. The 61 write slots and the one metadata slot hold every part, so 62 of the parts of 16 uploads stand at the device and the 128 read slots stay with the hits.
#[test]
fn uploads_of_the_largest_object_stand_at_the_device_in_the_commands_the_stated_rates_afford() {
    let fast = stated(256_000, 4_000_000_000);
    assert_eq!(
        uploads_at_once(&fast, 4),
        (
            vec![(28_672, 3), (32_768, 21), (61_440, 5), (65_536, 15)],
            8
        )
    );
    let (writes, published) = uploads_at_once(&fast, 8);
    let commands: usize = writes.iter().map(|(_, count)| count).sum();
    assert_eq!((commands, published), (62, 16), "{writes:?}");
    let four = stated(64_000, 4_000_000_000);
    assert_eq!(
        uploads_at_once(&four, 4),
        (vec![(61_440, 8), (65_536, 24)], 8)
    );
    let one = stated(16_000, 4_000_000_000);
    assert_eq!(uploads_at_once(&one, 4), (vec![(258_048, 8)], 8));
}

/// One client puts a body of each of `lengths` bytes and reads it back. Returns the write and the read commands that
/// each body took of the payload.
fn commands_of<const N: usize>(config: &Config, lengths: [usize; N]) -> [(usize, usize); N] {
    let plan = planned(config).expect("the configuration plans");
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let payload = plan.layout().units * crate::storage::IO_UNIT as u64;
    let object = vec![0xC3_u8; LARGE];
    let mut commands = [(0, 0); N];
    let (mut lane, mut upload, mut end, mut fetch) = (0, None, None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&len) = lengths.get(lane) else {
            return;
        };
        for event in &round.control.capture().events {
            match event {
                Captured::Submitted {
                    operation, device, ..
                } if device.start() >= payload => match operation {
                    Operation::Write => commands[lane].0 += 1,
                    Operation::Read => commands[lane].1 += 1,
                },
                _ => {}
            }
        }
        round.control.clear_capture();
        let (client, key) = (&mut round.clients[0], object_key(lane as u8 + 1));
        if end.is_none() {
            end = put(client, &mut upload, (key, 0), &object[..len], round.now).0;
        } else if let Some(got) = get(client, &mut fetch, key, round.now) {
            assert!(
                got == (Fetched::Complete, object[..len].to_vec()),
                "{len} bytes"
            );
            assert_eq!(end, Some(UploadOutcome::Published), "{len} bytes");
            (lane, upload, end, fetch) = (lane + 1, None, None, None);
            round.stop.store(lane == N, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, false), script);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    commands
}

/// An operator counts a volume's commands by the lengths of the sizing page. By hand: a record is its body behind 108
/// bytes, 4 for each 8,192 bytes of the body begun and 4 more, so bodies of 65,392, 130,896 and 196,400 bytes fill records
/// of 65,536, 131,072 and 196,608, and each next one goes past that length. A count of one read a hit holds at the first
/// rate alone.
#[test]
fn a_body_of_each_length_takes_the_commands_that_the_sizing_page_counts_at_the_stated_rates() {
    let lengths = [
        20_000, 65_392, 66_000, 130_896, 131_500, 196_400, 197_000, LARGE,
    ];
    let rows = [
        (16_000, [(1, 1); 8]),
        (
            32_000,
            [
                (1, 1),
                (1, 1),
                (1, 1),
                (1, 1),
                (2, 2),
                (2, 2),
                (2, 2),
                (2, 2),
            ],
        ),
        (
            64_000,
            [
                (1, 1),
                (1, 1),
                (1, 2),
                (1, 2),
                (3, 3),
                (3, 3),
                (4, 4),
                (4, 4),
            ],
        ),
        (
            256_000,
            [
                (1, 1),
                (1, 1),
                (1, 2),
                (1, 2),
                (5, 3),
                (6, 3),
                (7, 7),
                (8, 8),
            ],
        ),
    ];
    for (operations, counted) in rows {
        let config = stated(operations, 4_194_304_000);
        assert_eq!(
            commands_of(&config, lengths),
            counted,
            "{operations} operations a second"
        );
    }
}

/// The hits of [`hits_at_nine_tenths`]: what was offered, the outcomes other than the whole object, the most hits
/// open at once, and the bytes and the longest wait of the volume's commands.
#[derive(Debug, Default)]
struct Carried {
    offered: usize,
    whole: usize,
    other: usize,
    first_other: Option<(u64, Fetched)>,
    most_open: usize,
    read_bytes: u64,
    commands: usize,
    most_out: usize,
    /// The most read buffers that the open hits can hold, one for each of their commands.
    most_buffers: usize,
    /// The rounds that the hits of the largest size stood open in all, from their GET to their last byte, and their count.
    largest: (u64, u64),
}

const FOUR_SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_011];
/// The rounds of 100 microseconds in which hits are offered.
const OFFERED_ROUNDS: u64 = 800;
/// The 90th percentile of a raw read of a large body in eight commands, at nine tenths of a volume of 256,000 operations.
const ANSWER_US: u64 = 505;

/// Hits of [`FOUR_SIZES`] in equal parts at `rate` a second, over a volume that serves its commands one behind another
/// at the rates `(operations, bytes)` and answers each [`ANSWER_US`] behind its service. A round stands for eight turns
/// of the owner and of each client.
fn hits_at_nine_tenths(config: &Config, (operations, bytes): (u64, u64), rate: u64) -> Carried {
    let plan = planned(config).expect("the configuration plans");
    let each = plan.owner.follow.peer_followers as usize;
    SLOTS.set(Some(each as u32));
    WINDOW.set(Some(32));
    TURNS.set(8);
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let objects = FOUR_SIZES.map(|len| vec![len as u8; len]);
    let mut seeds: [(Upload, Option<UploadOutcome>); 4] = [(None, None); 4];
    type Fetch = Option<(RequestId, Vec<u8>)>;
    let mut lanes: Vec<(Fetch, Option<(usize, u64)>)> = vec![(None, None); 2 * each];
    let mut ends = VecDeque::<u64>::new();
    let (mut free_ns, mut rounds, mut from) = (0_u64, 0_u64, 0_u64);
    let (mut carried, mut started) = (Carried::default(), 0_usize);
    let script = &mut |round: &mut Round<'_, '_>| {
        round.control.set_capture_bound(1 << 12);
        if seeds.iter().any(|(_, end)| end.is_none()) {
            let client = &mut round.clients[0];
            for (key, ((upload, end), object)) in (1..).zip(seeds.iter_mut().zip(&objects)) {
                if end.is_none() {
                    *end = put(client, upload, (object_key(key), 0), object, round.now).0;
                }
            }
            round.control.clear_capture();
            return;
        }
        let now = round.now;
        if rounds == 0 {
            from = now;
            round.pace.set(u64::MAX);
            round.control.tick(64);
            round.control.clear_capture();
        }
        rounds += 1;
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in capture.events.iter() {
            let Captured::Submitted {
                operation, device, ..
            } = event
            else {
                continue;
            };
            let len = u64::from(device.byte_len());
            let served = (len * 1_000_000_000 / bytes).max(1_000_000_000 / operations);
            free_ns = free_ns.max(now * 1_000) + served;
            ends.push_back(free_ns / 1_000 + ANSWER_US);
            if *operation == Operation::Read {
                carried.read_bytes += len;
                carried.commands += 1;
            }
        }
        carried.most_out = carried.most_out.max(ends.len());
        round.control.clear_capture();
        while ends.front().is_some_and(|end| *end <= now) {
            ends.pop_front();
            round.control.tick(1);
        }
        let offered = (now - from).min(OFFERED_ROUNDS * ROUND_US) * rate / 1_000_000;
        carried.offered = offered as usize;
        for client in round.clients.iter_mut() {
            for _ in 1..TURNS.get() {
                client.poll(now);
            }
        }
        let (mut open, mut buffers) = (0, 0);
        for (at, (fetch, asked)) in lanes.iter_mut().enumerate() {
            if asked.is_none() && started < carried.offered {
                (*asked, started) = (Some((started % 4, rounds)), started + 1);
            }
            let Some((size, since)) = *asked else {
                continue;
            };
            open += 1;
            buffers += if size == 3 { 8 } else { 1 };
            let client = &mut round.clients[at / each];
            let key = object_key(size as u8 + 1);
            if let Some((outcome, read)) = get(client, fetch, key, now) {
                *asked = None;
                if size == 3 {
                    carried.largest.0 += rounds - since;
                    carried.largest.1 += 1;
                }
                match outcome == Fetched::Complete && read == objects[size] {
                    true => carried.whole += 1,
                    false => {
                        carried.other += 1;
                        carried.first_other.get_or_insert((rounds, outcome));
                    }
                }
            }
        }
        carried.most_open = carried.most_open.max(open);
        carried.most_buffers = carried.most_buffers.max(buffers);
        if rounds > OFFERED_ROUNDS && open == 0 && started == carried.offered {
            round.pace.set(1);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    WINDOW.set(None);
    TURNS.set(1);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    carried
}

/// Hits of four sizes at nine tenths of a volume of 256,000 operations and 4,194,304,000 bytes a second. A hit of the
/// largest size takes eight of the 128 read commands, 151,300 commands a second in all, so the reads stand free of a
/// refusal while a command takes 845 microseconds in the mean. An owner that kept 16 GETs, one for each eight of its
/// read commands, refuses hits here.
#[test]
fn an_ebs_owner_at_nine_tenths_of_its_volume_refuses_no_hit_whose_largest_bodies_leave_in_eight() {
    let config = stated(256_000, 4_194_304_000);
    // Each body behind its header of 108 bytes and 4 a window, to the end of its last block of 512 bytes.
    let read: u64 = [8_192, 8_704, 15_872, 241_664].iter().sum();
    let rate = 4_194_304_000 * 9 / 10 * 4 / read;
    let carried = hits_at_nine_tenths(&config, (256_000, 4_194_304_000), rate);
    let row = format!("{rate} hits a second: {carried:?}");
    println!("{row}");
    assert!(
        carried.offered > 4_000 && carried.commands * 4 > carried.offered * 10,
        "premise: {row}"
    );
    assert_eq!(carried.other, 0, "{row}");
    assert_eq!(carried.whole, carried.offered, "{row}");
    assert!(
        carried.most_buffers <= 1_024 / 2,
        "half the pool stands free: {row}"
    );
}

/// What 128 GETs of the `LARGE` object met whose clients sent no receipt while the device ended every command.
#[derive(Debug, Default)]
struct FullHouse {
    /// The read commands that ended before the first receipt passed: with five commands of the broken read held at the
    /// device, and behind their release.
    ended: [usize; 2],
    whole: usize,
    /// The outcomes of the GETs that read no whole object.
    other: Vec<Fetched>,
    /// The outcome of the GET that came behind the 128.
    past: Option<Fetched>,
}

fn release(nets: &[Rc<RefCell<Net<'_>>>], mode: TxRelease) {
    for net in nets {
        net.borrow_mut().set_tx_release(mode);
    }
}

/// Two clients ask the `LARGE` object 64 times each while the device holds every command, and one of them once more.
/// Then the device ends its commands, and for 300 rounds no datagram of a client passes. With `broken` that window of the
/// fourth command of one read fails its check just before. For the first 200 rounds the network card keeps the bytes of
/// that read's first three commands, and its second look and its last four commands stay at the device.
fn full_house(config: &Config, broken: Option<u64>) -> FullHouse {
    const HELD: u64 = 30;
    const EACH: usize = 64;
    let plan = planned(config).expect("the configuration plans");
    SLOTS.set(Some(EACH as u32 + 1));
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0xC3_u8; LARGE];
    let (mut seed, mut seeded) = (None, None);
    type Fetch = Option<(RequestId, Vec<u8>)>;
    let mut lanes: Vec<(Fetch, bool)> = vec![(None, false); 2 * EACH + 1];
    let (mut rounds, mut before) = (0_u64, 0);
    let mut house = FullHouse::default();
    let mut stays = Vec::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        if seeded.is_none() {
            round.control.record_attempts();
            let client = &mut round.clients[0];
            seeded = put(client, &mut seed, (object_key(1), 0), &object, round.now).0;
            return;
        }
        rounds += 1;
        if rounds == 1 {
            before = round.control.delivered(Operation::Read);
        }
        let still = HELD + if broken.is_some() { 25 } else { 0 };
        round.pace.set(if rounds <= still { u64::MAX } else { 1 });
        if rounds == HELD && broken.is_some() {
            let held = round.control.held();
            let lens = held.iter().map(|command| command.len).take(8);
            assert!(
                lens.eq([32_768; 7].into_iter().chain([25_088])),
                "premise: the eight commands of one read"
            );
            stays.extend(held[..8].iter().map(|command| command.token));
            release(round.nets, TxRelease::Withheld);
            for token in stays.drain(..3) {
                round.control.post(token);
            }
        }
        if let Some(window) = broken.filter(|_| rounds == HELD + 20) {
            let kept: usize = round.nets.iter().map(|net| net.borrow().nic_held()).sum();
            assert_eq!(
                kept, 13,
                "premise: of three commands the card keeps 11 fragments, two of them over a buffer's end"
            );
            // It reads the record's last windows for its own, which hold the same bytes up to the record's short one.
            let writes = round.control.attempts();
            let whole = |write: &&Attempt| write.bytes.ends_with(&[0xC3; 8_192]);
            let record = writes.iter().filter(whole).map(|write| write.start).min();
            let source = record.expect("premise: its writes") + (31 - window) * 8_192;
            let other = Fault::MisdirectedRead { source };
            let fourth = stays.remove(0);
            round.control.fault(fourth, other);
            round.control.post(fourth);
        }
        if rounds == still && broken.is_some() {
            let held = round.control.held();
            assert_eq!(held.len(), 125, "premise: the second look alone is new");
            stays.push(held[124].token);
            for token in &stays {
                round.control.hold(*token);
            }
            release(round.nets, TxRelease::AtDelivery);
        }
        let silent = still..still + 300;
        // Behind this round nothing of a client reaches the owner, and the losses end with the stretch.
        if rounds == silent.start || rounds == silent.end {
            let loss = if rounds == silent.start { 100 } else { 0 };
            for net in round.nets {
                let faults = Faults {
                    loss,
                    ..Faults::default()
                };
                net.borrow_mut().set_faults(1, faults);
            }
        }
        for (at, end) in [still + 200, silent.end].into_iter().enumerate() {
            if rounds == end {
                house.ended[at] = round.control.delivered(Operation::Read) - before;
                for net in round.nets {
                    net.borrow_mut().release_tx();
                }
                for token in stays.drain(..) {
                    round.control.release(token);
                }
            }
        }
        for (lane, (fetch, ended)) in lanes.iter_mut().enumerate() {
            let past = lane == 2 * EACH;
            if *ended || past && rounds < 20 {
                continue;
            }
            let client = &mut round.clients[lane % 2];
            if let Some((outcome, bytes)) = get(client, fetch, object_key(1), round.now) {
                *ended = true;
                match (past, outcome == Fetched::Complete && bytes == object) {
                    (true, _) => house.past = Some(outcome),
                    (false, true) => house.whole += 1,
                    (false, false) => house.other.push(outcome),
                }
            }
        }
        if lanes.iter().all(|(_, ended)| *ended) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(seeded, Some(UploadOutcome::Published), "premise");
    house
}

/// The plan keeps eight read buffers for a GET of the largest object, so its 1,024 back 128 GETs: with every buffer held by
/// a client that sends no receipt, each read has read its last command. The GET past the 128 is refused, and no other
/// one is.
///
/// The second look at a command whose first window failed its check takes the buffer that the command gave back. Where a
/// later window failed, the look takes a ninth, and the end of the GET gives the command's own back in the same turn. So
/// the broken read holds eight beside a card that keeps its sent bytes, and the other 127 GETs read to their ends while
/// the look stands at the device.
///
/// A reserve of two buffers and one for each of the seven commands ahead backs 113 GETs, and the owner's start refuses
/// the plan. A pool of one buffer fewer leaves one GET with no command at the device until a receipt comes.
#[test]
fn one_hundred_and_twenty_eight_hits_of_the_largest_object_read_to_their_ends_beside_clients_that_send_no_receipt()
 {
    let config = stated(256_000, 4_000_000_000);
    let refused = Some(Fetched::Pressure(Status::RequestPressure));
    let house = full_house(&config, None);
    assert_eq!(
        (house.ended, house.whole, house.past),
        ([1_024; 2], 128, refused),
        "{house:?}"
    );
    let bad = |end: &Fetched| {
        *end == Fetched::Failed(Status::IntegrityError)
            || *end == Fetched::Incomplete(Status::IntegrityError)
    };
    for window in [0, 2] {
        let house = full_house(&config, Some(window));
        assert_eq!(
            (house.ended, house.whole, house.past),
            ([1_020, 1_025], 127, refused),
            "window {window}: {house:?}"
        );
        assert!(house.other.len() == 1 && bad(&house.other[0]), "{house:?}");
    }
}
