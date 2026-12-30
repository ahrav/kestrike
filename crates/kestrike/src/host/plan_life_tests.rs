//! On a full table, the `ebs` owner must publish 2-second objects at least 90% as fast as day-long objects, and
//! as fast where every other key asks 2 seconds and the rest a day.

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
use crate::storage::device::Operation;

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
    /// The write commands the device accepted from [`FULL_FROM`] on: the fills' and the journal's.
    writes_on_the_full_table: usize,
    unpublished: u64,
    evicted: u64,
    expired: u64,
    expired_standing: usize,
}

/// A day, in milliseconds.
const DAY: u32 = 86_400_000;

/// Two clients drive a fresh `ebs` owner for [`SECONDS`] seconds. Each client keeps [`PUTS`] uploads of
/// [`BODY`] bytes in flight on fresh keys, and the upload of the `n`th fresh key asks a lifetime of
/// `ttl_ms[n % 2]` milliseconds.
fn filled(ttl_ms: [u32; 2]) -> Filled {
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
    let mut full_at = None::<usize>;
    let mut counted = Filled {
        published_on_the_full_table: 0,
        writes_on_the_full_table: 0,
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
        let writes = round.control.accepted(Operation::Write);
        if second >= FULL_FROM {
            counted.writes_on_the_full_table = writes - *full_at.get_or_insert(writes);
        }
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
                let ttl_ms = ttl_ms[*index as usize % 2];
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
    let _memory = super::holding_mib(1_250);
    let [day, short] = super::on_threads([[DAY; 2], [2_000; 2]], filled);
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

/// Rejects an owner whose one-unit records each take the smallest free run: once the table has turned, the ended
/// residents stand one by one between living ones, so each fill takes a hole apart from the fill before it and
/// its write leaves in a command of its own. Such an owner sends one write command a publication where an owner
/// of one lifetime sends about ten publications in a command, and the device's queue holds its fills to little
/// more than half of that owner's rate.
#[test]
fn an_ebs_owner_fills_a_full_table_of_alternating_lifetimes_at_its_rate_at_a_day_in_as_few_commands()
 {
    let _memory = super::holding_mib(1_250);
    let [day, mixed] = super::on_threads([[DAY; 2], [DAY, 2_000]], filled);
    assert_eq!(
        (day.unpublished, mixed.unpublished),
        (0, 0),
        "{day:?} {mixed:?}"
    );
    assert!(
        mixed.expired > 0 && mixed.expired_standing > 0,
        "premise: residents of two seconds end between residents of a day: {mixed:?}"
    );
    assert!(
        10 * mixed.published_on_the_full_table >= 9 * day.published_on_the_full_table,
        "{mixed:?} for the day's {day:?}"
    );
    // Thirty-two fills in flight leave in a few joined commands a device round: a fill that took a command of its
    // own would count one write for each publication.
    assert!(
        4 * mixed.writes_on_the_full_table as u64 <= mixed.published_on_the_full_table
            && 2 * mixed.writes_on_the_full_table <= 3 * day.writes_on_the_full_table,
        "{mixed:?} for the day's {day:?}"
    );
}
