//! On a full table, the `ebs` owner must publish 2-second objects at least 90% as fast as day-long objects, and
//! under mixed lifetimes its day-long objects must rest in nine tenths of the slots that the living short-lived
//! ones leave.

use std::sync::atomic::Ordering;

use super::{
    LAB, Round, SLOTS, SOURCES, Upload, Volume, configured, planned, put_for, tenure_under,
    turning_key,
};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::net::UploadOutcome;
use crate::net::owner_tests::OWNER;
use crate::storage::IO_UNIT;

const KEYS: u64 = 131_072;

/// The volume's payload units, 2.2 a key.
const UNITS: u64 = 288_358;

/// The plan must accommodate 16 concurrent small PUTs per client, 32 total.
const PUTS: usize = 16;

/// A body of `BODY` bytes takes one unit.
const BODY: usize = 1_000;

/// The device answers the commands it holds once in `PACE` rounds, 500 microseconds.
const PACE: u64 = 5;

/// A tenure counts `SECONDS` seconds from the open of its journal.
const SECONDS: u64 = 9;

/// At about 24,000 publications per second, the owner can fill [`KEYS`] slots before [`FULL_FROM`].
const FULL_FROM: u64 = 6;

#[derive(Debug)]
struct Filled {
    published_on_the_full_table: u64,
    unpublished: u64,
    evicted: u64,
    expired: u64,
    expired_standing: usize,
}

/// Two clients drive a fresh `ebs` owner for [`SECONDS`] seconds. Each client keeps [`PUTS`] uploads of
/// [`BODY`] bytes in flight on fresh keys, and each upload asks a lifetime of `ttl_ms` milliseconds.
fn filled(ttl_ms: u32) -> Filled {
    let sized = |volume_bytes| Config {
        keys_max: KEYS,
        volume_bytes,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + UNITS) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    assert!(
        plan.owner.put.peer_small_puts as usize >= PUTS,
        "premise: the plan holds each client's PUTs"
    );
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; BODY];
    let mut uploads: Vec<Vec<(Upload, u32)>> = vec![vec![(None, 0); PUTS]; 2];
    let (mut fresh, mut began) = (0_u32, None::<u64>);
    let mut counted = Filled {
        published_on_the_full_table: 0,
        unpublished: 0,
        evicted: 0,
        expired: 0,
        expired_standing: 0,
    };
    let script = &mut |round: &mut Round<'_, '_>| {
        if began.is_none() && round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        round.pace.set(PACE);
        let second = (round.now - *began.get_or_insert(round.now)) / 1_000_000;
        if second >= SECONDS {
            let totals = round.storage.maintain_totals();
            (counted.evicted, counted.expired) = (totals.evicted, totals.expired);
            counted.expired_standing = round.storage.expired_in_place().expect("a live storage");
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (client, lanes) in round.clients.iter_mut().zip(&mut uploads) {
            for (upload, index) in lanes {
                if upload.is_none() {
                    *index = fresh;
                    fresh += 1;
                }
                let key = (turning_key(*index), 0);
                match put_for(client, upload, key, (&object, ttl_ms), round.now).0 {
                    None => {}
                    Some(UploadOutcome::Published) => {
                        counted.published_on_the_full_table += u64::from(second >= FULL_FROM);
                    }
                    Some(_) => counted.unpublished += 1,
                }
            }
        }
    };
    SLOTS.set(Some(PUTS as u32 + 4));
    SOURCES.set(Some(PUTS as u32 + 4));
    let held = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, config.volume_bytes, held, (2, Some(LAB)), script);
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    counted
}

#[test]
fn an_ebs_owner_fills_a_full_table_of_two_second_objects_within_a_tenth_of_its_rate_at_a_day() {
    let _turn = super::one_of_two_at_400_mib();
    let day = filled(86_400_000);
    let short = filled(2_000);
    assert_eq!(
        (day.unpublished, short.unpublished),
        (0, 0),
        "{day:?} {short:?}"
    );
    assert!(
        day.evicted >= day.published_on_the_full_table && day.expired == 0,
        "premise: evictions turn the table of long-lived objects: {day:?}"
    );
    assert!(
        short.expired >= short.published_on_the_full_table && short.expired_standing > 0,
        "premise: expiries turn the table of short-lived objects: {short:?}"
    );
    assert_eq!(
        short.evicted, 0,
        "an expired resident leaves ahead of a living one: {short:?}"
    );
    assert!(
        10 * short.published_on_the_full_table >= 9 * day.published_on_the_full_table,
        "{short:?} for the day's {day:?}"
    );
}

/// A mixed table counts [`LOAD`] seconds of uploads from the open of its journal.
const LOAD: u64 = 20;

/// Behind the uploads the clients start none for `REST` seconds, past the longest short lifetime, so every
/// short-lived object has ended when the table is read.
const REST: u64 = 5;

