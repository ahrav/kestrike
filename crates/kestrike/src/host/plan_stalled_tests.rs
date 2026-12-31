use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use super::{
    Config, LIMITS, Role, Round, SLOTS, SOURCES, Upload, UploadOutcome, Volume, WINDOW, configured,
    direct, get, nvme_facts, object_key, planned, planned_on, put, single_reach_serving, tenure,
    turning_key,
};
use crate::bind::DeviceKind;
use crate::host::Exit;
use crate::net::owner_tests::OWNER;
use crate::storage::device::CommandToken;
use crate::storage::device::sim::Captured;
use crate::storage::{IO_UNIT, Operation};

const LARGE: usize = 253_888;
const SMALL: usize = 1_000;
const TWO: usize = 8_000;

/// An `ebs` volume that states this many operations a second, or a local `nvme` drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Ebs(u64),
    Nvme,
}

fn slow() -> Config {
    Config {
        volume_iops: Some(3_000),
        volume_bytes_per_sec: Some(125_000_000),
        volume_bytes: 1 << 28,
        keys_max: 200_000,
        object_bytes: LARGE as u64,
        endpoint: OWNER.endpoint,
        ..configured()
    }
}

/// A volume, the write commands that its owner may hold open, and the rounds between two arrivals.
const SLOW: (On, u32, u64) = (On::Ebs(3_000), 6, 3);

/// A payload write: its first block, counted from the first upload's place, and its blocks.
type Write = (i64, u32);

