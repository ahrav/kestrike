//! While the store pauses responses, one client fills its PUT share with one-fragment uploads. The tests measure
//! the other client's GET completions during the pause and both clients' PUT publications afterward.

use std::sync::atomic::Ordering;

use super::{
    Fetched, LAB, LIMITS, PUTS, ROUND_US, Role, Round, SLOTS, SOURCES, STORE_STOPPED, Status,
    Stepping, Upload, UploadOutcome, Volume, get, lab, planned, put, tenure_under, turning_key,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::PutReport;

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
        calm_us.max(inside_us) <= GET_US,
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