const DAY_MS: u32 = 86_400_000;

/// One key in four asks a day. The others ask 1,000 to 4,000 milliseconds, spread by a fixed mix of the
/// key's index, so objects that end at one second stand apart in the order of their publication.
fn mixed_lifetime(index: u32) -> u32 {
    let mut mix = index.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    mix ^= mix >> 15;
    mix = mix.wrapping_mul(0x2C1B_3C6D);
    mix ^= mix >> 12;
    match index % 4 {
        0 => DAY_MS,
        _ => 1_000 + mix % 3_001,
    }
}

#[derive(Debug)]
struct Mixed {
    /// The members of the full table when the uploads end.
    slots: u64,
    day_long_published: u64,
    /// The short-lived objects whose asked lifetime had not passed when the uploads ended. The owner keeps a
    /// deadline in whole seconds, rounded down, so no more of them lived then.
    short_living: u64,
    /// The members that had not ended once every short-lived object had: the day-long objects at rest.
    day_long_resting: u64,
    evicted: u64,
    expired: u64,
}

/// Two clients drive a fresh `ebs` owner for [`LOAD`] seconds as [`filled`] does, each upload asking the
/// lifetime [`mixed_lifetime`] gives its key, and then rest for [`REST`] seconds.
fn mixed() -> Mixed {
    let sized = |volume_bytes| Config {
        keys_max: KEYS,
        volume_bytes,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let prefix = planned(&sized(1 << 30))
        .expect("the keys plan")
        .layout()
        .units;
    let config = sized((prefix + UNITS) * IO_UNIT as u64);
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let object = vec![0x5A_u8; BODY];
    let mut uploads: Vec<Vec<(Upload, u32)>> = vec![vec![(None, 0); PUTS]; 2];
    let (mut fresh, mut began) = (0_u32, None::<u64>);
    // The time at which each published short-lived object's asked lifetime passes.
    let mut short_ends: Vec<u64> = Vec::new();
    let mut counted = Mixed {
        slots: 0,
        day_long_published: 0,
        short_living: 0,
        day_long_resting: 0,
        evicted: 0,
        expired: 0,
    };
    let script = &mut |round: &mut Round<'_, '_>| {
        if began.is_none() && round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        round.pace.set(PACE);
        let second = (round.now - *began.get_or_insert(round.now)) / 1_000_000;
        let members = || {
            round
                .storage
                .domain_report()
                .expect("a live storage")
                .members as u64
        };
        if second >= LOAD && counted.slots == 0 {
            counted.slots = members();
            counted.short_living = short_ends.iter().filter(|end| **end > round.now).count() as u64;
            let totals = round.storage.maintain_totals();
            (counted.evicted, counted.expired) = (totals.evicted, totals.expired);
        }
        if second >= LOAD + REST {
            let ended = round.storage.expired_in_place().expect("a live storage") as u64;
            counted.day_long_resting = members() - ended;
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (client, lanes) in round.clients.iter_mut().zip(&mut uploads) {
            for (upload, index) in lanes {
                if upload.is_none() {
                    if second >= LOAD {
                        continue;
                    }
                    *index = fresh;
                    fresh += 1;
                }
                let key = (turning_key(*index), 0);
                let ttl_ms = mixed_lifetime(*index);
                if put_for(client, upload, key, (&object, ttl_ms), round.now).0
                    == Some(UploadOutcome::Published)
                {
                    match ttl_ms {
                        DAY_MS => counted.day_long_published += 1,
                        _ => short_ends.push(round.now + u64::from(ttl_ms) * 1_000),
                    }
                }
            }
        }
    };
    SLOTS.set(Some(PUTS as u32 + 4));
    SOURCES.set(Some(PUTS as u32 + 4));
    let held = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, config.volume_bytes, held, (2, Some(LAB)), script);
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    counted
}

/// The wrong form this case rejects: a maintenance call that begins at Headroom and evicts ahead of its own
/// Expiry stage. A call stops in front of Headroom once a sweep has spent its allowance, every later call then
/// ends where it began, and living residents leave while ended ones stand: the table then rests about three
/// day-long objects where four would.
#[test]
fn an_ebs_owner_s_full_table_of_mixed_lifetimes_rests_day_long_objects_in_the_slots_its_living_short_ones_leave()
 {
    let _turn = super::one_of_two_at_400_mib();
    let mixed = mixed();
    assert!(
        mixed.expired > 0 && mixed.evicted > 0 && mixed.short_living < mixed.slots,
        "premise: expiries and evictions both turn the full table: {mixed:?}"
    );
    // The slots that the living short-lived objects left, or the day-long objects published where those
    // are fewer.
    let room = (mixed.slots - mixed.short_living).min(mixed.day_long_published);
    assert!(
        10 * mixed.day_long_resting >= 9 * room,
        "day-long objects rest in fewer than nine tenths of {room} slots: {mixed:?}"
    );
}