/// Two small uploads and a large one of client 0 take the owner's six write commands, and the device ends none. Then
/// `line` arrives, one upload of `(client, body)` each third round. The device ends one payload write, the oldest, for
/// each entry of the result, which holds the payload writes the owner sent behind it.
fn sent_behind_each_end(
    (on, open, apart): (On, u32, u64),
    line: &[(usize, usize)],
    ends: usize,
) -> (Vec<Write>, Vec<Vec<Write>>) {
    const REST: u64 = 24;
    let config = Config {
        volume_iops: match on {
            On::Ebs(operations) => Some(operations),
            On::Nvme => None,
        },
        volume_bytes_per_sec: slow().volume_bytes_per_sec.filter(|_| on != On::Nvme),
        volume_bytes: if on == On::Nvme { 1 << 30 } else { 1 << 28 },
        ..slow()
    };
    let plan = match on {
        On::Ebs(_) => planned(&config),
        On::Nvme => planned_on(&config, DeviceKind::Nvme),
    };
    let plan = plan.expect("the configuration plans");
    assert_eq!(plan.shaped().open_writes, open, "premise");
    SLOTS.set(Some(96));
    SOURCES.set(Some(256));
    WINDOW.set(Some(16));
    LIMITS.set(Some(config.limits));
    let volume = match on {
        On::Ebs(_) => Volume::fresh(&plan, config.volume_bytes),
        On::Nvme => direct(DeviceKind::Nvme, &plan, config.volume_bytes),
    };
    let payload = plan.layout().units * IO_UNIT as u64;
    let mut uploads: Vec<(usize, Vec<u8>, Upload, Option<UploadOutcome>)> = (line.iter())
        .map(|&(client, body)| (client, vec![0x5A; body], None, None))
        .collect();
    let (mut seed, mut seeded) = (None, None);
    let mut rounds = 0_u64;
    let mut held: Vec<(CommandToken, Write)> = Vec::new();
    let (mut base, mut sent) = (None, Vec::<Vec<Write>>::new());
    let mut ahead = Vec::new();
    let settled = apart * uploads.len() as u64 + REST;
    let script = &mut |round: &mut Round<'_, '_>| {
        if seeded.is_none() {
            let client = &mut round.clients[1];
            seeded = put(
                client,
                &mut seed,
                (object_key(200), 0),
                &[0x5A; SMALL],
                round.now,
            )
            .0;
            return;
        }
        rounds += 1;
        if rounds == 1 {
            round.control.clear_capture();
        }
        let done = rounds >= settled + REST * (ends as u64 + 1);
        round.pace.set(if done { 1 } else { u64::MAX });
        for event in round.control.capture().events.iter() {
            if let Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } = event
                && device.start() >= payload
            {
                let base = *base.get_or_insert(device.start());
                let block = (device.start() as i64 - base as i64) / IO_UNIT as i64;
                held.push((*token, (block, device.byte_len() / IO_UNIT as u32)));
                if let Some(sent) = sent.last_mut() {
                    sent.push(held[held.len() - 1].1);
                }
            }
        }
        round.control.clear_capture();
        if rounds == settled {
            ahead = held.iter().map(|held| held.1).collect();
        }
        if rounds >= settled && sent.len() < ends && (rounds - settled).is_multiple_of(REST) {
            round.control.post(held.remove(0).0);
            sent.push(Vec::new());
        }
        for (at, (client, body, upload, end)) in uploads.iter_mut().enumerate() {
            if end.is_none() && rounds > apart * at as u64 {
                let client = &mut round.clients[*client];
                let key = (object_key(at as u8 + 1), 0);
                *end = put(client, upload, key, body, round.now).0;
            }
        }
        if uploads.iter().all(|(.., end)| end.is_some()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let exit = match on {
        On::Ebs(_) => tenure(&plan, config.volume_bytes, fresh, (2, false), script).0,
        On::Nvme => {
            let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
            let held = (config.volume_bytes, &volume);
            single_reach_serving(device, &plan, held, (2, None), script)
        }
    };
    SLOTS.set(None);
    SOURCES.set(None);
    WINDOW.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    for (at, (.., end)) in uploads.iter().enumerate() {
        assert_eq!(*end, Some(UploadOutcome::Published), "upload {at}");
    }
    (ahead, sent)
}

#[derive(Debug, Default)]
struct Queue {
    offered: u32,
    published: u32,
    refused: u32,
    /// The most uploads that waited for a place at a client, and the time behind the pass at which none did.
    most: usize,
    empty_us: Option<u64>,
}

/// 4,100 uploads of 1,000 bytes a second and two readers in a loop, for 2.4 s, on a volume that serves its commands one
/// behind another at 3,000 operations and 125 MB a second and answers each 500 microseconds later. From 0.2 s to 1.2 s
/// the volume also serves 207 commands of 262,144 bytes, what a checkpoint pass asks of it in that time.
fn behind_a_pass() -> Queue {
    const PASS: std::ops::Range<u64> = 200_000..1_200_000;
    const END: u64 = 2_400_000;
    let config = slow();
    let plan = planned(&config).expect("the configuration plans");
    let each = (plan.owner.put.peer_small_puts + plan.owner.put.peer_puts) as usize;
    SLOTS.set(Some(each as u32));
    SOURCES.set(Some(64));
    WINDOW.set(Some(16));
    LIMITS.set(Some(config.limits));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let mut lanes: Vec<(Upload, Option<u32>)> = vec![(None, None); 2 * each];
    let mut readers = [(None, None::<u32>), (None, None::<u32>)];
    let (mut waiting, mut read) = (VecDeque::<u32>::new(), VecDeque::<u32>::new());
    let (mut ends, mut free_ns) = (VecDeque::<u64>::new(), 0_u64);
    let (mut from, mut passed) = (None, 0_u64);
    let mut queue = Queue::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        round.control.set_capture_bound(1 << 12);
        if from.is_none() && round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            round.control.clear_capture();
            return;
        }
        let now = round.now - *from.get_or_insert(round.now);
        round.pace.set(u64::MAX);
        if now == 0 {
            round.control.tick(64);
            round.control.clear_capture();
        }
        let mut serve = |len: u64| {
            let service = (len * 8).max(len.div_ceil(262_144) * 333_333);
            free_ns = free_ns.max(now * 1_000) + service;
            free_ns / 1_000 + 500
        };
        while PASS.start + passed * 4_831 < now.min(PASS.end) {
            passed += 1;
            serve(262_144);
        }
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in capture.events.iter() {
            if let Captured::Submitted { device, .. } = event {
                ends.push_back(serve(u64::from(device.byte_len())));
            }
        }
        round.control.clear_capture();
        while ends.front().is_some_and(|&end| end <= now) {
            ends.pop_front();
            round.control.tick(1);
        }
        while now < END && u64::from(queue.offered) * 1_000_000 < now * 4_100 {
            waiting.push_back(queue.offered);
            queue.offered += 1;
        }
        for (at, (upload, name)) in lanes.iter_mut().enumerate() {
            if name.is_none() {
                *name = waiting.pop_front();
            }
            let Some(index) = *name else { continue };
            let client = &mut round.clients[at / each];
            let key = (turning_key(index), 0);
            if let Some(end) = put(client, upload, key, &[0x5A; SMALL], round.now).0 {
                *name = None;
                match end {
                    UploadOutcome::Published => queue.published += 1,
                    _ => queue.refused += 1,
                }
                read.push_back(index);
            }
        }
        for ((fetch, name), client) in readers.iter_mut().zip(round.clients.iter_mut()) {
            if name.is_none() && now < END {
                *name = read.pop_front();
            }
            if let Some(index) = *name
                && get(client, fetch, turning_key(index), round.now).is_some()
            {
                *name = None;
            }
        }
        queue.most = queue.most.max(waiting.len());
        if now >= PASS.end && waiting.is_empty() {
            queue.empty_us.get_or_insert(now - PASS.end);
        }
        let quiet = lanes.iter().all(|(_, name)| name.is_none());
        if now >= END && waiting.is_empty() && quiet && readers.iter().all(|at| at.1.is_none()) {
            round.pace.set(1);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, true), script);
    SLOTS.set(None);
    SOURCES.set(None);
    WINDOW.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    queue
}

/// Of 36 waiting uploads of two blocks, the one freed command writes 32, the 64 blocks of a joined write.
#[test]
fn one_freed_write_command_carries_the_waiting_uploads_behind_its_first_up_to_its_bound() {
    let mut line = vec![(0, TWO); 6];
    line.extend((0..36).map(|at| (at % 2, TWO)));
    let (ahead, sent) = sent_behind_each_end(SLOW, &line, 1);
    assert_eq!(ahead, [(0, 2), (2, 2), (4, 2), (6, 2), (8, 2), (10, 2)]);
    assert_eq!(sent[0][0], (14, 64), "{sent:?}");
}

