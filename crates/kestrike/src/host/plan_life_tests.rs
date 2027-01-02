//! On a full table, the `ebs` owner must publish 2-second objects at least 90% as fast as day-long objects.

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
const SECONDS: u64 = 7;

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
        volume.blank_behind(&plan.layout(), round.now);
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
    let [day, short] = super::on_threads([86_400_000, 2_000], filled);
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
