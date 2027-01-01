//! While the store pauses responses, one client fills its PUT share with one-fragment uploads. The tests measure
//! the other client's GET completions during the pause and both clients' PUT publications afterward.

use std::sync::atomic::Ordering;

use super::{
    DeviceKind, Fetched, LAB, LIMITS, OWNER, PUTS, Plan, ROUND_US, Reach, Role, Round, SLOTS,
    SOURCES, STORE_STOPPED, Status, Stepping, Upload, UploadOutcome, Volume, VolumeRecord, WINDOW,
    configured, created, first_generation, fresh_tests, get, hdd_facts, lab, media, nvme_facts,
    object_key, planned, planned_on, put, rotating, shared_table, single, single_reach_tenure,
    single_reach_tenure_on, six_keys, tenure, tenure_under, turning_key, volume_record,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::{FragmentGeometry, PutReport};
use crate::storage::CacheVersion;

const CALM_US: u64 = 20_000;
/// A GET of one fragment takes three rounds: the owner takes the GET in the first and sends the bytes in the second,
/// and the client reads them in the third. A batch that PUT answers fill holds the bytes for one more.
const GET_US: u64 = 4 * ROUND_US;

#[derive(Debug, Default)]
struct Pause {
    most_waiting: u32,
    returned: u64,
    ended: Vec<UploadOutcome>,
    /// `gets[0]` and `gets[1]` store `(count, longest_us)` for GETs that complete before and during the pause, respectively.
    gets: [(u64, u64); 2],
    /// The longest time that a GET sent ahead of the pause's end stood without its object, one that never completed among them.
    oldest_us: u64,
    published_behind: [u64; 2],
    report: Option<PutReport>,
}

fn paused(pause_us: u64) -> (u32, Pause) {
    const KEYS: u32 = 8;
    let config = Config {
        keys_max: 128,
        volume_iops: Some(64_000),
        ..lab().0
    };
    let plan = planned(&config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let each = plan.owner.put.peer_puts;
    SLOTS.set(Some(each + 1));
    SOURCES.set(Some(each + 1));
    LIMITS.set(Some(config.limits));
    let object = vec![0x5A_u8; 4_096];
    let read_key = |n: u32| turning_key(1 << 20 | n);
    let mut seen = Pause::default();
    let mut share: Vec<(Upload, u64, u64)> = vec![(None, 0, 0); each as usize];
    let mut other: Vec<(Upload, u64, u64)> = vec![(None, 0, 0)];
    let (mut laid, mut fetch, mut asked, mut read) = (0_u32, None, 0_u64, 0_u32);
    let (mut from, mut returned) = (None::<u64>, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        let open = round.storage.with_suffix(|log| log.is_open()) == Ok(true);
        if !open || round.stop.load(Ordering::Relaxed) {
            return;
        }
        let [first, second] = &mut round.clients[..] else {
            panic!("two clients");
        };
        if laid < KEYS {
            let named = (read_key(laid), 0);
            let ended = put(second, &mut other[0].0, named, &object, now).0;
            laid += u32::from(ended == Some(UploadOutcome::Published));
            return;
        }
        let began = *from.get_or_insert(now + CALM_US);
        let until = began + pause_us;
        let inside = (began..until).contains(&now);
        STORE_STOPPED.set(inside);
        let puts = PUTS.get().expect("the owner reports its PUTs");
        if now < began {
            returned = puts.ahead_returned;
        } else if inside {
            seen.returned = puts.ahead_returned - returned;
            seen.most_waiting = seen.most_waiting.max(puts.run_waiters);
        }
        if fetch.is_none() {
            asked = now;
        }
        if asked < until {
            seen.oldest_us = seen.oldest_us.max(now - asked);
        }
        if let Some((outcome, bytes)) = get(second, &mut fetch, read_key(read), now) {
            assert_eq!((outcome, bytes == object), (Fetched::Complete, true));
            read = (read + 1) % KEYS;
            if now < until {
                let (count, longest_us) = &mut seen.gets[usize::from(inside)];
                *count += 1;
                *longest_us = (*longest_us).max(now - asked);
            }
        }
        let sides = [(first, &mut share), (second, &mut other)];
        for (side, (client, uploads)) in sides.into_iter().enumerate() {
            for (at, (upload, version, begun)) in uploads.iter_mut().enumerate() {
                if upload.is_none() {
                    *begun = now;
                }
                let named = (turning_key((side << 8 | at) as u32), *version);
                let Some(ended) = put(client, upload, named, &object, now).0 else {
                    continue;
                };
                *version += 1;
                match ended {
                    UploadOutcome::Published => {
                        seen.published_behind[side] += u64::from(*begun >= until);
                    }
                    ended => seen.ended.push(ended),
                }
            }
        }
        if now >= until + CALM_US {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 1_000,
        ..LAB
    };
    let (fresh, serving) = ((Role::Fresh, &volume), (2, Some(stepping)));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    STORE_STOPPED.set(false);
    LIMITS.set(None);
    SOURCES.set(None);
    SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen.report = PUTS.take();
    (each, seen)
}

fn the_other_goes_on(pause_us: u64, each: u32, seen: &Pause) {
    assert_eq!(
        seen.most_waiting,
        each + 1,
        "premise: the share of {each} and the other client's PUT wait at once: {seen:?}"
    );
    let [(calm, calm_us), (inside, inside_us)] = seen.gets;
    assert!(
        calm > 0 && inside > 0,
        "GETs complete ahead of the pause and in it: {seen:?}"
    );
    assert!(
        calm_us.max(inside_us).max(seen.oldest_us) <= GET_US,
        "the answers to PUTs hold a GET for one turn at most: {seen:?}"
    );
    assert!(
        (inside + 1) * CALM_US >= calm * pause_us,
        "beside the same PUTs, GETs under the silent store keep the pace they had under one that answers, less the GET its end cuts: {seen:?}"
    );
    assert!(
        seen.published_behind.iter().all(|&count| count > 0),
        "each client's later PUTs publish: {seen:?}"
    );
}

#[test]
fn a_share_that_waits_under_a_store_silent_for_40_ms_ends_none_and_leaves_the_other_client_its_gets()
 {
    const PAUSE_US: u64 = 40_000;
    let (each, seen) = paused(PAUSE_US);
    the_other_goes_on(PAUSE_US, each, &seen);
    assert_eq!((seen.returned, seen.ended.len()), (0, 0), "{seen:?}");
}

#[test]
fn a_share_that_waits_under_a_silent_store_gives_its_fragments_back_each_60_ms_and_leaves_the_other_client_its_gets()
 {
    const PAUSE_US: u64 = 200_000;
    const HOLD_US: u64 = 60_000;
    let (each, seen) = paused(PAUSE_US);
    the_other_goes_on(PAUSE_US, each, &seen);
    let holds = u64::from(each + 1) * (PAUSE_US / HOLD_US);
    assert_eq!(
        (seen.returned, seen.ended.len() as u64),
        (holds, holds),
        "{HOLD_US} us end each hold and its PUT, three times in {PAUSE_US} us: {seen:?}"
    );
    let pressed = |ended: &UploadOutcome| {
        let room = [Status::StoragePressure, Status::ObjectPressure];
        room.map(UploadOutcome::Failed).contains(ended)
    };
    assert!(seen.ended.iter().all(pressed), "{seen:?}");
}

#[derive(Debug, Default)]
struct Wave {
    /// The most uploads that one turn granted.
    granted: u32,
    /// The turns behind the one with the first grant until no upload waited.
    turns: u64,
}

/// Two clients fill the PUT places of an owner planned for a large table with one-fragment uploads, each sent ahead
/// of its READY, while the store is silent. The silence ends once all of them wait, and gives them their room at once.
fn a_wave_of_grants() -> Wave {
    let (_, config, plan, volume) = super::classed(super::Classed::Ebs, super::CLASSED_KEYS);
    let small = plan.owner.put.peer_small_puts;
    SLOTS.set(Some(small));
    SOURCES.set(Some(small));
    LIMITS.set(Some(config.limits));
    let object = vec![0x5A_u8; 4_096];
    let mut lanes: Vec<(Upload, u64)> = vec![(None, 0); 2 * small as usize];
    let (mut began, mut answered, mut first) = (None::<u64>, None::<u64>, None::<u64>);
    let mut wave = Wave::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        let open = round.storage.with_suffix(|log| log.is_open()) == Ok(true);
        if !open || round.stop.load(Ordering::Relaxed) {
            return;
        }
        let began = *began.get_or_insert(now);
        assert!(
            now < began + 1_000_000,
            "every upload waits, and is granted"
        );
        let waits = PUTS.get().map_or(0, |puts| puts.run_waiters);
        let granted = crate::net::take_granted();
        if answered.is_none() && waits as usize == lanes.len() {
            answered = Some(now);
        } else if answered.is_some() && granted > 0 {
            wave.granted = wave.granted.max(granted);
            wave.turns = (now - *first.get_or_insert(now)) / ROUND_US;
        }
        STORE_STOPPED.set(answered.is_none());
        for (at, (upload, version)) in lanes.iter_mut().enumerate() {
            if upload.is_none() && answered.is_some() {
                continue;
            }
            let client = &mut round.clients[at / small as usize];
            let named = (turning_key(at as u32), *version);
            if let Some(end) = put(client, upload, named, &object, now).0 {
                assert_eq!(end, UploadOutcome::Published);
                *version += 1;
            }
        }
        if answered.is_some() && lanes.iter().all(|(upload, _)| upload.is_none()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 1_000,
        ..LAB
    };
    let (fresh, serving) = ((Role::Fresh, &volume), (2, Some(stepping)));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    STORE_STOPPED.set(false);
    LIMITS.set(None);
    SOURCES.set(None);
    SLOTS.set(None);
    assert_eq!(exit, Exit::Stopped);
    wave
}

#[test]
fn uploads_whose_room_comes_at_once_are_granted_32_a_turn_and_each_is_published() {
    let wave = a_wave_of_grants();
    assert_eq!(wave.granted, 32, "the most of one turn: {wave:?}");
    assert!(
        wave.turns <= 224_u64.div_ceil(32),
        "the turns grant no fewer while uploads wait: {wave:?}"
    );
}

fn local(plan: &Plan, bytes: u64) -> Volume {
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(bytes),
        registry: shared_table(Vec::new()),
    }
}

/// With `put.ahead_large = 1`, the client waits for READY before sending any fragments of a multi-fragment PUT.
#[test]
fn a_planned_owner_on_a_local_nvme_drive_grants_the_largest_body_whole_behind_its_ready() {
    let config = Config {
        volume_bytes: 1 << 25,
        object_bytes: 253_888,
        ..six_keys()
    };
    let words = [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd].map(|kind| {
        let put = planned_on(&config, kind).expect("the kind plans").owner.put;
        (put.ahead.min(1), put.ahead_large, put.window)
    });
    assert_eq!(
        words,
        [(1, 16, 32), (1, 1, 16), (0, 0, 16)],
        "nvme, ebs and hdd"
    );
    let mut plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let (caps, port) = (plan.owner.put, plan.dataplane());
    assert_eq!(
        (caps.puts * caps.ahead_large, port.receive - port.reserve),
        (368, 992)
    );
    WINDOW.set(Some(32));
    SLOTS.set(Some(4));
    SOURCES.set(Some(33));
    let sixteen = [
        (9_192, Some((8_072, 2)), 2),
        (131_072, Some((8_016, 16)), 17),
        (241_011, Some((7_960, 16)), 30),
        (253_888, Some((7_956, 16)), 32),
    ];
    let alone = sixteen.map(|(len, _, fragments)| (len, None, fragments));
    let rows = [(1, alone), (caps.ahead_large, sixteen)];
    for (count, (len, ahead, fragments)) in
        (rows.into_iter()).flat_map(|(count, rows)| rows.map(|row| (count, row)))
    {
        plan.owner.put.ahead_large = count;
        let volume = local(&plan, config.volume_bytes);
        let object = vec![0x5A_u8; len];
        let (mut upload, mut early, mut ended) = (None, (false, None), None);
        let (mut begun, mut granted) = (None, 0);
        let script = &mut |round: &mut Round<'_, '_>| {
            let client = &mut round.clients[0];
            if upload.is_none() {
                begun = (client.put(object_key(1), CacheVersion(0), round.now, 2_000_000)).ok();
                upload = begun.map(|id| {
                    let taken = client.prepare(id, 0, len as u32, 60_000).is_ok();
                    let ahead = client.put_receipt(id).map(|(_, _, grant)| grant);
                    early = (taken, client.put_first(id).zip(ahead));
                    (id, taken, 0)
                });
                return;
            }
            let receipt = begun.and_then(|id| client.put_receipt(id));
            granted = receipt.map_or(0, |(_, _, grant)| grant).max(granted);
            ended = put(client, &mut upload, (object_key(1), 0), &object, round.now).0;
            round.stop.store(ended.is_some(), Ordering::Relaxed);
        };
        let exit = single_reach_tenure(&plan, config.volume_bytes, &volume, script);
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(
            (early, ended),
            ((true, ahead), Some(UploadOutcome::Published)),
            "{len} bytes toward {count}: the PREPARE with its BEGIN, the cut and the fragments ahead of READY"
        );
        assert_eq!(
            granted, fragments,
            "{len} bytes toward {count}: the owner grants the whole body"
        );
        let report = PUTS.take().expect("the owner reports its PUTs");
        let lost = (report.ahead_dropped, report.ahead_returned);
        assert_eq!(lost, (0, 0), "{len} bytes toward {count}: {report:?}");
    }
    WINDOW.set(None);
    SLOTS.set(None);
    SOURCES.set(None);
}

fn round_trips(kind: DeviceKind, len: usize) -> u64 {
    const LAG: u64 = 200;
    let config = Config {
        volume_bytes: 1 << 28,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned_on(&config, kind).expect("the kind plans");
    WINDOW.set(Some(32));
    SLOTS.set(Some(4));
    SOURCES.set(Some(33));
    LIMITS.set(Some(config.limits));
    let object = vec![0x5A_u8; len];
    let (mut id, mut prepared, mut supplied) = (None, false, 0);
    let (mut rounds, mut began, mut took) = (0, 0, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if rounds < LAG || took.is_some() {
            return;
        }
        let client = &mut round.clients[0];
        let id = *id.get_or_insert_with(|| {
            round.nets[0].borrow_mut().part_flows([LAG; 8], None);
            began = rounds;
            let begun = client.put(object_key(1), CacheVersion(0), round.now, 2_000_000);
            begun.expect("an active session")
        });
        prepared = prepared || client.prepare(id, 0, len as u32, 60_000).is_ok();
        if let Some(first) = client.put_first(id).filter(|_| prepared) {
            while u64::from(supplied) < FragmentGeometry::cut_fragments(first, len as u64) {
                let range = FragmentGeometry::cut_fragment(first, supplied, len as u64);
                let piece = &object[range.start as usize..range.end as usize];
                if client.supply(id, supplied, piece).is_err() {
                    break;
                }
                supplied += 1;
            }
        }
        if let Some(outcome) = client.put_outcome(id) {
            assert_eq!(outcome, UploadOutcome::Published, "{kind:?} {len}");
            took = Some(rounds - began);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let bytes = config.volume_bytes;
    let exit = match kind {
        DeviceKind::Ebs => {
            let volume = Volume::fresh(&plan, bytes);
            tenure(&plan, bytes, (Role::Fresh, &volume), (1, false), script).0
        }
        DeviceKind::Hdd => {
            let device = (kind, hdd_facts(bytes));
            single_reach_tenure_on(device, &plan, bytes, &rotating(&plan, bytes), script)
        }
        DeviceKind::Nvme => {
            let device = (kind, nvme_facts(bytes));
            single_reach_tenure_on(device, &plan, bytes, &local(&plan, bytes), script)
        }
    };
    for cell in [&WINDOW, &SLOTS, &SOURCES] {
        cell.set(None);
    }
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    let report = PUTS.take().expect("the owner reports its PUTs");
    assert_eq!((report.ahead_dropped, report.ahead_returned), (0, 0));
    took.expect("the upload ended") / LAG
}

#[test]
fn an_upload_of_two_fragments_takes_one_round_trip_on_nvme_two_on_ebs_and_three_on_hdd() {
    for (kind, one, two, thirty) in [
        (DeviceKind::Ebs, 1, 2, 3),
        (DeviceKind::Nvme, 1, 1, 2),
        (DeviceKind::Hdd, 3, 3, 4),
    ] {
        let trips = [1_000, 15_743, 241_011].map(|len| round_trips(kind, len));
        assert_eq!(trips, [one, two, thirty], "{kind:?}");
    }
}