/// Ten small uploads wait behind a large one of the same client. They leave in one write ahead of the next freed
/// command, and the large one's four parts take each command behind it in their order.
#[test]
fn small_uploads_behind_a_large_one_join_one_write_and_take_none_of_its_commands() {
    let mut line = vec![(0, SMALL); 6];
    line.push((0, LARGE));
    line.extend([(0, SMALL); 10]);
    let (_, sent) = sent_behind_each_end(SLOW, &line, 6);
    assert_eq!(sent[0], [(69, 10)], "{sent:?}");
    let parts = [(22, 16), (38, 16), (54, 15), (6, 16)];
    assert_eq!(sent.concat(), [&[(69, 10)][..], &parts].concat());
}

/// Client 0 holds every write command, and a large upload of each client waits ahead of ten small ones of client 0. The
/// small ones leave in one write. Each part of the two large ones takes a command in the order that the owner gives them
/// with ten writes of the small ones between: the first freed command goes to client 1, which stands below its share.
#[test]
fn small_uploads_that_join_a_write_leave_the_commands_of_a_client_below_its_share_to_it() {
    let mut line = vec![(0, SMALL); 6];
    line.extend([(0, LARGE), (1, LARGE)]);
    line.extend([(0, SMALL); 10]);
    let (_, sent) = sent_behind_each_end(SLOW, &line, 9);
    let first = [(132, 10), (85, 16), (22, 16), (101, 16), (117, 15)];
    let rest = [(69, 16), (38, 16), (54, 15), (6, 16)];
    assert_eq!(sent.concat(), [&first[..], &rest].concat());
}

#[test]
fn an_owner_on_a_slow_volume_holds_no_queue_of_uploads_behind_a_checkpoint_pass() {
    let queue = behind_a_pass();
    assert_eq!(
        (queue.refused, queue.published),
        (0, queue.offered),
        "{queue:?}"
    );
    assert!(queue.most < 100, "{queue:?}");
    assert_eq!(queue.empty_us, Some(0), "{queue:?}");
}

#[test]
fn stalled_uploads_join_on_an_ebs_volume_that_states_fewer_than_64_000_operations_or_none_and_nowhere_else()
 {
    let joins = |kind, volume_iops| {
        let config = Config {
            volume_iops,
            volume_bytes_per_sec: volume_iops.map(|_| 1_000_000_000),
            volume_bytes: 1 << 34,
            ..slow()
        };
        let plan = match kind {
            DeviceKind::Ebs => planned(&config),
            _ => planned_on(&config, kind),
        };
        plan.expect("the configuration plans")
            .owner
            .put
            .joins_stalled
    };
    let ebs = [None, Some(3_000), Some(63_999), Some(64_000), Some(256_000)];
    assert_eq!(
        ebs.map(|operations| joins(DeviceKind::Ebs, operations)),
        [true, true, true, false, false]
    );
    let direct = [DeviceKind::Nvme, DeviceKind::Hdd];
    assert_eq!(direct.map(|kind| joins(kind, None)), [false, false]);
}

/// Eighteen small uploads of two clients by turns, on volumes whose stalled uploads join no write. The rows are the
/// writes of an owner without the joins, in their order. With the joins, one write behind the first end carries the
/// uploads that wait on the `ebs` volume.
#[test]
fn a_fast_ebs_volume_and_an_nvme_drive_send_what_they_sent_without_the_joins() {
    type Sent = (&'static [Write], [&'static [Write]; 4]);
    let fast = On::Ebs(64_000);
    let rows: [((On, u32, u64), Sent); 4] = [
        (
            (fast, 6, 3),
            (
                &[(0, 1), (1, 1), (2, 1), (3, 1), (4, 1), (5, 1)],
                [&[(17, 1)], &[(6, 1)], &[], &[(7, 1), (8, 1), (9, 8)]],
            ),
        ),
        (
            (fast, 6, 0),
            (&[(0, 6), (7, 6), (13, 4), (-1, 1), (6, 1)], [&[]; 4]),
        ),
        (
            (On::Nvme, 24, 3),
            (&[(0, 1), (1, 1), (2, 1)], [&[(3, 15)], &[], &[], &[]]),
        ),
        (
            (On::Nvme, 24, 0),
            (
                &[(0, 6), (7, 6), (13, 4), (-1, 1)],
                [&[], &[(6, 1)], &[], &[]],
            ),
        ),
    ];
    let line = [(0, SMALL), (1, SMALL)].repeat(9);
    for (on, (ahead, behind)) in rows {
        let sent = sent_behind_each_end(on, &line, behind.len());
        assert_eq!(
            (&sent.0[..], &sent.1[..]),
            (ahead, &behind.map(<[Write]>::to_vec)[..]),
            "{on:?}"
        );
    }
}
