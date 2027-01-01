//! A single-host tenure reuses delta blocks and checkpoint slots after its own checkpoint publications settle.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    CACHED_ROUNDS, DeviceKind, LAB, LIMITS, Plan, ROUND_US, Round, Stepping, Volume, changed_each,
    configured, created, first_generation, fresh_tests, laid, media, nvme_facts, opened, planned,
    planned_on, recorded_on, shared_table, single, single_reach_served, single_reach_serving,
    tenure_under, volume_record,
};
use crate::failover::records::{Namespace, Reach, Record, ShardRecord, VolumeRecord, delta_blocks};
use crate::failover::takeover::tests::{d_host, designate};
use crate::host::config::Config;
use crate::host::duties::{StrayedRoll, roll_tests};
use crate::host::lane::Lane;
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client as StoreClient, Item, Key, Outcome, Store, Unavailable, Write};

fn single_reach(keys: u64) -> (Config, Plan, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: keys,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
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
    (config, plan, volume)
}

#[derive(Debug)]
struct Turned {
    exit: Exit,
    taken: u64,
    refused: Option<Option<Result<u64, SuffixRefusal>>>,
    /// Counts `SuffixRefusal::Closed` responses before the tenure's first successful `probe_append`.
    closed: u64,
    rolls: u32,
    region: u64,
    cut: u64,
    capture: u32,
    session: u64,
    suffixes: Vec<(u64, u64)>,
}

fn turned(keys: u64, changes: u64) -> Turned {
    turned_under(keys, changes, LAB)
}

fn turned_under(keys: u64, changes: u64, stepping: Stepping) -> Turned {
    let (config, plan, volume) = single_reach(keys);
    turned_over((&config, &plan, &volume), Role::Fresh, changes, stepping)
}

fn turned_over(
    held: (&Config, &Plan, &Volume),
    role: Role,
    changes: u64,
    stepping: Stepping,
) -> Turned {
    turned_each(held, role, (changes, 50), stepping)
}

fn turned_each(
    (config, plan, volume): (&Config, &Plan, &Volume),
    role: Role,
    (changes, rounds_a_change): (u64, u64),
    stepping: Stepping,
) -> Turned {
    roll_tests::reset();
    let (mut taken, mut refused, mut closed) = (0_u64, None, 0_u64);
    let (mut rounds, mut open) = (0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !rounds.is_multiple_of(rounds_a_change) {
            return;
        }
        open = open || opened(volume);
        if !open {
            return;
        }
        match round.storage.probe_append(round.now * 1_000) {
            Some(Ok(_)) => taken += 1,
            Some(Err(SuffixRefusal::Closed)) if taken == 0 => closed += 1,
            verdict => refused = refused.or(Some(verdict)),
        }
        if taken == changes || refused.is_some() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let serving = (1, Some(stepping));
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (role, volume);
    let exit = single_reach_served(device, plan, config.volume_bytes, held, serving, script);
    let record = volume.shard();
    Turned {
        exit,
        taken,
        refused,
        closed,
        rolls: roll_tests::starts(),
        region: delta_blocks(&plan.layout()),
        cut: record.cut,
        capture: record.checkpoint.map_or(0, |named| named.capture),
        session: record.checkpoint.map_or(0, |named| named.session),
        suffixes: (record.ancestry.as_slice().iter())
            .map(|suffix| (suffix.start, suffix.end))
            .collect(),
    }
}

fn cut_of(region: u64, passes: u64) -> u64 {
    passes * (region - region / 2)
}

fn cut_of_the_least_region(passes: u64) -> u64 {
    const LEAD: u64 = 32 + 1;
    259 - 259 / 2 + (passes - 1) * (259 - LEAD)
}

#[test]
fn a_tenure_of_single_reach_takes_200_changes_a_second_through_eight_regions_of_64_keys() {
    let left = turned(64, 8 * 259);
    assert_eq!(left.region, 259, "premise: 256 blocks and three");
    assert_eq!(
        (left.taken, &left.refused, left.rolls, &left.exit),
        (8 * 259, &None, 0, &Exit::Stopped),
        "{left:?}"
    );
    assert_eq!(
        (left.cut, left.capture),
        (cut_of_the_least_region(9), 10),
        "nine passes, more than the four slots, the last at block 1,938, inside the eighth region: {left:?}"
    );
    assert_ne!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_tenure_of_single_reach_takes_200_changes_a_second_through_three_regions_of_256_keys() {
    let left = turned(256, 3 * 1_027);
    assert_eq!(left.region, 1_027);
    assert_eq!(
        (left.taken, &left.refused, left.rolls, &left.exit),
        (3 * 1_027, &None, 0, &Exit::Stopped),
        "{left:?}"
    );
    assert_eq!(
        (left.cut, left.capture),
        (cut_of(1_027, 5), 6),
        "five passes, one for each 514 blocks, the last at block 2,570: {left:?}"
    );
}

#[test]
fn a_tenure_of_single_reach_takes_200_changes_a_second_past_one_region_of_1_024_keys() {
    let left = turned(1_024, 4_099 + 2_000);
    assert_eq!(left.region, 4_099);
    assert_eq!(
        (left.taken, &left.refused, left.rolls, &left.exit),
        (4_099 + 2_000, &None, 0, &Exit::Stopped),
        "{left:?}"
    );
    assert_eq!(
        (left.cut, left.capture),
        (cut_of(4_099, 2), 3),
        "two passes, at blocks 2,050 and 4,100, each with half the region left: {left:?}"
    );
}

#[test]
fn a_tenure_whose_store_answers_in_10_ms_starts_one_pass_for_each_cut_its_capacity_counts() {
    let slow = Stepping {
        store_us: 10_000,
        ..LAB
    };
    let left = turned_under(64, 8 * 259, slow);
    assert_eq!(
        (left.taken, &left.refused, left.rolls, &left.exit),
        (8 * 259, &None, 0, &Exit::Stopped),
        "{left:?}"
    );
    assert!(
        (10..=11).contains(&left.capture),
        "nine or ten passes behind the open's: {left:?}"
    );
}

fn shared_reach(keys: u64, standby: bool) -> (Config, Plan, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: keys,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    if standby {
        designate(&volume.store, Some(d_host()));
    }
    assert_eq!(volume.shard().reach, Reach::Shared, "premise");
    (config, plan, volume)
}

/// One tenure over `volume`, at 200 changes a second until `changes` are taken. With `strays_at`, the storage's
/// stray word is set once that many changes are taken, as a write of the metadata area that ends otherwise than
/// written sets it, and the tenure runs on to its own exit; without it the first refusal stops the tenure.
fn turned_shared(
    (config, plan, volume): &(Config, Plan, Volume),
    role: Role,
    (changes, strays_at): (u64, Option<u64>),
) -> Turned {
    roll_tests::reset();
    let (mut taken, mut refused, mut closed) = (0_u64, None, 0_u64);
    let (mut rounds, mut open) = (0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !rounds.is_multiple_of(50) {
            return;
        }
        open = open || opened(volume);
        if !open {
            return;
        }
        if strays_at == Some(taken) {
            round.storage.stray();
        }
        match round.storage.probe_append(round.now * 1_000) {
            Some(Ok(_)) => taken += 1,
            Some(Err(SuffixRefusal::Closed)) if taken == 0 => closed += 1,
            verdict => refused = refused.or(Some(verdict)),
        }
        if taken == changes || (refused.is_some() && strays_at.is_none()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let held = (role, volume);
    let (exit, _) = tenure_under(plan, config.volume_bytes, held, (1, Some(LAB)), script);
    let record = volume.shard();
    Turned {
        exit,
        taken,
        refused,
        closed,
        rolls: roll_tests::starts(),
        region: delta_blocks(&plan.layout()),
        cut: record.cut,
        capture: record.checkpoint.map_or(0, |named| named.capture),
        session: record.checkpoint.map_or(0, |named| named.session),
        suffixes: (record.ancestry.as_slice().iter())
            .map(|suffix| (suffix.start, suffix.end))
            .collect(),
    }
}

fn a_tenure_of_shared_reach_turns(standby: bool) {
    a_tenure_of_shared_reach_takes(standby, 64, (259, 8 * 259));
}

fn a_tenure_of_shared_reach_takes(standby: bool, keys: u64, (region, changes): (u64, u64)) {
    let shared = shared_reach(keys, standby);
    let slots = shared.1.layout().slots;
    let left = turned_shared(&shared, Role::Fresh, (changes, None));
    assert_eq!(left.region, region, "premise: the region of {keys} keys");
    assert_eq!(
        (left.taken, &left.refused, left.rolls, &left.exit),
        (changes, &None, 0, &Exit::Stopped),
        "{left:?}"
    );
    assert!(
        changes - left.cut <= region && (changes < 4 * region || left.capture > slots),
        "the last cut stands within one region of the head, and four regions take more publications than the \
         {slots} slots: {left:?}"
    );
    assert_eq!(shared.2.shard().standby.is_some(), standby);
    let again = turned_shared(&shared, Role::Restart, (100, None));
    assert_eq!(
        (again.taken, &again.refused, &again.exit),
        (100, &None, &Exit::Stopped),
        "the restart opens over the turned region and takes changes: {again:?}"
    );
}

#[test]
fn a_tenure_of_shared_reach_with_no_standby_named_takes_200_changes_a_second_through_three_regions_of_256_keys()
 {
    a_tenure_of_shared_reach_takes(false, 256, (1_027, 3 * 1_027));
}

#[test]
fn a_tenure_of_shared_reach_with_no_standby_named_takes_200_changes_a_second_past_one_region_of_1_024_keys()
 {
    a_tenure_of_shared_reach_takes(false, 1_024, (4_099, 4_099 + 2_000));
}

#[test]
fn a_tenure_of_shared_reach_with_a_standby_named_takes_200_changes_a_second_through_eight_regions()
{
    a_tenure_of_shared_reach_turns(true);
}

#[test]
fn a_tenure_of_shared_reach_with_no_standby_named_takes_200_changes_a_second_through_eight_regions()
{
    a_tenure_of_shared_reach_turns(false);
}

/// The plan's owner serves `keys` keys on the plan's `ebs` shape for one tenure. Each store call takes 10 ms. For 60 s, one
/// client fills one of 16 keys with 1 KiB every 5 ms. The client changes each version 63 ms after publication. In one
/// tenure, the owner publishes every fill. The owner's settled cut passes `3 * region` blocks, more than tenures record in
/// that time where each takes its `region` delta blocks once and rolls 50 seconds or more after its open.
fn an_owner_with_no_standby_named_takes_200_fills_and_200_changes_a_second(
    keys: u64,
    region: u64,
    late: u64,
) {
    const SECONDS: u64 = 60;
    const PACE: u64 = 50;
    let stepping = Stepping {
        view_us: 1_000_000,
        store_us: 10_000,
        ..LAB
    };
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: keys,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    assert_eq!(
        delta_blocks(&plan.layout()),
        region,
        "premise: the region of {keys} keys"
    );
    roll_tests::reset();
    let left = changed_each(config, (1, SECONDS), (PACE, stepping));
    let fills = SECONDS * 10_000 / PACE;
    assert_eq!(
        (left.published, left.refused, roll_tests::starts()),
        (fills, 0, 0),
        "each fill is published, none is refused and no roll starts: {left:?}"
    );
    // The client sends an `INVALIDATE` 63 ms after fill publication. The owner acknowledges the `INVALIDATE` after
    // the page store completes. The page store takes one or two calls.
    let unanswered = (CACHED_ROUNDS + 3 * stepping.store_us / ROUND_US) / PACE;
    assert!(
        left.acknowledged + unanswered >= fills,
        "each change is acknowledged but the last {unanswered}: the changes of the fills of the last 93 ms, the 63 \
         ms ahead of a change, the page store's two calls of 10 ms, and one call more where a step for a \
         certified end stands ahead of the pages in the store lane: {left:?}"
    );
    assert!(
        10 * left.late <= 11 * late,
        "{late} of the {fills} changes wait past 20 ms where the plan rests no slot, and the room's steps add a \
         tenth at the most: {left:?}"
    );
    let record = &left.record;
    assert_eq!(
        (record.reach, record.standby),
        (Reach::Shared, None),
        "premise: the record is shared and names no standby"
    );
    assert!(
        record.cut > 3 * region,
        "the settled cut stands above the blocks of three tenures that each take their delta blocks once: {left:?}"
    );
    let passes = u64::from(record.checkpoint.expect("a settled cut").capture);
    let by_halves = passes * (region / 2) * 100 / record.cut;
    assert_eq!(
        by_halves >= 95,
        region >= 1_024,
        "{by_halves} of 100 blocks came a half of the region to a pass: each begins at that half in a region of 1,024 \
         blocks or more, and later in a smaller one: {left:?}"
    );
}

#[test]
fn an_owner_of_64_keys_with_no_standby_named_takes_200_fills_and_200_changes_a_second_for_60_seconds()
 {
    an_owner_with_no_standby_named_takes_200_fills_and_200_changes_a_second(64, 259, 2_539);
}

#[test]
fn an_owner_of_256_keys_with_no_standby_named_takes_200_fills_and_200_changes_a_second_for_60_seconds()
 {
    an_owner_with_no_standby_named_takes_200_fills_and_200_changes_a_second(256, 1_027, 1_200);
}

#[test]
fn a_stray_in_the_third_region_of_a_tenure_of_shared_reach_stops_its_grants_and_it_rolls_a_margin_ahead_of_its_room()
 {
    let shared = shared_reach(64, true);
    let left = turned_shared(&shared, Role::Fresh, (8 * 259, Some(2 * 259 + 100)));
    assert_eq!(
        (left.rolls, &left.exit),
        (1, &Exit::Rerun(Rerun::Planned)),
        "{left:?}"
    );
    assert!(
        left.taken == cut_of_the_least_region(3) + 259 - 32
            && (2 * 259 + 100..=left.taken).contains(&left.cut),
        "the third pass cut at 582, so the stray finds the tenure with room to block 841: it takes changes to \
         32 blocks ahead of that and rolls, and the roll's cut lies behind the stray: {left:?}"
    );
    let again = turned_shared(&shared, Role::Restart, (100, None));
    assert_eq!(
        (again.taken, &again.refused, &again.exit),
        (100, &None, &Exit::Stopped),
        "{again:?}"
    );
}

#[test]
fn a_turning_tenure_of_64_keys_refuses_no_change_at_1_000_to_2_000_a_second_under_a_store_of_3_and_5_ms()
 {
    for (store_us, rounds_a_change) in [(3_000, 5), (5_000, 10), (5_000, 8)] {
        let slow = Stepping { store_us, ..LAB };
        let (config, plan, volume) = single_reach(64);
        let held = (&config, &plan, &volume);
        let left = turned_each(held, Role::Fresh, (3 * 259, rounds_a_change), slow);
        assert_eq!(
            (left.taken, &left.refused, &left.exit),
            (3 * 259, &None, &Exit::Stopped),
            "a store of {store_us} microseconds and a change each {rounds_a_change} rounds: {left:?}"
        );
    }
}

#[derive(Debug)]
struct Kept {
    exit: Exit,
    published: u64,
    refused: std::collections::BTreeMap<String, u64>,
    members: u64,
    complete: u64,
    rolls: u32,
    region: u64,
    cut: u64,
    capture: u32,
}

fn kept_through_the_ring(payload: u64, keys: u64, total: u64, work: usize, recorded: u64) -> Kept {
    use super::{MAINTAIN_TIMES, domain, get, put_for};
    use crate::net::{Outcome as Fetched, UploadOutcome};
    use crate::storage::IO_UNIT;

    roll_tests::reset();
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: keys,
        object_bytes: 1 << 10,
        volume_bytes,
        ..configured()
    };
    let plan_of =
        |config: &Config| recorded_on(config, Some(DeviceKind::Nvme), &laid(keys, recorded));
    let probe = plan_of(&sized(1 << 30)).expect("the keys plan");
    let prefix = probe.layout().units;
    let config = sized((prefix + payload) * IO_UNIT as u64);
    let plan = plan_of(&config).expect("the sizing plans");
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
    let key = |n: u64| {
        let mut key = [0x4B_u8; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        key
    };
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut published) = (None, 0_u64);
    let mut refused = std::collections::BTreeMap::new();
    let (mut fetch, mut members, mut next, mut complete) = (None, None::<u64>, 0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if published < total {
            let client = &mut round.clients[0];
            let named = (key(published), 0);
            let fill = (&object[..], 86_400_000);
            match put_for(client, &mut upload, named, fill, round.now).0 {
                Some(UploadOutcome::Published) => published += 1,
                Some(other) => *refused.entry(format!("{other:?}")).or_insert(0_u64) += 1,
                None => {}
            }
            return;
        }
        let held = *members.get_or_insert(domain(round).0 as u64);
        if next == held {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        let n = published - held + next;
        let Some((outcome, bytes)) = get(client, &mut fetch, key(n), round.now) else {
            return;
        };
        let whole = matches!(outcome, Fetched::Complete) && bytes.len() == object.len();
        (complete, next) = (complete + u64::from(whole), next + 1);
    };
    MAINTAIN_TIMES.set(work);
    let serving = (1, Some(LAB));
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, serving, script);
    MAINTAIN_TIMES.set(1);
    let record = volume.shard();
    Kept {
        exit,
        published,
        refused,
        members: members.unwrap_or_default(),
        complete,
        rolls: roll_tests::starts(),
        region: delta_blocks(&plan.layout()),
        cut: record.cut,
        capture: record.checkpoint.map_or(0, |named| named.capture),
    }
}

#[test]
fn an_owner_over_a_volume_record_of_16384_delta_blocks_evicts_through_four_of_its_regions_and_keeps_the_keys_it_published_last()
 {
    let _memory = super::holding_mib(270);
    const REGION: u64 = 16_387;
    let fills = 4 * (REGION - 3);
    let kept = kept_through_the_ring(32_768, 65_536, fills, 4, 16_384);
    assert_eq!(kept.region, REGION);
    assert_eq!(
        (kept.published, kept.rolls, &kept.exit),
        (fills, 0, &Exit::Stopped),
        "{kept:?}"
    );
    assert!(kept.cut > 2 * REGION && kept.capture >= 4, "{kept:?}");
    let (reserve, removals) = (32_768 / 16, 32_768 / 128);
    let low = 1 + 23 + removals + reserve;
    assert_eq!((reserve, low), (2_048, 2_328));
    assert_eq!(
        kept.members,
        32_768 - low,
        "premise: the pool is full above its low-unit mark. For objects of one unit the mark is one unit, one for \
         each of the 23 PUTs, one part in 128 of the payload for removals not yet durable, which is under two \
         for each of the 159 removals of a log block, and the reserve of one part in 16 of the payload for removals \
         that wait for their certified end: {kept:?}"
    );
    let refused: u64 = kept.refused.values().sum();
    // A publication that the suffix log refuses while the log is required and not yet open reads `Contended`. A
    // history here holds at most one such publication, so a second `Contended` would be another cause.
    let unopened = kept.refused.get("Failed(Contended)").copied().unwrap_or(0);
    assert!(
        refused * 1_000 <= kept.published
            && unopened <= 1
            && (kept.refused.keys())
                .all(|kind| kind == "Failed(ObjectPressure)" || kind == "Failed(Contended)"),
        "a pass starts ahead of the capacity by the blocks it lets in, so the log refuses fewer than one PUT \
         in a thousand, each `Failed(ObjectPressure)` or, at most once, `Failed(Contended)`: {kept:?}"
    );
    assert_eq!(
        kept.complete, kept.members,
        "with no read between the PUTs the policy's hand takes the oldest member first: {kept:?}"
    );
}

/// How the first tenure of [`restarted`] ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// The tenure stops behind a PUT.
    Stopped,
    /// The tenure stops after a PUT publishes while its record remains in the log's open block.
    Resting,
    /// The tenure stops in the round in which its client reads `Published` for the first version of a ninth key.
    /// The log's flush interval is the nanoseconds the variant carries.
    Put(u64),
    /// The tenure stops in the round in which its client reads `Published` for the third version of a key. The
    /// log's flush interval is the nanoseconds the variant carries.
    Replace(u64),
    /// `Unanswered` follows `Replace`. Device commands remain pending from the stop round onward. The variant
    /// carries the teardown's patience in microseconds and the log's flush interval in nanoseconds.
    Unanswered(u64, u64),
    /// After publishing version 1 of the ninth key, the script holds a ready write to a journal unit, publishes
    /// version 1 of the tenth key, and stops. The variant carries the teardown's patience in microseconds, the
    /// log's flush interval in nanoseconds, and the round after the stop in which the script releases the hold.
    Late(u64, u64, u64),
    /// The script holds the journal write as in `Late` and sends an INVALIDATE for versions 0 through 2 of
    /// `ring_key(0)`. The script stops `REMOVAL_ROUNDS` rounds after `invalidate` succeeds. The fields are
    /// those of `Late`.
    Removal(u64, u64, u64),
    /// The script holds the journal write as in `Late`, publishes version 3 of `ring_key(0)` in place of the tenth
    /// key, and stops. The fields are those of `Late`.
    Replaced(u64, u64, u64),
    Away(u64),
    Refused(u64),
    Closing(u64),
    Contended(u64, u64),
    Shut(u64),
    /// With a 215-millisecond flush interval, the script raises the attempts of the stored shard record on the
    /// first `Published` outcome that brings `sent` above `2 * KEYS`.
    Deposed,
    Evicted(u64),
    Busy,
    /// With the log idle after the sixteenth PUT, two sessions each send an INVALIDATE for versions 0 through 2 of
    /// `ring_key(0)` in one round. The first field is the teardown's patience in microseconds, the second the log's
    /// flush interval in nanoseconds, and the third counts rounds from that round to the stop.
    Twin(u64, u64, u64),
    Page(u64),
    /// The tenure stops as in `Page`, and the script holds the shared page's write. The fields are the teardown's
    /// patience in microseconds and the round after the stop in which the script releases it.
    PageLate(u64, u64),
    /// The power is cut behind an acknowledged INVALIDATE that the tenure took while a pass was in flight, where
    /// the store's record names the cut of the pass before.
    AheadOfThePublish,
    /// The power is cut behind such an INVALIDATE where the store's record names the cut of the pass in flight.
    BehindThePublish,
}

#[derive(Debug)]
struct Restarted {
    region: u64,
    /// The capture and the cut that the store's record named where the first tenure ended.
    named: (u32, u64),
    /// The cut that the pass in flight sealed and the log's head, both read where the INVALIDATE was sent.
    sealed: Option<(u64, u64)>,
    /// Each key with the last version the first tenure published, or `None` where its INVALIDATE was acknowledged.
    wanted: Vec<(u64, Option<u64>)>,
    /// What the restart served for each key of `wanted`, in its order.
    read: Vec<(crate::net::Outcome, Vec<u8>)>,
    installed: u64,
    rolls: u32,
    exits: (Exit, Exit),
    /// For `End::Put` and `End::Replace`, `pending` records whether a log block still awaited durability in the
    /// round that requested the stop.
    pending: bool,
    after: u64,
    ends: [Option<(u64, u64)>; 2],
    kept: bool,
    members: Option<u64>,
    evicted: u64,
    written: Vec<(u64, u64)>,
    /// The journal writes that [`end_second_use`] faulted behind the stop round.
    refused: u64,
    /// The first tenure's `Shutdown::tail`.
    tail: Option<crate::net::Tail>,
    /// For `End::Removal`, `answered.0` records whether the client took an INVALIDATED with `key == ring_key(0)`
    /// and `high == 2` by the end of the stop round, and `answered.1` whether it took one in a later round. For
    /// `End::Twin`, whether the first session and the second each took one by the stop round.
    answered: (bool, bool),
    /// For `End::Removal`, `SuffixBacklog::blocks` as the stop round read it.
    owed: Option<u64>,
    /// For `End::Page`, a third tenure over the checkpoint that the second one published.
    again: Option<Again>,
}

#[derive(Debug)]
struct Again {
    exit: Exit,
    installed: u64,
    /// The slots with a row on a shared page.
    rows: usize,
    /// What it served for each key of `wanted`, in its order.
    read: Vec<(crate::net::Outcome, Vec<u8>)>,
}

/// The rounds from the store's last answer to the stop of `End::Away`.
const AWAY_ROUNDS_TO_THE_STOP: u64 = 3_000;
/// The window of `configured().bounds`, 10 s, in rounds of 100 microseconds.
const WINDOW_ROUNDS: u64 = 100_000;
const UNANSWERED_ROUNDS: u64 = WINDOW_ROUNDS + 10_000;

fn ring_key(n: u64) -> [u8; 32] {
    let mut key = [0x4B_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn ring_object(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

/// A tenure of single reach over 64 keys publishes versions of eight keys, one PUT behind another, until its record
/// names a fourth capture and a cut past two regions, ends as `end` says, and a restart over the volume it leaves
/// reads each of the eight keys.
fn restarted(end: End) -> Restarted {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{
        end_second_use, end_use, get, journal_units, put, single_reach_over, single_reach_served,
    };
    use crate::failover::evidence::RESERVATION_CONFLICT;
    use crate::host::recover::Role;
    use crate::net::UploadOutcome;
    use crate::storage::IO_UNIT;
    use crate::storage::device::sim::{Captured, Stage};
    use crate::storage::device::{DeviceStatus, Operation};

    const KEYS: u64 = 8;
    const REMOVAL_ROUNDS: u64 = 50;
    roll_tests::reset();
    let (config, mut plan, volume) = single_reach(64);
    let mut stepping = LAB;
    let paged = matches!(end, End::Page(_) | End::PageLate(..));
    assert!(
        plan.shares_tails(),
        "the plan of a local drive has the tables"
    );
    if end == End::Resting {
        (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (300_000_000, 150_000_000);
        stepping.pass_run = Some(1);
    }
    let acknowledged = matches!(
        end,
        End::Put(_)
            | End::Replace(_)
            | End::Unanswered(..)
            | End::Late(..)
            | End::Removal(..)
            | End::Replaced(..)
            | End::Away(_)
            | End::Refused(_)
            | End::Closing(_)
            | End::Contended(..)
            | End::Shut(_)
            | End::Deposed
            | End::Evicted(_)
            | End::Busy
            | End::Twin(..)
            | End::Page(_)
            | End::PageLate(..)
    );
    let flush_ns = match end {
        End::Put(flush_ns) | End::Replace(flush_ns) | End::Page(flush_ns) => Some(flush_ns),
        End::Unanswered(_, flush_ns)
        | End::Late(_, flush_ns, _)
        | End::Removal(_, flush_ns, _)
        | End::Replaced(_, flush_ns, _)
        | End::Twin(_, flush_ns, _)
        | End::Evicted(flush_ns) => Some(flush_ns),
        End::Deposed
        | End::Busy
        | End::Away(_)
        | End::Refused(_)
        | End::Closing(_)
        | End::Contended(..)
        | End::Shut(_)
        | End::PageLate(..) => Some(215_000_000),
        _ => None,
    };
    if let Some(flush_ns) = flush_ns {
        let limits = crate::storage::checkpoint::SuffixLimits {
            flush_ns: u32::try_from(flush_ns).expect("the interval fits 32 bits"),
            ..super::SUFFIX_SMALL.limits
        };
        stepping.bounds = Some(super::SuffixBounds {
            limits,
            ..super::SUFFIX_SMALL
        });
    }
    if let End::Unanswered(patience_us, _)
    | End::Late(patience_us, _, _)
    | End::Removal(patience_us, _, _)
    | End::Replaced(patience_us, _, _)
    | End::Twin(patience_us, _, _)
    | End::Away(patience_us)
    | End::Refused(patience_us)
    | End::Closing(patience_us)
    | End::PageLate(patience_us, _)
    | End::Contended(patience_us, _)
    | End::Shut(patience_us) = end
    {
        super::PATIENCE.set(Some(patience_us));
    }
    let watched = matches!(
        end,
        End::Away(_) | End::Refused(_) | End::Closing(_) | End::Contended(..) | End::Shut(_)
    );
    let down = Rc::new(Cell::new(false));
    let mut away = None::<u64>;
    let (mut written, mut refused) = (Vec::new(), 0_u64);
    let (mut pending, mut after, mut ends) = (false, 0_u64, [None; 2]);
    let region = delta_blocks(&plan.layout());
    let mut versions = BTreeMap::new();
    let mut removed = BTreeSet::new();
    let (mut upload, mut sent) = (None, 0_u64);
    let (mut rounds, mut open) = (0_u64, false);
    let (mut gone, mut acked) = (None::<(u64, u64, u64, u64)>, false);
    let (mut cut, mut named) = (None::<Volume>, (0_u32, 0_u64));
    let (mut members, mut evicted) = (None::<u64>, 0_u64);
    let mut rested = false;
    let mut late = None;
    let (mut asked, mut answered, mut owed) = (None::<u64>, (false, false), None::<u64>);
    let (mut own_write, mut held) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if paged {
            crate::storage::warm_sim::permit_tails(round.storage);
            let ready = round.control.ready(Stage::Execute);
            let candidates = round.control.candidates(Stage::Execute);
            for (token, candidate) in ready.into_iter().zip(candidates) {
                let [.., write, much, less, high, mid, low] = candidate.0;
                let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
                if sent < 2 * KEYS || write == 0 || unit < round.layout.units {
                    continue;
                }
                let sectors = u16::from_be_bytes([much, less]);
                let (own, _) = *own_write.get_or_insert((token, sectors));
                let holds = matches!(end, End::PageLate(..)) && own != token && held.is_none();
                if holds && round.control.try_hold(token).is_ok() {
                    (held, refused) = (Some(token), refused + 1);
                }
            }
            if let (End::PageLate(_, release), Some(token)) = (end, held)
                && after == release
            {
                round.control.release(token);
            }
        }
        if rested {
            after += 1;
            if let (
                End::Late(_, _, release)
                | End::Removal(_, _, release)
                | End::Replaced(_, _, release),
                Some(token),
            ) = (end, late)
                && after == release
            {
                round.control.release(token);
            }
            if asked.is_some() && matches!(end, End::Removal(..)) {
                while let Some(done) = round.clients[0].take_invalidated() {
                    answered.1 |= (done.key, done.high) == (ring_key(0), 2);
                }
            }
            let read = round.storage.with_suffix(|log| (log.head(), log.durable()));
            ends[1] = read.ok().or(ends[1]);
            let held = round.storage.domain_report();
            members = held.map(|domain| domain.members as u64).or(members);
            evicted = round.storage.maintain_totals().evicted;
            if end == End::Busy && after == 1 {
                crate::storage::SUFFIX_BUSY.set(1);
            }
            if let End::Contended(_, free) = end {
                let tries = if after < free { u32::MAX } else { 0 };
                crate::storage::SUFFIX_BUSY.set(tries);
            }
            if watched {
                let journal = journal_units(&round.layout);
                let taken = (round.control.capture().events.iter())
                    .filter(|event| {
                        matches!(
                            event,
                            Captured::Submitted { operation: Operation::Write, device, .. }
                                if journal.contains(&(device.start() / (IO_UNIT as u64)))
                        )
                    })
                    .count() as u64;
                round.control.clear_capture();
                if taken > 0 {
                    written.push((after, taken));
                }
                if matches!(end, End::Refused(_)) {
                    refused += u64::from(end_second_use(round.control, &journal));
                }
                if matches!(end, End::Shut(_)) {
                    let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
                    refused += u64::from(end_use(round.control, &journal, conflict));
                }
                if matches!(end, End::Closing(_)) && after == UNANSWERED_ROUNDS {
                    round.pace.set(1);
                }
            }
        }
        if cut.is_some() || rested {
            return;
        }
        if let Some(waited) = away.as_mut() {
            *waited += 1;
            if *waited == AWAY_ROUNDS_TO_THE_STOP {
                let rests = round.storage.with_suffix(|log| !log.idle());
                (rested, pending) = (true, rests == Ok(true));
                round.control.clear_capture();
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if matches!(end, End::Evicted(_)) && round.storage.maintain_totals().evicted > 0 {
            evicted = round.storage.maintain_totals().evicted;
            let rests = round.storage.with_suffix(|log| !log.idle());
            (rested, pending) = (true, rests == Ok(true));
            let held = round.storage.domain_report();
            members = held.map(|domain| domain.members as u64);
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        let record = volume.shard();
        named = (
            record.checkpoint.map_or(0, |named| named.capture),
            record.cut,
        );
        if let End::Twin(_, _, behind) = end
            && upload.is_none()
            && sent == 2 * KEYS
        {
            match asked {
                None => {
                    let idle = round.storage.with_suffix(|log| log.idle()) == Ok(true);
                    if idle
                        && round.clients[0].invalidate(ring_key(0), 0, 2).is_ok()
                        && round.clients[1].invalidate(ring_key(0), 0, 2).is_ok()
                    {
                        asked = Some(0);
                    }
                }
                Some(waited) => {
                    while let Some(done) = round.clients[0].take_invalidated() {
                        answered.0 |= (done.key, done.high) == (ring_key(0), 2);
                    }
                    while let Some(done) = round.clients[1].take_invalidated() {
                        answered.1 |= (done.key, done.high) == (ring_key(0), 2);
                    }
                    asked = Some(waited + 1);
                }
            }
            if asked == Some(behind) {
                let rests = round.storage.with_suffix(|log| !log.idle());
                (rested, pending) = (true, rests == Ok(true));
                round.control.clear_capture();
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let client = &mut round.clients[0];
        if let Some((n, version, sealed, _)) = gone {
            while let Some(done) = client.take_invalidated() {
                acked |= (done.key, done.high) == (ring_key(n), version);
            }
            let published = record.cut >= sealed;
            match (end, acked, published) {
                (End::AheadOfThePublish, true, false) | (End::BehindThePublish, true, true) => {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                // The pass published ahead of the acknowledgment: the key stays removed and the next pass serves.
                (End::AheadOfThePublish, true, true) => {
                    removed.insert(n);
                    (gone, acked) = (None, false);
                }
                _ => {}
            }
            return;
        }
        let turned = named.0 >= 4 && record.cut > 2 * region;
        if turned && upload.is_none() && end != End::Resting && !acknowledged {
            if end == End::Stopped {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            let log = round
                .storage
                .with_suffix(|log| (crate::storage::sealed_cut(), log.head()));
            if let Ok((sealed, head)) = log
                && sealed > record.cut
                && let Some((&n, &version)) = versions.iter().find(|(n, _)| !removed.contains(*n))
            {
                if client.invalidate(ring_key(n), 0, version).is_ok() {
                    gone = Some((n, version, sealed, head));
                }
                return;
            }
        }
        if watched
            && sent == 2 * KEYS
            && upload.is_none()
            && round.storage.with_suffix(|log| log.idle()) != Ok(true)
        {
            return;
        }
        if matches!(end, End::Late(..) | End::Removal(..) | End::Replaced(..)) && upload.is_none() {
            let idle = round.storage.with_suffix(|log| log.idle()) == Ok(true);
            if sent == 2 * KEYS && !idle {
                return;
            }
            if sent == 2 * KEYS + 1 && late.is_none() {
                let journal = journal_units(&round.layout);
                let ready = round.control.ready(Stage::Execute);
                let candidates = round.control.candidates(Stage::Execute);
                for (token, candidate) in ready.into_iter().zip(candidates) {
                    let [.., write, _, _, high, mid, low] = candidate.0;
                    let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
                    if write == 1
                        && journal.contains(&unit)
                        && round.control.try_hold(token).is_ok()
                    {
                        late = Some(token);
                        break;
                    }
                }
                if late.is_none() {
                    return;
                }
            }
            if matches!(end, End::Removal(..)) && sent == 2 * KEYS + 1 {
                match asked {
                    None => {
                        if client.invalidate(ring_key(0), 0, 2).is_ok() {
                            asked = Some(0);
                        }
                    }
                    Some(waited) => {
                        while let Some(done) = client.take_invalidated() {
                            answered.0 |= (done.key, done.high) == (ring_key(0), 2);
                        }
                        asked = Some(waited + 1);
                        if waited + 1 == REMOVAL_ROUNDS {
                            let read = (round.storage)
                                .with_suffix(|log| {
                                    let blocks = log.backlog(|| None).map(|backlog| backlog.blocks);
                                    (log.head(), log.durable(), blocks, !log.idle())
                                })
                                .ok();
                            (rested, pending) = (true, read.is_some_and(|read| read.3));
                            ends[0] = read.map(|(head, durable, ..)| (head, durable));
                            owed = read.and_then(|read| read.2);
                            round.control.clear_capture();
                            round.stop.store(true, Ordering::Relaxed);
                        }
                    }
                }
                return;
            }
        }
        let (n, version) = match end {
            End::Put(_)
            | End::Page(_)
            | End::PageLate(..)
            | End::Away(_)
            | End::Refused(_)
            | End::Closing(_)
            | End::Contended(..)
            | End::Shut(_)
                if sent >= 2 * KEYS =>
            {
                (KEYS, 1)
            }
            End::Replaced(..) if sent > 2 * KEYS => (0, 3),
            End::Evicted(_) | End::Late(..) | End::Removal(..) | End::Replaced(..)
                if sent >= 2 * KEYS =>
            {
                (sent - KEYS, 1)
            }
            _ => (sent % KEYS, 1 + sent / KEYS),
        };
        if removed.contains(&n) {
            sent += 1;
            return;
        }
        let mut object = ring_object(n, version);
        if paged && n == KEYS {
            object.resize(IO_UNIT, 0xA5);
        }
        match put(
            client,
            &mut upload,
            (ring_key(n), version),
            &object,
            round.now,
        )
        .0
        {
            None => {}
            Some(UploadOutcome::Published) => {
                versions.insert(n, version);
                sent += 1;
                let rests = round.storage.with_suffix(|log| !log.idle());
                if end == End::Resting && sent >= 200 && rests == Ok(true) {
                    rested = true;
                    round.stop.store(true, Ordering::Relaxed);
                }
                if acknowledged
                    && sent
                        > 2 * KEYS
                            + u64::from(matches!(
                                end,
                                End::Late(..) | End::Removal(..) | End::Replaced(..)
                            ))
                    && !matches!(end, End::Evicted(_))
                {
                    if matches!(end, End::Away(_)) {
                        (away, pending) = (Some(0), rests == Ok(true));
                        down.set(true);
                        return;
                    }
                    (rested, pending) = (true, rests == Ok(true));
                    let read = round.storage.with_suffix(|log| (log.head(), log.durable()));
                    ends[0] = read.ok();
                    round.control.clear_capture();
                    match end {
                        End::Deposed => {
                            crate::failover::takeover::tests::rewrite(&volume.store, |record| {
                                crate::failover::records::ShardRecord {
                                    attempts: record.attempts + 1,
                                    ..record
                                }
                            });
                        }
                        End::Unanswered(..) | End::Closing(_) => {
                            round.pace.set(u64::MAX);
                            round.stop.store(true, Ordering::Relaxed);
                        }
                        _ => round.stop.store(true, Ordering::Relaxed),
                    }
                }
            }
            Some(_) if end == End::Resting || acknowledged => {}
            Some(other) => panic!("PUT {sent} ended {other:?}"),
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let peers = 1 + usize::from(matches!(end, End::Twin(..)));
    let (bytes, serving) = (config.volume_bytes, (peers, Some(stepping)));
    let fresh = (Role::Fresh, &volume);
    let first = match end {
        End::Away(_) => {
            let held = (bytes, fresh);
            single_reach_over(device, &plan, held, serving, script, |_, _, storage| {
                let store = Away {
                    inner: volume.store.clone(),
                    armed: Rc::default(),
                    down: Rc::clone(&down),
                    commit: false,
                };
                Lane::inline(
                    StoreClient::open(store, MemLog::default()).unwrap(),
                    storage,
                )
            })
        }
        _ => single_reach_served(device, &plan, bytes, fresh, serving, script),
    };
    super::PATIENCE.set(None);
    if matches!(end, End::Contended(..)) {
        crate::storage::SUFFIX_BUSY.set(0);
    }
    let own = paged.then_some((IO_UNIT / 512) as u16);
    assert_eq!(
        own_write.map(|(_, sectors)| sectors),
        own,
        "premise: the body's tail lies on a page"
    );
    let tail = super::TAIL.take();
    let kept = super::OWNER_KEPT.replace(false);
    let rolls = roll_tests::starts();
    let left = cut.unwrap_or(volume);
    let sealed = gone.map(|(_, _, sealed, head)| (sealed, head));
    let wanted: Vec<(u64, Option<u64>)> = (versions.iter())
        .map(|(&n, &version)| {
            let stands = !removed.contains(&n) && gone.is_none_or(|(gone, ..)| gone != n);
            (n, stands.then_some(version))
        })
        .collect();
    let named_first = left.shard().checkpoint;
    let publishes = matches!(end, End::Page(_));
    let (mut fetch, mut read, mut installed) = (None, Vec::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        let read_back = wanted.get(read.len());
        let read_back = read_back.filter(|(n, _)| !paged || *n < KEYS);
        let Some(&(n, _)) = read_back else {
            let waits = publishes && left.shard().checkpoint == named_first;
            round.stop.store(!waits, Ordering::Relaxed);
            return;
        };
        read.extend(get(
            &mut round.clients[0],
            &mut fetch,
            ring_key(n),
            round.now,
        ));
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let restart = (Role::Restart, &left);
    let second = match end {
        End::Deposed | End::Unanswered(..) => first.clone(),
        _ => single_reach_served(device, &plan, bytes, restart, serving, script),
    };
    let again = publishes.then(|| {
        assert_ne!(left.shard().checkpoint, named_first, "premise: a Publish");
        let (mut fetch, mut read, mut installed, mut rows) = (None, Vec::new(), 0, 0);
        let script = &mut |round: &mut Round<'_, '_>| {
            installed = round.installed;
            rows = crate::storage::warm_sim::rows_held(round.storage);
            let Some(&(n, _)) = wanted.get(read.len()) else {
                round.stop.store(true, Ordering::Relaxed);
                return;
            };
            let client = &mut round.clients[0];
            read.extend(get(client, &mut fetch, ring_key(n), round.now));
        };
        let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
        let exit = single_reach_served(device, &plan, bytes, restart, serving, script);
        Again {
            exit,
            installed,
            rows,
            read,
        }
    });
    Restarted {
        region,
        named,
        sealed,
        wanted,
        read,
        installed,
        rolls,
        exits: (first, second),
        pending,
        after,
        ends,
        kept,
        members,
        evicted,
        written,
        refused,
        tail,
        answered,
        owed,
        again,
    }
}

/// What a restart serves for `wanted`: each standing key whole with the bytes of its last version, and each removed
/// key missing with no byte.
fn served_as_wanted(wanted: &[(u64, Option<u64>)]) -> Vec<(crate::net::Outcome, Vec<u8>)> {
    (wanted.iter())
        .map(|&(n, version)| match version {
            Some(version) => (crate::net::Outcome::Complete, ring_object(n, version)),
            None => (crate::net::Outcome::Missing, Vec::new()),
        })
        .collect()
}

#[test]
fn a_restart_over_the_volume_a_turned_tenure_of_single_reach_leaves_serves_each_key_s_last_version()
{
    let left = restarted(End::Stopped);
    assert_eq!(left.region, 259, "premise: 256 blocks and three");
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Stopped, Exit::Stopped)),
        "{left:?}"
    );
    assert!(
        left.named.0 >= 4 && left.named.1 > 2 * 259,
        "premise: the record names a cut in the journal's third turn: {left:?}"
    );
    assert_eq!(left.wanted.len(), 8, "{left:?}");
    assert_eq!(left.installed, 8, "the restart loads warm: {left:?}");
    assert!(
        left.read == served_as_wanted(&left.wanted),
        "a published version is not served"
    );
}

#[test]
fn a_stop_behind_a_put_whose_record_rests_in_the_open_block_leaves_that_version_for_the_restart() {
    let left = restarted(End::Resting);
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Stopped, Exit::Stopped)),
        "{left:?}"
    );
    assert_eq!(left.wanted.len(), 8, "{left:?}");
    assert_eq!(left.installed, 8, "the restart loads warm: {left:?}");
    assert!(
        left.read == served_as_wanted(&left.wanted),
        "a published version is not served"
    );
}

#[test]
fn a_put_acknowledged_in_the_turn_of_a_stop_is_served_by_the_next_start_at_each_flush_interval() {
    for flush_ns in [1, 250_000, 2_000_000, 70_000_000, 215_000_000] {
        for end in [End::Put(flush_ns), End::Replace(flush_ns)] {
            let left = restarted(end);
            assert_eq!(
                (left.rolls, &left.exits),
                (0, &(Exit::Stopped, Exit::Stopped)),
                "{end:?}: {left:?}"
            );
            assert!(
                left.pending || flush_ns == 1,
                "premise: {end:?}: the record of the PUT is not durable where the stop is asked: {left:?}"
            );
            let keys = match end {
                End::Put(_) => 9,
                _ => 8,
            };
            assert_eq!(left.wanted.len(), keys, "{end:?}: {left:?}");
            assert_eq!(
                left.installed, keys as u64,
                "{end:?}: the restart loads warm: {left:?}"
            );
            assert!(
                left.read == served_as_wanted(&left.wanted),
                "{end:?}: a published version is not served"
            );
        }
    }
}

#[test]
fn a_stop_in_the_turn_of_an_upload_answered_ahead_of_its_shared_page_leaves_it_for_the_restart() {
    for flush_ns in [1, 250_000, 215_000_000] {
        let left = restarted(End::Page(flush_ns));
        assert_eq!(
            (left.rolls, &left.exits),
            (0, &(Exit::Stopped, Exit::Stopped)),
            "{left:?}"
        );
        assert_eq!((left.wanted.len(), left.installed), (9, 9), "{flush_ns}");
        assert!(left.read == served_as_wanted(&left.wanted[..8]));
    }
}

#[test]
fn a_start_over_the_checkpoint_of_an_owner_that_only_reads_shared_pages_serves_each_object_on_one()
{
    let left = restarted(End::Page(250_000));
    let again = left.again.expect("a third tenure");
    let (installed, rows) = (again.installed, again.rows);
    assert_eq!((again.exit, installed, rows), (Exit::Stopped, 9, 1));
    let mut served = served_as_wanted(&left.wanted);
    served[8].1.resize(crate::storage::IO_UNIT, 0xA5);
    assert!(
        again.read == served,
        "each object of the first tenure, whole"
    );
}

#[test]
fn a_stop_whose_allowance_ends_ahead_of_an_answered_fill_s_page_counts_that_fill() {
    let left = restarted(End::PageLate(40_000, 300));
    assert_eq!(left.refused, 1, "premise: the page's write was held");
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Fault(LEFT_ONE.to_owned()), Exit::Stopped)),
        "{left:?}"
    );
    assert_eq!(left.tail, Some(crate::net::Tail::Records(1)), "{left:?}");
    assert_eq!(
        (left.wanted.len(), left.installed),
        (9, 8),
        "the restart misses the answered fill: {left:?}"
    );
    assert!(left.read == served_as_wanted(&left.wanted[..8]));
}

#[test]
fn a_stop_beside_a_block_write_that_never_answers_ends_at_its_patience_with_the_owner_kept() {
    for flush_ns in [250_000, 2_000_000] {
        let left = restarted(End::Unanswered(40_000, flush_ns));
        assert_eq!(left.exits.0, Exit::Stopped, "{flush_ns}: {left:?}");
        assert!(left.pending, "premise: {flush_ns}: {left:?}");
        assert_eq!(
            (left.after, left.kept),
            (402, true),
            "{flush_ns}: a patience of 40 ms is 400 rounds of 100 microseconds: the teardown's first clock read, \
             300 rounds of the seal and the read that passes three quarters of it, then 99 polls of the drain and the \
             read that passes what is left; the device holds the block's write, so the owner comes back with it: \
             {left:?}"
        );
    }
}

fn stopped_over_two_blocks(release: u64) -> Restarted {
    let left = restarted(End::Late(40_000, 250_000, release));
    assert!(left.pending, "premise: {left:?}");
    assert_eq!(left.wanted.len(), 10, "premise: {left:?}");
    assert_eq!(
        left.ends[0].map(|(head, durable)| head - durable),
        Some(1),
        "premise: one sealed block and the open block await durability at the stop: {left:?}"
    );
    left
}

fn keeps_both_puts(left: &Restarted) {
    assert_eq!(
        (&left.exits, left.kept, left.tail),
        (
            &(Exit::Stopped, Exit::Stopped),
            false,
            Some(crate::net::Tail::Records(0))
        ),
        "{left:?}"
    );
    assert!(
        left.read == served_as_wanted(&left.wanted),
        "a PUT that its client read as published is not served: {left:?}"
    );
}

#[test]
fn a_stop_whose_first_block_the_device_ends_inside_the_seal_s_half_keeps_the_put_of_the_block_behind_it()
 {
    keeps_both_puts(&stopped_over_two_blocks(100));
}

#[test]
fn a_stop_whose_first_block_the_device_ends_behind_the_seal_s_half_keeps_the_put_of_the_block_behind_it()
 {
    for release in [212, 290] {
        keeps_both_puts(&stopped_over_two_blocks(release));
    }
}

#[test]
fn a_stop_whose_first_block_the_device_ends_behind_three_quarters_of_its_patience_counts_what_it_left()
 {
    let left = stopped_over_two_blocks(310);
    let fault = "journal: the next start can miss this stop's last changes, at most 2";
    assert_eq!(
        (&left.exits, left.kept),
        (&(Exit::Fault(fault.to_owned()), Exit::Stopped), false),
        "a patience of 40 ms is 400 rounds, and the owner closes behind 300 of them; the device ends the first \
         block's write in the drain, where the volume stages no completion, so the log counts the records of \
         both blocks: {left:?}"
    );
    let mut served = left.wanted.clone();
    assert_eq!(served.pop(), Some((9, Some(1))), "{left:?}");
    let mut read = served_as_wanted(&served);
    read.push((crate::net::Outcome::Missing, Vec::new()));
    assert!(
        left.read == read,
        "the restart serves what the first block holds and misses the block that never went out: {left:?}"
    );
}

fn stopped_behind_a_removal(release: u64) -> Restarted {
    let left = restarted(End::Removal(40_000, 250_000, release));
    assert!(left.pending, "premise: {left:?}");
    assert_eq!(
        left.owed,
        Some(2),
        "premise: one sealed block and the open block await durability at the stop: {left:?}"
    );
    assert_eq!(left.wanted[0], (0, Some(2)), "premise: {left:?}");
    assert!(
        left.answered.0,
        "premise: the client read INVALIDATED ahead of the stop: {left:?}"
    );
    assert_eq!(
        (&left.exits, left.kept),
        (&(Exit::Stopped, Exit::Stopped), false),
        "{left:?}"
    );
    left
}

#[test]
fn a_removal_acknowledged_ahead_of_a_stop_stays_out_where_the_device_ends_the_block_ahead_of_it_inside_the_seal_s_half()
 {
    let left = stopped_behind_a_removal(100);
    assert_eq!(
        left.read[0],
        (crate::net::Outcome::Missing, Vec::new()),
        "a removal that its client read as acknowledged is served at the next start: {left:?}"
    );
}

#[test]
fn a_removal_acknowledged_ahead_of_a_stop_stays_out_where_the_device_ends_the_block_ahead_of_it_behind_the_seal_s_half()
 {
    let left = stopped_behind_a_removal(212);
    assert_eq!(
        left.read[0],
        (crate::net::Outcome::Missing, Vec::new()),
        "a removal that its client read as acknowledged is served at the next start: {left:?}"
    );
}

fn stopped_behind_a_replace(release: u64) -> Restarted {
    let left = restarted(End::Replaced(40_000, 250_000, release));
    assert!(left.pending, "premise: {left:?}");
    assert_eq!(left.wanted.len(), 9, "premise: {left:?}");
    assert_eq!(
        left.wanted[0],
        (0, Some(3)),
        "premise: the client read Published for version 3 of the first key: {left:?}"
    );
    assert_eq!(
        left.ends[0].map(|(head, durable)| head - durable),
        Some(1),
        "premise: one sealed block and the open block await durability at the stop: {left:?}"
    );
    assert_eq!(
        (&left.exits, left.kept),
        (&(Exit::Stopped, Exit::Stopped), false),
        "{left:?}"
    );
    left
}

#[test]
fn a_stop_whose_first_block_the_device_ends_inside_the_seal_s_half_keeps_the_replace_of_the_block_behind_it()
 {
    let left = stopped_behind_a_replace(100);
    assert!(
        left.read == served_as_wanted(&left.wanted),
        "a replace that its client read as published is not served: {left:?}"
    );
}

#[test]
fn a_stop_whose_first_block_the_device_ends_behind_the_seal_s_half_serves_no_version_older_than_the_replace_its_client_read_as_published()
 {
    let left = stopped_behind_a_replace(212);
    assert_ne!(
        left.read[0],
        (crate::net::Outcome::Complete, ring_object(0, 2)),
        "the next start serves the version that a published replace displaced, behind a stop that ended Stopped \
         with the owner released: {left:?}"
    );
}

#[test]
fn a_second_session_s_invalidate_of_an_entry_that_is_held_is_answered_behind_the_page_write_that_answers_the_first()
 {
    let left = restarted(End::Twin(40_000, 250_000, 50));
    assert_eq!(
        (&left.exits, left.kept),
        (&(Exit::Stopped, Exit::Stopped), false),
        "{left:?}"
    );
    assert!(
        left.answered.0,
        "premise: the first session read INVALIDATED ahead of the stop: {left:?}"
    );
    assert!(
        left.answered.1,
        "the second session's INVALIDATE of the held entry drew no INVALIDATED: {left:?}"
    );
    assert_eq!(
        left.read[0],
        (crate::net::Outcome::Missing, Vec::new()),
        "a removal that two sessions read as acknowledged is served at the next start: {left:?}"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct UnitCommand {
    pass: u32,
    ordinal: u64,
    writes: bool,
    unit: u64,
}

fn unit_commands(round: &Round<'_, '_>, volume: &Volume) -> Vec<UnitCommand> {
    use crate::failover::records::FIRST_SLOT_UNIT;
    use crate::storage::device::sim::Stage;

    let slots = FIRST_SLOT_UNIT..super::journal_units(&round.layout).start;
    let pass = volume.shard().checkpoint.map_or(0, |named| named.capture);
    (round.control.candidates(Stage::Execute).into_iter())
        .map(|candidate| {
            let [_, _, ordinal @ .., write, _, _, high, mid, low] = candidate.0;
            UnitCommand {
                pass,
                ordinal: u64::from_be_bytes(ordinal),
                writes: write == 1,
                unit: u64::from(u32::from_be_bytes([0, high, mid, low])),
            }
        })
        .filter(|command| slots.contains(&command.unit))
        .collect()
}

struct BesidePass {
    met: Vec<UnitCommand>,
    owed: bool,
    exits: (Exit, Exit),
    kept: bool,
    tail: Option<crate::net::Tail>,
    published: (Option<u64>, u64),
    /// Each key with the last version its client read as published.
    wanted: Vec<(u64, u64)>,
    open: Option<(u64, u64)>,
    read: Vec<(crate::net::Outcome, Vec<u8>)>,
    units: Vec<(u64, UnitCommand)>,
}

fn stopped_beside_a_pass(stop: Option<u64>, flush_ns: u64, patience_us: u64) -> BesidePass {
    use std::collections::BTreeMap;

    use super::{get, put, single_reach_served};
    use crate::host::recover::Role;
    use crate::net::UploadOutcome;

    const KEYS: u64 = 8;
    const MOST: u64 = 1_000;
    roll_tests::reset();
    let (config, plan, volume) = single_reach(64);
    let mut stepping = LAB;
    let limits = crate::storage::checkpoint::SuffixLimits {
        flush_ns: u32::try_from(flush_ns).expect("the interval fits 32 bits"),
        ..super::SUFFIX_SMALL.limits
    };
    stepping.bounds = Some(super::SuffixBounds {
        limits,
        ..super::SUFFIX_SMALL
    });
    let mut versions = BTreeMap::new();
    let mut upload: super::Upload = None;
    let (mut sent, mut open_put) = (0_u64, None::<(u64, u64)>);
    let (mut rounds, mut open) = (0_u64, false);
    let (mut stopped, mut units) = (None, Vec::<(u64, UnitCommand)>::new());
    let mut unsettled = None;
    let script = &mut |round: &mut Round<'_, '_>| {
        let durable = |round: &Round<'_, '_>| {
            let read = (round.storage).with_suffix(|log| (!log.idle()).then(|| log.durable()));
            read.ok().flatten()
        };
        if stopped.is_none() {
            rounds += 1;
            if !open {
                open = rounds.is_multiple_of(50) && opened(&volume);
                return;
            }
            let met = unit_commands(round, &volume);
            for &command in &met {
                if units
                    .iter()
                    .all(|(_, seen)| seen.ordinal != command.ordinal)
                {
                    units.push((rounds, command));
                }
            }
            if stop.map_or(sent == MOST, |stop| rounds == stop) {
                stopped = Some((met, unsettled.is_some() && unsettled == durable(round)));
                round.stop.store(true, Ordering::Relaxed);
            }
        }
        let client = &mut round.clients[0];
        if stopped.is_some() && upload.is_none_or(|(id, ..)| client.put_outcome(id).is_none()) {
            return;
        }
        let (n, version) = (sent % KEYS, 1 + sent / KEYS);
        let object = ring_object(n, version);
        match put(
            client,
            &mut upload,
            (ring_key(n), version),
            &object,
            round.now,
        )
        .0
        {
            None => open_put = Some((n, version)),
            Some(UploadOutcome::Published) => {
                versions.insert(n, version);
                (sent, open_put) = (sent + 1, None);
                unsettled = durable(round);
            }
            Some(other) => panic!("PUT {sent} ended {other:?}"),
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let (bytes, serving) = (config.volume_bytes, (1, Some(stepping)));
    let fresh = (Role::Fresh, &volume);
    super::TAIL.set(None);
    super::OWNER_KEPT.set(false);
    super::PUBLISHED.set((0, None));
    super::PATIENCE.set(Some(patience_us));
    let first = single_reach_served(device, &plan, bytes, fresh, serving, script);
    super::PATIENCE.set(None);
    let (kept, tail) = (super::OWNER_KEPT.get(), super::TAIL.get());
    let published = (super::PUBLISHED.get().1, sent);
    let (met, owed) = stopped.expect("the tenure was asked to stop");
    let wanted: Vec<(u64, u64)> = versions.into_iter().collect();
    assert_eq!(wanted.len() as u64, KEYS, "premise: each key was published");
    let (mut fetch, mut read) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&(n, _)) = wanted.get(read.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        let client = &mut round.clients[0];
        read.extend(get(client, &mut fetch, ring_key(n), round.now));
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let restart = (Role::Restart, &volume);
    let second = single_reach_served(device, &plan, bytes, restart, serving, script);
    BesidePass {
        met,
        owed,
        exits: (first, second),
        kept,
        tail,
        published,
        wanted,
        open: open_put,
        read,
        units,
    }
}

fn served_otherwise(left: &BesidePass) -> Vec<(u64, u64, crate::net::Outcome)> {
    let otherwise = |&(&(n, version), (outcome, bytes)): &(&(u64, u64), &(_, Vec<u8>))| {
        let open = left.open.filter(|(open, _)| *open == n);
        let served = |version| {
            *outcome == crate::net::Outcome::Complete && *bytes == ring_object(n, version)
        };
        !(served(version) || open.is_some_and(|(_, version)| served(version)))
    };
    (left.wanted.iter().zip(&left.read))
        .filter(otherwise)
        .map(|(&(n, version), (outcome, _))| (n, version, *outcome))
        .chain(
            left.wanted[left.read.len()..]
                .iter()
                .map(|&(n, version)| (n, version, crate::net::Outcome::Missing)),
        )
        .collect()
}

fn beside_two_passes(flush_ns: u64) -> (Vec<UnitCommand>, Vec<u64>) {
    let units = stopped_beside_a_pass(None, flush_ns, 40_000).units;
    let passes: Vec<_> = (units.chunk_by(|(_, one), (_, next)| one.pass == next.pass))
        .take(2)
        .collect();
    for pass in &passes {
        let of = |writes: bool| {
            let commands = pass
                .iter()
                .filter(move |(_, command)| command.writes == writes);
            commands
                .map(|(_, command)| command.unit)
                .collect::<Vec<_>>()
        };
        assert!(
            !of(true).is_empty() && of(true) == of(false),
            "premise: a pass reads back each unit that it wrote: {pass:?}"
        );
    }
    assert_eq!(passes.len(), 2, "premise: two passes: {units:?}");
    let commands = passes.concat().into_iter().map(|(_, command)| command);
    let stops = (passes.iter()).flat_map(|pass| pass[0].0 - 12..=pass[pass.len() - 1].0 + 12);
    (commands.collect(), stops.collect())
}

#[test]
fn a_stop_in_each_round_beside_a_pass_s_unit_commands_ends_stopped_and_leaves_no_record() {
    for flush_ns in [1, 250_000] {
        let (commands, stops) = beside_two_passes(flush_ns);
        let (mut met, mut owed) = (std::collections::BTreeSet::new(), 0);
        for stop in stops {
            let left = stopped_beside_a_pass(Some(stop), flush_ns, 40_000);
            met.extend(left.met.iter().copied());
            owed += u32::from(left.owed);
            assert_eq!(
                (&left.exits, left.kept, left.tail),
                (
                    &(Exit::Stopped, Exit::Stopped),
                    false,
                    Some(crate::net::Tail::Records(0))
                ),
                "flush {flush_ns}, stop {stop}: with {:?} at the device",
                left.met
            );
            assert_eq!(
                left.published.0,
                Some(left.published.1),
                "flush {flush_ns}, stop {stop}: the client read each publication that the owner counted"
            );
            assert_eq!(
                served_otherwise(&left),
                [],
                "flush {flush_ns}, stop {stop}: the restart serves each published version"
            );
        }
        assert!(
            met.iter().eq(&commands),
            "premise: flush {flush_ns}: the stops met {met:?} at the device, and the two passes sent {commands:?}"
        );
        assert!(
            flush_ns != 250_000 || owed > 0,
            "premise, at 250 us alone: a stop came ahead of the durability of a published version"
        );
    }
}

#[test]
fn a_stop_of_no_patience_beside_a_pass_ends_as_the_fault_that_counts_the_block_it_left() {
    let (mut whole, mut short) = (0, 0);
    for stop in beside_two_passes(250_000).1 {
        let left = stopped_beside_a_pass(Some(stop), 250_000, 0);
        match (&left.exits.0, left.kept, left.tail) {
            (Exit::Stopped, false, Some(crate::net::Tail::Records(0))) => whole += 1,
            (Exit::Fault(fault), false, Some(crate::net::Tail::Records(count)))
                if count > 0 && *fault == format!("{} {count}", crate::host::serve::TAIL_LEFT) =>
            {
                short += 1;
            }
            (Exit::Stopped, true, None) => {}
            other => panic!("stop {stop}: the exit, the custody and the tail disagree: {other:?}"),
        }
        assert_eq!(left.exits.1, Exit::Stopped, "stop {stop}: the restart");
    }
    assert!(
        whole > 0 && short > 0,
        "{whole} stops left no record and {short} left a block of the journal"
    );
}

fn served_without_the_ninth_key(left: &Restarted) -> bool {
    let second: Vec<(u64, Option<u64>)> = (0..8).map(|n| (n, Some(2))).collect();
    left.wanted.len() == 9
        && left.wanted[..8] == second
        && left.wanted[8] == (8, Some(1))
        && left.installed == 8
        && left.read.len() == 9
        && left.read[..8] == served_as_wanted(&second)
        && left.read[8] == (crate::net::Outcome::Missing, Vec::new())
}

const LEFT_ONE: &str = "journal: the next start can miss this stop's last changes, at most 1";

#[test]
fn a_stop_behind_a_window_that_a_store_outage_closed_ends_at_once_and_writes_no_block() {
    let left = restarted(End::Away(40_000));
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Fault(LEFT_ONE.to_owned()), Exit::Stopped)),
        "{left:?}"
    );
    assert_eq!(
        left.tail,
        Some(crate::net::Tail::Records(1)),
        "the PUT of one new key appended one record, and its block is on no completed write: {left:?}"
    );
    assert!(
        left.pending,
        "premise: the PUT's record stands in a block that is not durable where the store goes away"
    );
    assert_eq!(
        left.written,
        [],
        "outside its window the tenure writes no block of its journal, in the stop as ahead of it"
    );
    assert_eq!(
        (left.after, left.kept),
        (1, false),
        "the wrong form is a stop that waits for a block its closed window holds: under a patience of 40 ms \
         it reads its clock 202 times, through the half its seal may take, where the stop reads its clock \
         once, closes and ends"
    );
    assert!(
        served_without_the_ninth_key(&left),
        "the restart loads warm and serves what the journal held at the window's close"
    );
}

#[test]
fn a_stop_whose_last_block_the_device_answers_with_an_error_ends_inside_its_time_without_that_block()
 {
    let left = restarted(End::Refused(1_000_000));
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Fault(LEFT_ONE.to_owned()), Exit::Stopped)),
        "{left:?}"
    );
    assert_eq!(
        left.tail,
        Some(crate::net::Tail::Records(1)),
        "the PUT of one new key appended one record, and its block is on no completed write: {left:?}"
    );
    assert!(
        left.pending,
        "premise: the PUT's record stands in the open block"
    );
    assert_eq!(
        left.refused, 5,
        "the device answers the block's write and each of its four retries with an error"
    );
    assert_eq!(
        left.written,
        [(2, 1), (3, 1), (4, 1), (5, 1), (6, 1)],
        "the block's write and its four retries go out a round apart"
    );
    assert_eq!(
        (left.after, left.kept),
        (7, false),
        "the stop ends inside half its patience of 1 s, 5,000 rounds, with the owner released: the \
         teardown's first clock read, a round for each of the five writes and the read that finds the \
         metadata failed"
    );
    assert!(
        served_without_the_ninth_key(&left),
        "the restart loads warm and serves what the journal held ahead of the failed block"
    );
}

#[test]
fn a_window_that_ends_inside_a_stop_beside_a_block_write_in_flight_ends_the_seal_and_no_write_follows()
 {
    let left = restarted(End::Closing(30_000_000));
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Fault(LEFT_ONE.to_owned()), Exit::Stopped)),
        "the device answers the write behind the window's end, where the volume stages no completion: the log \
         still counts the block's one record, though the restart below loads it: {left:?}"
    );
    assert!(
        left.pending,
        "premise: the PUT's record stands in the open block"
    );
    assert_eq!(
        left.written,
        [(2, 1)],
        "the seal's one write goes out inside the window and none follows it"
    );
    assert_eq!(
        (left.after, left.kept),
        (UNANSWERED_ROUNDS, false),
        "the wrong form is a stop that waits out three quarters of its patience of 30 s, 225,002 clock reads, for a block \
         its ended window holds: the seal ends with the window, 100,000 rounds behind the last view, and \
         the drain on the answer of the write in flight"
    );
    assert_eq!(left.wanted.len(), 9);
    assert_eq!(
        left.installed, 9,
        "the block landed, so the restart loads its record"
    );
    assert!(
        left.read == served_as_wanted(&left.wanted),
        "a published version is not served"
    );
}

#[test]
fn a_stop_that_finds_the_capture_mutex_held_through_its_patience_ends_as_a_fault_with_no_count() {
    let left = restarted(End::Contended(40_000, u64::MAX));
    assert!(
        left.pending,
        "premise: the ninth key's record stands in the open block where the stop is asked: {left:?}"
    );
    assert_eq!(left.tail, Some(crate::net::Tail::Unread), "{left:?}");
    let fault =
        "journal: the next start can miss this stop's last changes, and no count of them was read";
    assert_eq!(
        left.exits,
        (Exit::Fault(fault.to_owned()), Exit::Stopped),
        "the wrong form reads a log it could not read as a log with no pending record"
    );
    assert_eq!(
        (left.after, left.kept),
        (402, false),
        "a patience of 40 ms is 400 rounds of 100 microseconds: the teardown's first clock read, 200 rounds of \
         the seal and the read that passes its half, then 199 reads behind the close and the read that \
         passes what is left; the owner shut down: {left:?}"
    );
    assert!(
        served_without_the_ninth_key(&left),
        "no seal landed, so the restart serves what the journal held ahead of the ninth key: {left:?}"
    );
}

#[test]
fn a_stop_that_sends_no_block_inside_half_its_patience_ends_its_wait_there() {
    let left = restarted(End::Contended(40_000, 201));
    assert_eq!(
        (&left.exits, left.kept),
        (&(Exit::Stopped, Exit::Stopped), false),
        "the try of round 201, 200 rounds behind the first clock read, seals the block, and the device holds its \
         write at the next: {left:?}"
    );
    assert!(left.read == served_as_wanted(&left.wanted), "{left:?}");
    let left = restarted(End::Contended(40_000, 203));
    assert_eq!(
        (&left.exits, left.kept),
        (&(Exit::Fault(LEFT_ONE.to_owned()), Exit::Stopped), false),
        "the wrong form waits three quarters of its patience though the device holds no block: {left:?}"
    );
    assert!(served_without_the_ninth_key(&left), "{left:?}");
}

#[test]
fn a_stop_whose_journal_writer_a_deposed_write_shut_ends_its_wait_at_once() {
    let left = restarted(End::Shut(1_000_000));
    assert!(
        left.pending,
        "premise: the PUT's record stands in the open block where the stop is asked: {left:?}"
    );
    assert_eq!(
        (left.refused, &left.written[..]),
        (1, &[(2, 1)][..]),
        "the device answers the block's one write with a reservation conflict, and none follows it: {left:?}"
    );
    assert_eq!(
        (left.after, left.kept),
        (3, false),
        "the wrong form waits for a block that its shut writer never sends, through 5,000 rounds or more of its \
         patience of 1 s: the stop reads its clock at its start, for the write and for its end: {left:?}"
    );
    assert_eq!(
        left.exits,
        (Exit::Fault(LEFT_ONE.to_owned()), Exit::Stopped),
        "{left:?}"
    );
    assert!(served_without_the_ninth_key(&left), "{left:?}");
}

#[test]
fn a_stop_whose_seal_finds_the_capture_mutex_held_tries_again_and_keeps_the_put() {
    let (free, busy) = (restarted(End::Replace(215_000_000)), restarted(End::Busy));
    assert_eq!(
        crate::storage::SUFFIX_BUSY.get(),
        0,
        "the seal's try took it"
    );
    for left in [&free, &busy] {
        assert_eq!(left.exits, (Exit::Stopped, Exit::Stopped));
        assert!(left.pending && left.wanted.len() == 8 && left.installed == 8);
        assert!(
            left.read == served_as_wanted(&left.wanted),
            "a published version is not served"
        );
    }
    assert_eq!(
        busy.after,
        free.after + 1,
        "the round whose try finds the mutex held polls once and reads the clock once more"
    );
}

#[test]
fn a_stop_in_the_round_of_an_eviction_leaves_the_evicted_key_out_at_the_next_start() {
    for flush_ns in [2_000_000, 215_000_000] {
        the_evicted_key_stays_out(restarted(End::Evicted(flush_ns)));
    }
}

fn the_evicted_key_stays_out(left: Restarted) {
    assert_eq!(
        (left.rolls, &left.exits),
        (0, &(Exit::Stopped, Exit::Stopped)),
        "{:?}",
        left.exits
    );
    assert!(
        left.pending && left.evicted >= 1,
        "premise: the eviction's record stands in the open block where the stop is asked: {} evicted",
        left.evicted
    );
    let members = left.members.expect("the tenure read its members");
    let complete = (left.read.iter())
        .zip(&left.wanted)
        .filter(|((outcome, bytes), (n, version))| {
            *outcome == crate::net::Outcome::Complete
                && version.is_some_and(|version| *bytes == ring_object(*n, version))
        })
        .count() as u64;
    let missing = (left.read.iter())
        .filter(|(outcome, _)| *outcome == crate::net::Outcome::Missing)
        .count() as u64;
    assert_eq!(left.read.len(), left.wanted.len());
    let published = left.wanted.len() as u64;
    assert_eq!(
        (left.installed, complete, missing),
        (members, published - left.evicted, left.evicted),
        "the restart holds the members the tenure held where it ended, serves each published key that was \
         not evicted in its one version and leaves each evicted key out: {published} published"
    );
    assert!(
        members == complete || members == complete + 1,
        "the members are the published keys less the evicted ones, and the one PUT in flight at the stop \
         where the owner published it: {members} members, {complete} served"
    );
}

#[test]
fn a_deposed_tenure_seals_no_block_behind_its_withdrawal() {
    let left = restarted(End::Deposed);
    assert_eq!(left.exits.0, Exit::Deposed, "{left:?}");
    assert!(
        left.pending,
        "premise: the PUT's record stands in the open block: {left:?}"
    );
    assert!(
        left.ends[0].is_some() && left.ends[0] == left.ends[1],
        "the log's head and its durable prefix stand where the outside write found them: {left:?}"
    );
}

#[test]
fn a_power_cut_on_each_side_of_a_turned_tenure_s_publish_keeps_the_invalidate_it_acknowledged_last()
{
    for end in [End::AheadOfThePublish, End::BehindThePublish] {
        let left = restarted(end);
        let (sealed, head) = left.sealed.expect("the tenure took an INVALIDATE");
        assert!(
            left.named.0 >= 4 && left.named.1 > 2 * 259,
            "premise: {end:?}: the record names a cut in the journal's third turn: {left:?}"
        );
        assert!(
            head >= sealed,
            "premise: {end:?}: the INVALIDATE's record lies above the cut of the pass in flight: {left:?}"
        );
        match end {
            End::AheadOfThePublish => assert!(left.named.1 < sealed, "premise: {left:?}"),
            _ => assert_eq!(left.named.1, sealed, "premise: {left:?}"),
        }
        assert_eq!((left.rolls, &left.exits.1), (0, &Exit::Stopped), "{left:?}");
        let gone = left.wanted.iter().filter(|(_, version)| version.is_none());
        assert!(gone.count() >= 1 && left.wanted.len() == 8, "{left:?}");
        let present = left.wanted.iter().filter(|(_, version)| version.is_some());
        assert!(
            left.installed as usize >= present.count(),
            "the restart loads warm with each key the tenure left: {left:?}"
        );
        let expected = served_as_wanted(&left.wanted);
        for (at, (read, expected)) in left.read.iter().zip(&expected).enumerate() {
            assert!(
                read == expected,
                "{end:?}: key {:?} reads {:?} with {} bytes",
                left.wanted[at],
                read.0,
                read.1.len()
            );
        }
        assert_eq!(left.read.len(), 8, "{end:?}");
    }
}

/// A fresh tenure takes 100 changes with its record's cut at 0 and stops with its reserved end more than the margin's
/// 32 blocks above that cut. The warm tenure behind it opens there and takes `short` changes, fewer than bring
/// its head within a pass's lead of its capacity. The third tenure offers a change every 50 rounds from its
/// start.
fn behind_a_short_warm_tenure(short: u64) -> [Turned; 3] {
    let (config, plan, volume) = single_reach(64);
    let held = (&config, &plan, &volume);
    [
        turned_over(held, Role::Fresh, 100, LAB),
        turned_over(held, Role::Restart, short, LAB),
        turned_over(held, Role::Restart, 300, LAB),
    ]
}

#[test]
fn a_warm_tenure_of_single_reach_that_opens_short_publishes_at_once_and_the_next_tenure_refuses_no_change()
 {
    for short in [10, 40] {
        let [first, second, third] = behind_a_short_warm_tenure(short);
        let reserved = first.suffixes.last().map(|&(_, end)| end);
        assert_eq!(
            (first.taken, first.cut, first.capture, &first.exit),
            (100, 0, 1, &Exit::Stopped),
            "premise: {first:?}"
        );
        assert!(
            reserved.is_some_and(|end| end > 32),
            "premise: the next tenure starts more than the margin above the cut of 0: {first:?}"
        );
        assert_eq!(
            (second.taken, second.closed, &second.refused, &second.exit),
            (short, 0, &None, &Exit::Stopped),
            "{short}: {second:?}"
        );
        assert!(
            second.session > first.session && Some(second.cut) >= reserved && second.capture == 1,
            "{short}: the warm tenure publishes a checkpoint of its own session at a cut at or above its \
             start, where its predecessor left the record's cut at 0: {second:?}"
        );
        assert_eq!(
            (third.taken, third.closed, &third.refused, &third.exit),
            (300, 0, &None, &Exit::Stopped),
            "{short}: the third tenure's reservation is taken at its open, so its log refuses no change \
             `Closed`; behind a warm tenure that published nothing the reservation is refused and the log \
             stays closed until the third tenure's own first pass publishes: {third:?}"
        );
        assert_eq!((first.rolls, second.rolls, third.rolls), (0, 0, 0));
    }
}

#[derive(Debug)]
struct Carried {
    exit: Exit,
    offered: u64,
    acknowledged: u64,
    silent_us: u64,
}

fn carried(unit_ns: u64, pace: u64, (from_s, to_s): (u64, u64)) -> Carried {
    use std::cmp::Reverse;
    use std::collections::{BinaryHeap, VecDeque};
    use std::num::{NonZeroU16, NonZeroU32};

    use super::{Upload, put_for, single_reach_served};
    use crate::failover::records::ShardRecord;
    use crate::host::recover::Role;
    use crate::net::UploadOutcome;
    use crate::storage::IO_UNIT;

    const FILL: u64 = 32_768;
    const KEYS: u64 = 4_096;
    /// `carried` uses `probe_fill` for changes due more than `LEAD_US` before `from_us`.
    const LEAD_US: u64 = 500_000;
    type Job = Reverse<(u64, u64, u64, u64, u32)>;
    type Lane = (Upload, Option<(u64, u64, u32)>, Vec<u8>);
    roll_tests::reset();
    let sized = |volume_bytes| Config {
        endpoint: OWNER.endpoint,
        keys_max: 65_536,
        object_bytes: 1 << 10,
        volume_bytes,
        ..configured()
    };
    let probe = planned_on(&sized(1 << 30), DeviceKind::Nvme).expect("the keys plan");
    let config = sized((probe.layout().units + FILL) * IO_UNIT as u64);
    let mut plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
    (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns / 2);
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shaped = ShardRecord {
        pages: NonZeroU16::new(64).expect("pages"),
        page_cap: NonZeroU32::new(409_600).expect("a cap"),
        ..single(fresh_tests::shard_record(0), Reach::Instance)
    };
    let volume = Volume {
        store: created(first_generation(shaped), |shared| {
            fresh_tests::store(shared, record)
        }),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let (base, pool) = (FILL - KEYS, KEYS as usize);
    let (from_us, to_us) = (from_s * 1_000_000, to_s * 1_000_000);
    let mut version = vec![1_u64; pool];
    let mut jobs: BinaryHeap<Job> = (0..FILL).map(|n| Reverse((0, n, n, 1, 0))).collect();
    let mut lanes: Vec<Lane> = (0..4).map(|_| (None, None, Vec::new())).collect();
    let mut sends: BinaryHeap<Reverse<(u64, usize, u64, u32)>> = BinaryHeap::new();
    let mut asked: Vec<Option<(u64, u64)>> = vec![None; pool];
    let mut idle: VecDeque<usize> = VecDeque::new();
    let (mut published, mut rounds, mut seq, mut began) = (0_u64, 0_u64, FILL, None::<u64>);
    let (mut due_all, mut offered, mut acknowledged) = (0_u64, 0_u64, 0_u64);
    let (mut last_us, mut silent_us) = (from_us, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let now = round.now;
        for (lane, (upload, job, object)) in lanes.iter_mut().enumerate() {
            if job.is_none() {
                match jobs.peek() {
                    Some(&Reverse((at, _, n, v, tries))) if at <= now => {
                        jobs.pop();
                        *object = ring_object(n, v);
                        *job = Some((n, v, tries));
                    }
                    _ => continue,
                }
            }
            let (n, v, tries) = job.expect("a job");
            let put = (&object[..], 86_400_000);
            let client = &mut round.clients[lane % 2];
            let Some(outcome) = put_for(client, upload, (ring_key(n), v), put, now).0 else {
                continue;
            };
            *job = None;
            match outcome {
                UploadOutcome::Published if began.is_none() => published += 1,
                UploadOutcome::Published => {
                    let i = (n - base) as usize;
                    version[i] = v;
                    idle.push_back(i);
                }
                _ => {
                    seq += 1;
                    let wait = (5_000_u64 << tries.min(6)).min(320_000);
                    jobs.push(Reverse((now + wait, seq, n, v, tries + 1)));
                }
            }
        }
        if began.is_none() {
            if published < FILL {
                return;
            }
            idle = (0..pool).collect();
            began = Some(now);
        }
        let at = now - began.expect("the span began");
        while let Some(done) = round.clients[0].take_invalidated() {
            let n = u64::from_le_bytes(done.key[..8].try_into().expect("eight bytes"));
            let i = n.wrapping_sub(base) as usize;
            let Some((sent_us, high)) = asked.get(i).copied().flatten() else {
                continue;
            };
            if high != done.high {
                continue;
            }
            acknowledged += u64::from(sent_us >= from_us);
            if (from_us..to_us).contains(&at) {
                silent_us = silent_us.max(at - last_us);
                last_us = at;
            }
            asked[i] = None;
            seq += 1;
            jobs.push(Reverse((now + 20_000, seq, n, high + 1, 0)));
        }
        let due = at.min(to_us) * pace / 1_000_000;
        while due_all < due {
            due_all += 1;
            if at + LEAD_US < from_us {
                let _ = round.storage.probe_fill(now * 1_000);
                continue;
            }
            offered += u64::from(at >= from_us);
            if let Some(i) = idle.pop_front() {
                asked[i] = Some((at, version[i]));
                sends.push(Reverse((rounds, i, version[i], 0)));
            }
        }
        while let Some(&Reverse((when, i, high, tries))) = sends.peek() {
            if when > rounds {
                break;
            }
            sends.pop();
            if asked[i].map(|(_, named)| named) != Some(high) {
                continue;
            }
            match round.clients[0].invalidate(ring_key(base + i as u64), 0, high) {
                Ok(_) => {
                    let wait = (20_000_u64 << tries.min(6)).min(1_000_000);
                    sends.push(Reverse((rounds + wait / 100, i, high, tries + 1)));
                }
                Err(_) => sends.push(Reverse((rounds + 1, i, high, tries))),
            }
        }
        let answered = at >= to_us && acknowledged == offered;
        if answered || at >= to_us + 3_000_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 20_000,
        ..LAB
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let fresh = (Role::Fresh, &volume);
    let serving = (2, Some(stepping));
    let exit = single_reach_served(device, &plan, config.volume_bytes, fresh, serving, script);
    Carried {
        exit,
        offered,
        acknowledged,
        silent_us: silent_us.max(to_us - last_us),
    }
}

fn carries(unit_ns: u64, pace: u64, span: (u64, u64)) {
    let carried = carried(unit_ns, pace, span);
    assert_eq!(carried.exit, Exit::Stopped, "{carried:?}");
    assert!(carried.offered >= (span.1 - span.0) * pace, "{carried:?}");
    assert!(
        carried.acknowledged * 1_000 >= carried.offered * 999,
        "{carried:?}"
    );
    assert!(carried.silent_us < 1_000_000, "{carried:?}");
}

/// The span lies inside the tenure's second pass. An owner that seals each block 250 microseconds behind its first
/// record has spent its region by then, and acknowledges no change.
#[test]
fn an_owner_whose_pressed_pass_takes_thirty_seconds_is_acknowledged_4_500_changes_a_second() {
    let _memory = super::holding_mib(380);
    carries(75_000_000, 4_500, (35, 38));
}

/// What the stream's client knows of one key when the power is cut.
#[derive(Debug, Clone, Copy, Default)]
struct Known {
    /// `removed` is the highest version for which the client received `INVALIDATED`, or zero before the first
    /// acknowledgment.
    removed: u64,
    /// `stands` is the version of the last PUT that ended `Published` above `removed`.
    stands: Option<u64>,
    /// `open` is the version of a PUT whose outcome was pending at the cut. The restart may serve that version.
    open: Option<u64>,
    /// `leaving` is true while an INVALIDATE of `stands` awaits its `INVALIDATED`. The restart may miss the key.
    leaving: bool,
    /// `settled` is the round of the key's last outcome.
    settled: u64,
}

/// `ReadBack` records the log state at the power cut and the restart's results for the stream's keys.
#[derive(Debug, Default)]
struct ReadBack {
    region: u64,
    drawn: u64,
    head: u64,
    cut: u64,
    capture: u32,
    rolls: u32,
    /// `lead` is the largest count of blocks from the stored record's cut to the log's head in any round.
    lead: u64,
    /// `installed` counts the entries the restart's warm load installed.
    installed: u64,
    /// The keys whose INVALIDATE was acknowledged and that the restart misses.
    removed_and_missing: u64,
    removed_but_served: Vec<(u64, u64)>,
    /// The keys stored again behind an acknowledged INVALIDATE that the restart serves.
    replaced_and_served: u64,
    /// Each `(key, version)` records a served version that differs from the key's last PUT version.
    older: Vec<(u64, u64)>,
    /// `lost` holds each missed key whose last PUT ended `Published` [`AT_REST`] rounds or more ahead of the cut.
    lost: Vec<u64>,
    other: Vec<String>,
    stalled: bool,
    landed_over: Option<bool>,
    oldest_us: u64,
    /// Whether each block of the command that was out at the cut stands whole on the medium, in order.
    landed: Vec<bool>,
}

impl ReadBack {
    /// Files the restart's answer for key `n`, which the stream left as `key` with the cut in round `rounds`.
    fn answers(
        &mut self,
        (n, key, rounds): (u64, Known, u64),
        (outcome, bytes): (crate::net::Outcome, &[u8]),
    ) {
        use crate::net::Outcome as Fetched;
        let version = (bytes.get(8..16)).map(|field| u64::from_le_bytes(field.try_into().unwrap()));
        let removed = u64::from(key.removed > 0);
        match (outcome, version) {
            (Fetched::Complete, Some(version)) if bytes == stream_object(n, version) => {
                if key.stands.is_none() && key.open.is_none() {
                    self.removed_but_served.push((n, version));
                } else if Some(version) != key.stands && Some(version) != key.open {
                    self.older.push((n, version));
                } else {
                    self.replaced_and_served += removed;
                }
            }
            (Fetched::Missing, _) if !bytes.is_empty() => {
                (self.other).push(format!("key {n}: a miss with {} bytes", bytes.len()));
            }
            (Fetched::Missing, _) if key.stands.is_none() => self.removed_and_missing += removed,
            (Fetched::Missing, _) if key.leaving || key.settled + AT_REST > rounds => {}
            (Fetched::Missing, _) => self.lost.push(n),
            (other, _) => (self.other).push(format!("key {n}: {other:?}, {} bytes", bytes.len())),
        }
    }
}

/// Whether a block of `landed` is torn ahead of one that stands whole.
fn torn_ahead_of_a_whole_block(landed: &[bool]) -> bool {
    let torn = landed.iter().position(|whole| !whole);
    torn.is_some_and(|torn| landed[torn..].contains(&true))
}

const STREAM_KEYS: u64 = 16;
/// The test uses `AT_REST` as the minimum age, in rounds, for counting a missing `Published` PUT as lost.
const AT_REST: u64 = 1_000;
const RESEND_ROUNDS: u64 = 200;

fn stream_key(n: u64) -> [u8; 32] {
    let mut key = [0x4B_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn stream_object(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

/// The defects a stream runs under, each off by default.
#[derive(Debug, Clone, Copy, Default)]
struct Planted {
    /// `capacity` enables `warm_sim::FLOORLESS` during the run that ends at the cut.
    capacity: bool,
    /// With `Some(lsn)`, the script injects `DeviceStatus::Kernel(-5)` into the first pending journal write it
    /// captures at `head >= lsn`, and lands that write's bytes on their unit when it cuts the power.
    fails_from: Option<u64>,
    slow: Option<Slow>,
}

#[derive(Debug, Clone, Copy)]
struct Slow {
    write_us: u64,
    removals_a_round: u64,
}

const STALL_ROUNDS: u64 = 3_000;

fn cut_and_read_back(drawn: impl Fn(u64) -> u64, planted: Planted) -> ReadBack {
    use super::{get, put, single_reach_served};
    use crate::host::recover::Role;
    use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
    use crate::storage::IO_UNIT;
    use crate::storage::device::sim::{Attempt, Captured, Fault};
    use crate::storage::device::{DeviceStatus, Operation};
    use crate::storage::warm_sim::FLOORLESS;

    roll_tests::reset();
    let (config, plan, volume) = match planted.slow {
        None => stream_volume(),
        Some(_) => slow_volume(),
    };
    let region = delta_blocks(&plan.layout());
    let journal = plan.layout().units - region..plan.layout().units;
    let drawn = drawn(region);
    let mut known = vec![Known::default(); STREAM_KEYS as usize];
    let (mut rounds, mut visits, mut upload) = (0_u64, 0_u64, None);
    let mut removing = None::<(u64, u64, u64)>;
    let (mut cut, mut head_at_cut, mut lead) = (None::<Volume>, 0_u64, 0_u64);
    let (mut moved, mut stalled) = ((0_u64, 0_u64), false);
    let mut oldest_us = 0_u64;
    let (mut writing, mut landed) = (None, Vec::new());
    let (mut failed, mut rewritten, mut landed_over) = (None::<Attempt>, false, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        let Ok(Some(head)) = (round.storage).with_suffix(|log| log.is_open().then(|| log.head()))
        else {
            return;
        };
        lead = lead.max(head.saturating_sub(volume.shard().cut));
        if head != moved.0 {
            moved = (head, rounds);
        }
        if let Some(slow) = planted.slow {
            round.control.advance_to(round.now);
            for token in round.control.ready(super::Stage::Post) {
                let answered = round.now - ROUND_US + slow.write_us;
                let _already_delayed = round.control.try_delay(token, answered);
            }
            for _ in 0..slow.removals_a_round {
                let _refused = round.storage.probe_append(round.now * 1_000);
            }
            let now_ns = round.now * 1_000;
            let read = (round.storage).with_suffix(|log| log.backlog(|| Some(now_ns)));
            let age_ns = (read.expect("the capture mutex")).and_then(|backlog| backlog.age_ns);
            oldest_us = oldest_us.max(age_ns.unwrap_or(0) / 1_000);
            for event in &round.control.capture().events {
                if let Captured::Submitted {
                    token,
                    operation: Operation::Write,
                    device,
                    ..
                } = *event
                    && journal.contains(&(device.start() / IO_UNIT as u64))
                {
                    writing = Some((token, device.start()));
                }
            }
        }
        if planted.fails_from.is_some_and(|from| head >= from) && failed.is_none() {
            for event in &round.control.capture().events {
                if let Captured::Submitted {
                    token,
                    operation: Operation::Write,
                    device,
                    ..
                } = *event
                    && failed.is_none()
                    && journal.contains(&(device.start() / IO_UNIT as u64))
                    && let Some(bytes) = round.control.submitted(token)
                {
                    let status = Fault::Status(DeviceStatus::Kernel(-5));
                    round.control.try_fault(token, status).unwrap();
                    let start = device.start();
                    failed = Some(Attempt { start, bytes });
                }
            }
        }
        round.control.clear_capture();
        let stands = failed.as_ref().map(|attempt| {
            let start = usize::try_from(attempt.start).unwrap();
            round.control.device(start, attempt.bytes.len()) == attempt.bytes
        });
        rewritten = rewritten || stands == Some(true);
        let retaken = rewritten && stands == Some(false);
        stalled = rounds >= moved.1 + STALL_ROUNDS;
        if head >= drawn || retaken || stalled {
            if let Some(attempt) = &failed {
                landed_over = Some(retaken);
                round.control.land_attempt(attempt);
            }
            let out = writing.filter(|_| planted.slow.is_some());
            let out = out.and_then(|(token, start)| Some((start, round.control.submitted(token)?)));
            round.control.cut(7);
            if let Some((start, bytes)) = out {
                let mut draws = SplitMix64::new(drawn);
                for (n, block) in (0_u64..).zip(bytes.chunks(IO_UNIT)) {
                    if draws.below(4) > 0 {
                        let start = start + n * IO_UNIT as u64;
                        let bytes = block.to_vec();
                        round.control.land_attempt(&Attempt { start, bytes });
                    }
                }
                // The cut lands some of the command itself, so the medium says what stands and not the draws.
                landed = (bytes.chunks(IO_UNIT).enumerate())
                    .map(|(n, block)| {
                        let start = usize::try_from(start).unwrap() + n * IO_UNIT;
                        round.control.device(start, block.len()) == block
                    })
                    .collect();
            }
            (cut, head_at_cut) = (Some(volume.copied()), head);
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        if client.state() != SessionState::Active {
            return;
        }
        while let Some(invalidated) = client.take_invalidated() {
            let Some((n, version, _)) = removing else {
                continue;
            };
            if (invalidated.key, invalidated.high) == (stream_key(n), version) {
                let key = &mut known[n as usize];
                (key.removed, key.stands, key.leaving) = (version, None, false);
                (key.settled, removing) = (rounds, None);
            }
        }
        let n = visits % STREAM_KEYS;
        if let Some((_, version, sent)) = &mut removing {
            let due = rounds >= *sent + RESEND_ROUNDS;
            if due && client.invalidate(stream_key(n), 0, *version).is_ok() {
                *sent = rounds;
            }
            return;
        }
        let key = &mut known[n as usize];
        // After a failed write, the test preserves standing versions of even-numbered keys for restart checks.
        let stays = failed.is_some() && n.is_multiple_of(2);
        if stays && key.stands.is_some() {
            visits += 1;
            return;
        }
        if let Some(version) = key.stands {
            if client.invalidate(stream_key(n), 0, version).is_ok() {
                (key.leaving, removing) = (true, Some((n, version, rounds)));
            }
            return;
        }
        let replaces = key.removed == 0 || (n + visits / STREAM_KEYS).is_multiple_of(2);
        if !replaces && upload.is_none() {
            visits += 1;
            return;
        }
        let version = key.removed + 1;
        key.open = Some(version);
        let (named, object) = ((stream_key(n), version), stream_object(n, version));
        if let Some(outcome) = put(client, &mut upload, named, &object, round.now).0 {
            (key.open, key.settled) = (None, rounds);
            match outcome {
                UploadOutcome::Published => key.stands = Some(version),
                UploadOutcome::Failed(_) => {}
                _ => key.open = Some(version),
            }
            visits += 1;
        }
    };
    let device = || (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let stepping = Stepping {
        close: planted.fails_from.is_some(),
        ..LAB
    };
    let (bytes, serving) = (config.volume_bytes, (1, Some(stepping)));
    FLOORLESS.set(planted.capacity);
    let serve = |held: (Role, &Volume), script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        match planted.slow {
            None => single_reach_served(device(), &plan, bytes, held, serving, script),
            Some(_) => tenure_under(&plan, bytes, held, serving, script).0,
        }
    };
    serve((Role::Fresh, &volume), script);
    FLOORLESS.set(false);
    let cut = cut.expect("the power was cut");
    let record = cut.shard();
    let mut back = ReadBack {
        region,
        drawn,
        head: head_at_cut,
        cut: record.cut,
        capture: record.checkpoint.map_or(0, |named| named.capture),
        rolls: roll_tests::starts(),
        lead,
        stalled,
        landed_over,
        oldest_us,
        landed,
        ..ReadBack::default()
    };
    let (mut fetch, mut next) = (None, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        back.installed = round.installed;
        if next == STREAM_KEYS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        let Some((outcome, bytes)) = get(client, &mut fetch, stream_key(next), round.now) else {
            return;
        };
        back.answers((next, known[next as usize], rounds), (outcome, &bytes));
        next += 1;
    };
    let exit = serve((Role::Restart, &cut), script);
    assert_eq!(exit, Exit::Stopped, "{back:?}");
    back
}

fn drawn_in(turn: u64) -> impl Fn(u64) -> u64 {
    move |region| (turn - 1) * region + SplitMix64::new(turn).below(region)
}

fn holds_each_removal(back: &ReadBack, wrong: &str) {
    assert_eq!(back.region, 259, "premise: 256 blocks and three");
    assert_eq!(back.rolls, 0, "{back:?}");
    assert!(
        back.lead <= back.region,
        "{wrong}: a block took a unit whose earlier block a replay of the stored record reads: {back:?}"
    );
    assert!(
        back.installed > 0,
        "{wrong}: the restart opens warm: {back:?}"
    );
    assert_eq!(
        (&back.removed_but_served, &back.older, &back.lost),
        (&Vec::new(), &Vec::new(), &Vec::new()),
        "{wrong}: a key whose INVALIDATE was acknowledged is served, a key is served at another version than \
         its last PUT's, or a key published a thousand rounds ahead of the cut is missed: {back:?}"
    );
    assert_eq!(back.other, Vec::<String>::new(), "{back:?}");
    assert!(
        back.removed_and_missing >= 2 && back.replaced_and_served >= 2,
        "premise: the cut finds keys of both kinds: {back:?}"
    );
}

#[test]
fn a_power_cut_at_a_drawn_block_of_a_turned_journal_restarts_on_each_acknowledged_removal() {
    let wrong = "the wrong form is a reader that maps a block to its unit with no wrap, so that the blocks \
                 behind the region's last unit are read from the units behind the region";
    for turn in [2, 5] {
        let back = cut_and_read_back(drawn_in(turn), Planted::default());
        assert!(
            ((turn - 1) * back.region..turn * back.region).contains(&back.drawn)
                && back.head >= back.drawn
                && back.cut > 0
                && !back.stalled,
            "premise: the cut finds the head at a block of turn {turn}: {back:?}"
        );
        holds_each_removal(&back, wrong);
    }
}

#[test]
fn a_tenure_whose_capacity_counts_no_floor_ends_at_the_end_its_store_reserved_and_restarts_on_each_removal()
 {
    let wrong = "the wrong form is a store that records a suffix past its start and J, under a log whose \
                 capacity counts no floor";
    let planted = Planted {
        capacity: true,
        ..Planted::default()
    };
    let back = cut_and_read_back(drawn_in(2), planted);
    assert!(
        back.stalled && back.head <= back.cut + back.region && back.head > back.region / 2,
        "{wrong}: the log takes blocks toward the cut and J and stays at or below it: {back:?}"
    );
    holds_each_removal(&back, wrong);
}

#[test]
fn a_failed_block_write_that_lands_at_the_cut_finds_its_own_block_on_its_unit() {
    let wrong = "the wrong form is a tenure that goes on turning behind a block write with an error status, \
                 whose attempt can land later on a unit the next turn took";
    let planted = Planted {
        fails_from: Some(100),
        ..Planted::default()
    };
    let back = cut_and_read_back(|_| u64::MAX, planted);
    assert_eq!(
        (back.landed_over, back.stalled),
        (Some(false), true),
        "{wrong}: the tenure takes no unit again behind the failed write, so the landing changes no byte: \
         {back:?}"
    );
    assert!(back.head <= back.region, "{wrong}: {back:?}");
    holds_each_removal(&back, wrong);
}

struct LostPublish {
    inner: Shared,
    armed: Rc<Cell<bool>>,
    commit: bool,
}

impl Store for LostPublish {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        let named = ShardRecord::decode(value).map(|record| record.checkpoint);
        let publish = matches!(key, Key::Shard(_))
            && named.is_ok_and(|named| named != fresh_tests::shard_now(&self.inner).checkpoint);
        if publish && self.armed.replace(false) {
            let arm = Arm::Timeout {
                commit: self.commit,
            };
            self.inner.0.borrow_mut().schedule(arm);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[derive(Debug, Default)]
struct Unanswered {
    region: u64,
    capacity_at_loss: u64,
    head_at_loss: u64,
    store_took_it: bool,
    refused_ahead: u64,
    taken_ahead: Vec<u64>,
    raised_ahead: Option<u64>,
    odd: Vec<String>,
    capacity_behind: u64,
    taken_behind: u64,
    rolls: u32,
}

const HELD_ROUNDS: u64 = 50;
const PROBES: u32 = 64;

fn unanswered(commit: bool) -> (Exit, Unanswered) {
    use super::single_reach_over;
    use crate::host::recover::Role;

    roll_tests::reset();
    let (config, plan, volume) = single_reach(64);
    let shard = Key::Shard(volume.shard().shard);
    let commits = || volume.store.0.borrow().commit_count(&shard);
    let region = delta_blocks(&plan.layout());
    let freed = |capacity: u64, from: usize| {
        let store = volume.store.0.borrow();
        let versions = store.versions(&shard);
        let past = |position: &usize| {
            let record = versions.get(*position - 1)?;
            let record = ShardRecord::decode(&record.value).ok()?;
            Some(*position > from && record.cut + region > capacity)
        };
        (store.acknowledged(&shard).iter()).any(|position| past(position) == Some(true))
    };
    let armed = Rc::new(Cell::new(false));
    let mut seen = Unanswered {
        region,
        ..Unanswered::default()
    };
    let (mut rounds, mut open, mut arming) = (0_u64, false, true);
    let mut before = 0_u64;
    let mut ahead = volume.shard().checkpoint;
    let mut lost = None::<(usize, u64)>;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        let log = (round.storage).with_suffix(|log| (log.head(), log.capacity()));
        let Ok((head, capacity)) = log else {
            return;
        };
        if lost.is_none() {
            if arming || armed.get() {
                before = capacity;
                if arming && head >= seen.region + 40 {
                    (arming, ahead) = (false, volume.shard().checkpoint);
                    armed.set(true);
                }
                if rounds.is_multiple_of(50)
                    && let Some(Err(refused)) = round.storage.probe_append(round.now * 1_000)
                {
                    seen.odd.push(format!("ahead of the Publish: {refused:?}"));
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            lost = Some((commits(), rounds));
            (seen.capacity_at_loss, seen.head_at_loss) = (before, head);
            seen.store_took_it = volume.shard().checkpoint != ahead;
        }
        let Some((at, since)) = lost else {
            return;
        };
        let (mut taken, mut refused) = (Vec::new(), None);
        for _ in 0..PROBES {
            match round.storage.probe_append(round.now * 1_000) {
                Some(Ok(position)) => taken.push(position >> 16),
                Some(Err(refusal)) => refused = Some(refusal),
                None => {}
            }
            if refused.is_some() {
                break;
            }
        }
        taken.retain(|lsn| *lsn >= seen.capacity_at_loss);
        if freed(seen.capacity_at_loss, at) {
            seen.capacity_behind = capacity;
            seen.taken_behind += taken.len() as u64;
        } else {
            let raised = (capacity > seen.capacity_at_loss).then_some(capacity);
            seen.raised_ahead = seen.raised_ahead.or(raised);
            seen.taken_ahead.extend(taken);
            match refused {
                Some(SuffixRefusal::Capacity | SuffixRefusal::Reserved) => seen.refused_ahead += 1,
                Some(SuffixRefusal::Queue) | None => {}
                Some(other) => seen.odd.push(format!("behind the Publish: {other:?}")),
            }
        }
        if seen.taken_behind >= 40 || rounds >= since + 100_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, (Role::Fresh, &volume));
    let slow = Stepping {
        store_us: 10_000,
        ..LAB
    };
    let serving = (1, Some(slow));
    let exit = single_reach_over(device, &plan, held, serving, script, |_, _, storage| {
        let store = LostPublish {
            inner: volume.store.clone(),
            armed: Rc::clone(&armed),
            commit,
        };
        let client = StoreClient::open(store, MemLog::default());
        Lane::inline(client.unwrap(), storage)
    });
    seen.rolls = roll_tests::starts();
    (exit, seen)
}

#[test]
fn a_publish_the_store_leaves_unanswered_under_reuse_frees_no_unit_until_a_commit_is_acknowledged()
{
    let wrong =
        "the wrong form is a log whose capacity follows the cut of a Publish from its submit";
    for commit in [true, false] {
        let (exit, seen) = unanswered(commit);
        assert_eq!((exit, seen.rolls), (Exit::Stopped, 0), "{commit}: {seen:?}");
        assert!(
            seen.capacity_at_loss > seen.region
                && seen.head_at_loss < seen.capacity_at_loss
                && seen.store_took_it == commit,
            "premise: the unanswered Publish is of the second turn, and the store took it or did not: \
             {commit}: {seen:?}"
        );
        assert_eq!(seen.odd, Vec::<String>::new(), "{commit}: {seen:?}");
        assert!(
            seen.refused_ahead >= HELD_ROUNDS,
            "premise: the log is refused at its reserved end or its capacity through {HELD_ROUNDS} rounds \
             with no such commit acknowledged: {commit}: {seen:?}"
        );
        assert_eq!(
            (&seen.taken_ahead, seen.raised_ahead),
            (&Vec::new(), None),
            "{wrong}: ahead of the acknowledged commit of a record whose cut and J pass its capacity, the log \
             takes no block at or past that capacity: {commit}: {seen:?}"
        );
        assert!(
            seen.capacity_behind > seen.capacity_at_loss && seen.taken_behind >= 40,
            "behind that commit the log takes the span: {commit}: {seen:?}"
        );
    }
}

fn slow_volume() -> (Config, Plan, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        object_bytes: 1 << 10,
        volume_iops: Some(256_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    (config, plan, volume)
}

fn stream_volume() -> (Config, Plan, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 64,
        object_bytes: 1 << 10,
        volume_bytes: 1 << 24,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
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
    (config, plan, volume)
}

/// One second of the fixture's clock, in rounds.
const SECOND: u64 = 10_000;

/// What a tenure of [`strayed`] left. Each time is a round of the tenure's serving.
#[derive(Debug)]
struct Strayed {
    exit: Exit,
    region: u64,
    opened_at: u64,
    /// The changes the log took.
    taken: u64,
    /// The round in which a write of a delta block was given an error status.
    failed_at: Option<u64>,
    /// The first round behind that write in which the log refused a change, and the changes it refused.
    refused_from: Option<u64>,
    refused: u64,
    ended_at: u64,
    rolls: u32,
    told: Option<StrayedRoll>,
}

/// One tenure that `run` serves over `plan`'s layout: it offers its log a change each `pace` rounds from its
/// open, and the first write of a delta block that its device accepts behind `fails_behind` changes ends with
/// an error status and moves no byte. The tenure ends by its own roll, or stopped at 90 s.
fn strayed(
    plan: &Plan,
    volume: &Volume,
    (fails_behind, pace): (u64, u64),
    run: impl FnOnce(&mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)) -> Exit,
) -> Strayed {
    use super::{Captured, DeviceStatus, Fault, IO_UNIT, Operation, STRAYED};

    roll_tests::reset();
    STRAYED.set(None);
    let layout = plan.layout();
    let region = delta_blocks(&layout);
    let delta = (layout.units - region) * IO_UNIT as u64..layout.units * IO_UNIT as u64;
    let (mut taken, mut refused) = (0_u64, 0_u64);
    let (mut rounds, mut opened_at) = (0_u64, None);
    let (mut failed_at, mut refused_from) = (None, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        for event in &round.control.capture().events {
            let Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } = *event
            else {
                continue;
            };
            let due = failed_at.is_none() && opened_at.is_some() && taken >= fails_behind;
            let status = Fault::Status(DeviceStatus::Kernel(-5));
            if due
                && delta.contains(&device.start())
                && round.control.try_fault(token, status).is_ok()
            {
                failed_at = Some(rounds);
            }
        }
        round.control.clear_capture();
        if !rounds.is_multiple_of(pace) {
            return;
        }
        if opened_at.is_none() && opened(volume) {
            opened_at = Some(rounds);
        }
        if opened_at.is_none() {
            return;
        }
        match round.storage.probe_append(round.now * 1_000) {
            Some(Ok(_)) => taken += 1,
            _ if failed_at.is_some() => {
                refused += 1;
                refused_from = refused_from.or(Some(rounds));
            }
            _ => {}
        }
        if rounds >= 90 * SECOND {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = run(script);
    Strayed {
        exit,
        region,
        opened_at: opened_at.unwrap_or_default(),
        taken,
        failed_at,
        refused_from,
        refused,
        ended_at: rounds,
        rolls: roll_tests::starts(),
        told: STRAYED.get(),
    }
}

fn strayed_of_single_reach(
    held: (&Config, &Plan, &Volume),
    role: Role,
    fails_behind: u64,
    stepping: Stepping,
) -> Strayed {
    let (config, plan, volume) = held;
    strayed(plan, volume, (fails_behind, 50), |script| {
        let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
        let serving = (1, Some(stepping));
        single_reach_served(
            device,
            plan,
            config.volume_bytes,
            (role, volume),
            serving,
            script,
        )
    })
}

/// The rounds a warm tenure over `volume` serves until its client's first PUT is published, and the PUT tries
/// that ended otherwise ahead of it.
fn rounds_to_the_next_fill((config, plan, volume): (&Config, &Plan, &Volume)) -> (u64, u64, Exit) {
    use super::put;
    use crate::net::UploadOutcome;

    let object = ring_object(0, 1);
    let (mut upload, mut rounds, mut failed) = (None, 0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        let named = (ring_key(0), 1);
        match put(
            &mut round.clients[0],
            &mut upload,
            named,
            &object,
            round.now,
        )
        .0
        {
            None => {}
            Some(UploadOutcome::Published) => round.stop.store(true, Ordering::Relaxed),
            Some(_) => failed += 1,
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (Role::Restart, volume);
    let exit = single_reach_served(
        device,
        plan,
        config.volume_bytes,
        held,
        (1, Some(LAB)),
        script,
    );
    (rounds, failed, exit)
}

/// A failed write of a delta block ends a turned tenure's second use of its journal, and the tenure stands past
/// its bound in that round. Ten seconds behind its open, with no start before its own, its roll withdraws it
/// inside a second, and the tenure behind it publishes a fill inside a tenth of a second of its serving. A roll
/// that waited for the tenure's 50 s would refuse changes for 40 s.
#[test]
fn a_failed_journal_write_ten_seconds_behind_a_turned_tenure_s_open_is_followed_by_its_roll_inside_a_second()
 {
    let (config, plan, volume) = single_reach(64);
    let held = (&config, &plan, &volume);
    let left = strayed_of_single_reach(held, Role::Fresh, 2_000, LAB);
    assert_eq!(left.region, 259, "premise");
    let failed_at = left.failed_at.expect("a write of a delta block failed");
    assert!(
        failed_at - left.opened_at < 40 * SECOND && left.taken > 3 * left.region,
        "premise: the tenure is younger than 50 s and has turned: {left:?}"
    );
    assert_eq!(
        (left.rolls, &left.exit, left.told),
        (1, &Exit::Rerun(Rerun::Planned), Some(StrayedRoll::AtOnce)),
        "{left:?}"
    );
    assert!(
        left.ended_at - failed_at <= SECOND,
        "the roll withdraws the tenure inside one second of the failed write: {left:?}"
    );
    let (rounds, failed, exit) = rounds_to_the_next_fill(held);
    assert_eq!((failed, &exit), (0, &Exit::Stopped), "{rounds}");
    assert!(
        rounds <= SECOND / 10,
        "the next tenure's first fill: {rounds}"
    );
}

/// A failed write in a tenure's first region leaves its log with one use. The roll ends the supervisor's first
/// tenure no later than one second after the region's end.
#[test]
fn a_failed_journal_write_in_a_tenure_s_first_region_is_followed_by_its_roll_at_the_region_s_end() {
    let (config, plan, volume) = single_reach(64);
    let held = (&config, &plan, &volume);
    let left = strayed_of_single_reach(held, Role::Fresh, 100, LAB);
    let failed_at = left.failed_at.expect("a write of a delta block failed");
    assert!(
        failed_at - left.opened_at < 5 * SECOND && left.taken <= left.region,
        "premise: the write fails in the tenure's first region: {left:?}"
    );
    assert_eq!(
        (left.rolls, &left.exit, left.told),
        (1, &Exit::Rerun(Rerun::Planned), Some(StrayedRoll::AtOnce)),
        "{left:?}"
    );
    assert!(
        left.ended_at <= left.opened_at + left.region * 50 + SECOND,
        "the roll withdraws the tenure inside one second of its region's end: {left:?}"
    );
    assert!(
        (left.refused_from).is_none_or(|from| left.ended_at - from <= SECOND),
        "the log refuses changes for one second at the most: {left:?}"
    );
    let (rounds, failed, exit) = rounds_to_the_next_fill(held);
    assert_eq!((failed, &exit), (0, &Exit::Stopped), "{rounds}");
    assert!(
        rounds <= SECOND / 10,
        "the next tenure's first fill: {rounds}"
    );
}

/// Two tenures in a row each meet a failed write in their first region. The first, with no start before its own,
/// rolls at its region's end. The second, whose start lies inside 50 s of the first's, serves at its bound until
/// it is 50 s old and rolls then, as every tenure of a record that names no standby did.
#[test]
fn the_second_of_two_tenures_in_a_row_that_meet_a_failed_journal_write_rolls_at_its_fifty_seconds()
{
    let (config, plan, volume) = single_reach(64);
    let held = (&config, &plan, &volume);
    let first = strayed_of_single_reach(held, Role::Fresh, 100, LAB);
    assert_eq!(
        (first.rolls, &first.exit, first.told),
        (1, &Exit::Rerun(Rerun::Planned), Some(StrayedRoll::AtOnce)),
        "{first:?}"
    );
    assert!(first.ended_at < 5 * SECOND, "premise: {first:?}");
    let close = Stepping { close: true, ..LAB };
    let second = strayed_of_single_reach(held, Role::Restart, 100, close);
    let from = second
        .refused_from
        .expect("the log refuses a change at its region's end");
    assert!(
        second.failed_at.is_some() && from < 6 * SECOND,
        "premise: {second:?}"
    );
    let aged = Some(StrayedRoll::Aged {
        least_us: 50_000_000,
    });
    assert_eq!(
        (second.rolls, &second.exit, second.told),
        (1, &Exit::Rerun(Rerun::Planned), aged),
        "{second:?}"
    );
    assert!(
        (50 * SECOND..51 * SECOND).contains(&second.ended_at),
        "the second tenure's roll withdraws it between 50 and 51 s behind its first round: {second:?}"
    );
}

/// Over a record that names a standby a due roll starts whatever the tenure's age and whatever its start's
/// bit: a tenure whose start lies inside 50 s of the one before, and which met a failed write of a delta block,
/// rolls at its region's end.
#[test]
fn a_tenure_of_a_record_that_names_a_standby_rolls_at_its_bound_behind_a_failed_journal_write() {
    use super::{planned, tenure_under};
    use crate::failover::takeover::tests::{d_host, designate};

    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    designate(&volume.store, Some(d_host()));
    let close = Stepping { close: true, ..LAB };
    let left = strayed(&plan, &volume, (100, 10), |script| {
        let held = (Role::Fresh, &volume);
        tenure_under(&plan, config.volume_bytes, held, (1, Some(close)), script).0
    });
    assert!(left.failed_at.is_some(), "premise: {left:?}");
    assert_eq!(
        (&left.exit, left.told),
        (&Exit::Rerun(Rerun::Planned), Some(StrayedRoll::AtOnce)),
        "{left:?}"
    );
    assert!(
        left.ended_at < 40 * SECOND,
        "the tenure is withdrawn younger than 50 s: {left:?}"
    );
}

#[test]
fn a_failed_journal_write_sixty_seconds_behind_a_turned_tenure_s_open_is_followed_by_its_roll_once_its_room_is_taken()
 {
    let (config, plan, volume) = single_reach(64);
    let held = (&config, &plan, &volume);
    let close = Stepping { close: true, ..LAB };
    let left = strayed_of_single_reach(held, Role::Fresh, 12_000, close);
    let failed_at = left.failed_at.expect("a write of a delta block failed");
    assert!(
        failed_at > 50 * SECOND && left.taken > 3 * left.region,
        "premise: the tenure is older than 50 s and has turned: {left:?}"
    );
    assert_eq!(
        (left.rolls, &left.exit),
        (1, &Exit::Rerun(Rerun::Planned)),
        "{left:?}"
    );
    let room = cut_of_the_least_region(53) + 259 - 32 - 12_000;
    assert_eq!(
        (left.taken, left.refused),
        (12_000 + room, 0),
        "the 53rd pass cuts at block 11,882 and the region ends at block 12,141, so the tenure takes the 109 \
         changes its room holds ahead of the roll's margin of 32 blocks and refuses none: {left:?}"
    );
    assert!(
        left.ended_at - failed_at <= SECOND + room * 50,
        "the roll withdraws the tenure inside one second of the last change its room takes, one each 50 \
         rounds: {left:?}"
    );
}
/// The store of a tenure's lane over [`Shared`]. Once `armed`, the next Publish takes a timeout, which the store
/// commits when `commit`, and from that write on every request takes [`Arm::Unavailable`] while `down` holds: a
/// read returns no value and a write is unknown and does not apply.
struct Away {
    inner: Shared,
    armed: Rc<Cell<bool>>,
    down: Rc<Cell<bool>>,
    commit: bool,
}

impl Store for Away {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.down.get() {
            self.inner.schedule(Arm::Unavailable);
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if self.down.get() {
            self.inner.schedule(Arm::Unavailable);
            return self.inner.write(key, write);
        }
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        let named = ShardRecord::decode(value).map(|record| record.checkpoint);
        let publish = matches!(key, Key::Shard(_))
            && named.is_ok_and(|named| named != fresh_tests::shard_now(&self.inner).checkpoint);
        if publish && self.armed.replace(false) {
            self.inner.schedule(Arm::Timeout {
                commit: self.commit,
            });
            self.down.set(true);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The ends of a tenure's suffix log in one round.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Ends {
    head: u64,
    durable: u64,
    reserved: u64,
    certified: u64,
    capacity: u64,
}

#[derive(Debug, Default)]
struct Outage {
    region: u64,
    rolls: u32,
    store_took_it: bool,
    /// The log's ends in the round the Publish got no answer, [`SETTLE_ROUNDS`] behind it, and in the round the
    /// store answers again.
    at_loss: Ends,
    settled: Ends,
    at_return: Ends,
    /// The writes into the metadata area that the device took between the last two of those rounds.
    written_away: u64,
    /// The PUTs and INVALIDATEs the client sent between those rounds, and the PUTs that ended `Unknown`.
    asked_away: (u64, u64),
    unknown_away: u64,
    /// The PUTs published, the INVALIDATEDs and the whole GETs the client took between those rounds.
    answered_away: (u64, u64, u64),
    /// The rounds from the store's return to the round in which every block that waited is durable, and to the
    /// first PUT published, the first INVALIDATED and the first whole GET behind it.
    drained: Option<u64>,
    published: Option<u64>,
    invalidated: Option<u64>,
    fetched: Option<u64>,
}

const AWAY_KEYS: u64 = 16;
/// A view of the fixture is due every 500 rounds, so a view sent this far behind the store's last answer failed.
const SETTLE_ROUNDS: u64 = 1_000;
const AWAY_ROUNDS: u64 = 100_000;
const BEHIND_ROUNDS: u64 = 30_000;
const AWAY_RESEND_ROUNDS: u64 = 2_000;
/// The rounds between two records the case offers the log while the store is away. A writer that ran would seal
/// each record's block at its flush interval and write it, a block every `PROBE_ROUNDS`, up to the reserved end.
const PROBE_ROUNDS: u64 = 100;

/// A tenure of single reach over 64 keys takes one PUT of 1 KiB, one INVALIDATE and one GET a millisecond from one
/// client into its journal's second turn. Its next Publish gets no answer, and from that write on every request
/// of its lane's store fails for [`AWAY_ROUNDS`], 10 s. From the unanswered Publish to the store's return the case
/// also offers the log one record every [`PROBE_ROUNDS`], so sealed blocks wait for their write while the store
/// is away.
fn store_away(commit: bool) -> (Exit, Outage) {
    use super::{get, put, single_reach_over};
    use crate::host::lane::Lane;
    use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
    use crate::storage::IO_UNIT;
    use crate::storage::device::Operation;
    use crate::storage::device::sim::Captured;
    use crate::storage::store::Client as StoreClient;
    use crate::storage::store::sim::MemLog;

    roll_tests::reset();
    let (config, plan, volume) = stream_volume();
    let layout = plan.layout();
    let mut seen = Outage {
        region: delta_blocks(&layout),
        ..Outage::default()
    };
    let (armed, down) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (mut rounds, mut open, mut arming) = (0_u64, false, true);
    let mut ahead = volume.shard().checkpoint;
    let mut lost = None::<u64>;
    let (mut upload, mut putting, mut next) = (None, None::<(u64, u64)>, 0_u64);
    let (mut fetch, mut fetching) = (None, None::<u64>);
    let mut stands = [None::<u64>; AWAY_KEYS as usize];
    let mut leaving = [None::<(u64, u64)>; AWAY_KEYS as usize];
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        let log = round.storage.with_suffix(|log| {
            let recorded = log.recorded();
            Ends {
                head: log.head(),
                durable: log.durable(),
                reserved: recorded.end,
                certified: recorded.certified,
                capacity: log.capacity(),
            }
        });
        let Ok(ends) = log else {
            return;
        };
        let written = (round.control.capture().events.iter())
            .filter(|event| {
                matches!(
                    event,
                    Captured::Submitted { operation: Operation::Write, device, .. }
                        if device.start() / (IO_UNIT as u64) < layout.units
                )
            })
            .count() as u64;
        round.control.clear_capture();
        if lost.is_none() {
            if arming && ends.head >= seen.region + 40 {
                (arming, ahead) = (false, volume.shard().checkpoint);
                armed.set(true);
            } else if !arming && !armed.get() {
                lost = Some(rounds);
                seen.at_loss = ends;
                seen.store_took_it = volume.shard().checkpoint != ahead;
            }
        }
        let since = lost.map_or(0, |at| rounds - at);
        let away = (SETTLE_ROUNDS + 1..=AWAY_ROUNDS).contains(&since);
        let behind = since.checked_sub(AWAY_ROUNDS + 1);
        if since == SETTLE_ROUNDS {
            seen.settled = ends;
        }
        seen.written_away += if away { written } else { 0 };
        if since == AWAY_ROUNDS {
            seen.at_return = ends;
            down.set(false);
        }
        if behind.is_some() && ends.durable >= seen.at_return.head {
            seen.drained = seen.drained.or(behind);
        }
        if (1..AWAY_ROUNDS).contains(&since) && since.is_multiple_of(PROBE_ROUNDS) {
            round.storage.probe_append(round.now * 1_000);
        }
        let client = &mut round.clients[0];
        if client.state() != SessionState::Active {
            return;
        }
        while let Some(done) = client.take_invalidated() {
            let n = u64::from_le_bytes(done.key[..8].try_into().unwrap()) as usize;
            if leaving[n].is_some_and(|(version, _)| version == done.high) {
                leaving[n] = None;
                stands[n] = stands[n].filter(|version| *version > done.high);
                seen.answered_away.1 += u64::from(away);
                seen.invalidated = seen.invalidated.or(behind);
            }
        }
        if rounds.is_multiple_of(10) {
            let n = ((next + AWAY_KEYS / 2) % AWAY_KEYS) as usize;
            if let Some(version) = stands[n]
                && leaving[n].is_none_or(|(_, sent)| rounds >= sent + AWAY_RESEND_ROUNDS)
                && client.invalidate(ring_key(n as u64), 0, version).is_ok()
            {
                leaving[n] = Some((version, rounds));
                seen.asked_away.1 += u64::from(away);
            }
            if putting.is_none() {
                putting = Some((next % AWAY_KEYS, 1 + next / AWAY_KEYS));
                next += 1;
                seen.asked_away.0 += u64::from(away);
            }
            fetching = fetching.or_else(|| {
                let from = next + 3;
                (0..AWAY_KEYS)
                    .map(|k| (from + k) % AWAY_KEYS)
                    .find(|k| stands[*k as usize].is_some() && leaving[*k as usize].is_none())
            });
        }
        if let Some(n) = fetching
            && let Some((outcome, bytes)) = get(client, &mut fetch, ring_key(n), round.now)
        {
            if outcome == Fetched::Complete && bytes.len() == 1024 {
                seen.answered_away.2 += u64::from(away);
                seen.fetched = seen.fetched.or(behind);
            }
            fetching = None;
        }
        if let Some((n, version)) = putting {
            let (named, object) = ((ring_key(n), version), ring_object(n, version));
            match put(client, &mut upload, named, &object, round.now).0 {
                None => {}
                Some(UploadOutcome::Published) => {
                    stands[n as usize] = Some(version);
                    seen.answered_away.0 += u64::from(away);
                    seen.published = seen.published.or(behind);
                    putting = None;
                }
                Some(other) => {
                    seen.unknown_away += u64::from(away && other == UploadOutcome::Unknown);
                    putting = None;
                }
            }
        }
        let answers =
            seen.published.is_some() && seen.invalidated.is_some() && seen.fetched.is_some();
        if (answers && seen.drained.is_some())
            || behind.is_some_and(|rounds| rounds >= BEHIND_ROUNDS)
        {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, (Role::Fresh, &volume));
    let exit = single_reach_over(
        device,
        &plan,
        held,
        (1, Some(LAB)),
        script,
        |_, _, storage| {
            let store = Away {
                inner: volume.store.clone(),
                armed: Rc::clone(&armed),
                down: Rc::clone(&down),
                commit,
            };
            let client = StoreClient::open(store, MemLog::default());
            Lane::inline(client.unwrap(), storage)
        },
    );
    seen.rolls = roll_tests::starts();
    (exit, seen)
}

#[test]
fn a_tenure_of_single_reach_whose_store_is_away_writes_no_block_of_its_metadata_area_until_a_read_names_it_again()
 {
    let wrong = "the wrong form is a delta writer that takes a block while the tenure holds no serving window";
    for commit in [true, false] {
        let (exit, seen) = store_away(commit);
        assert_eq!((exit, seen.rolls), (Exit::Stopped, 0), "{commit}: {seen:?}");
        assert!(
            seen.at_loss.capacity > seen.region
                && seen.at_loss.head < seen.at_loss.capacity
                && seen.store_took_it == commit,
            "premise: the unanswered Publish is of the second turn, and the store took it or did not: \
             {commit}: {seen:?}"
        );
        assert_eq!(
            seen.written_away, 0,
            "{wrong}: a tenure of single reach holds its window by a shard-record read that names it \
             (RECORD-WINDOW), and outside its window it writes nothing to the metadata area: {commit}: {seen:?}"
        );
        assert!(
            seen.at_return.head >= seen.at_return.durable + 2
                && seen.at_return.head < seen.at_return.reserved,
            "{wrong}: the sealed blocks below the reserved end wait in the log while the store is away: \
             {commit}: {seen:?}"
        );
        assert_eq!(
            (
                seen.settled.durable,
                seen.settled.reserved,
                seen.settled.certified,
                seen.settled.capacity
            ),
            (
                seen.at_return.durable,
                seen.at_return.reserved,
                seen.at_return.certified,
                seen.at_return.capacity
            ),
            "the durable end, the reserved end, the certified end and the capacity stand while the store is \
             away: {commit}: {seen:?}"
        );
        assert!(
            seen.asked_away.0 >= 100 && seen.asked_away.1 >= 20 && seen.unknown_away >= 100,
            "premise: the client sends PUTs and INVALIDATEs while the store is away, and its PUTs end \
             `Unknown`: {commit}: {seen:?}"
        );
        assert_eq!(
            seen.answered_away,
            (0, 0, 0),
            "outside its window the owner publishes no PUT, sends no INVALIDATED and serves no GET: \
             {commit}: {seen:?}"
        );
        assert!(
            seen.drained.is_some_and(|rounds| rounds <= 100),
            "behind the first read that names the tenure the blocks that waited leave, one a round: \
             {commit}: {seen:?}"
        );
        assert!(
            seen.published.is_some_and(|rounds| rounds <= 10_000)
                && seen.invalidated.is_some()
                && seen.fetched.is_some(),
            "the owner publishes a PUT within a second of the store's return, 3,897 rounds in the reading, \
             and answers an INVALIDATE and a GET again: {commit}: {seen:?}"
        );
    }
}

#[test]
fn a_restart_over_a_volume_record_of_16384_delta_blocks_loads_warm_by_its_record_and_serves_each_object_put_ahead_of_a_power_cut()
 {
    use super::{get, journal_at_rest, put_for};
    use crate::net::{Outcome as Fetched, UploadOutcome};

    const OBJECTS: u64 = 64;
    roll_tests::reset();
    let keys = 16_384;
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: keys,
        object_bytes: 1 << 10,
        ..configured()
    };
    let recorded = laid(keys, 16_384);
    let fresh = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
    assert_ne!(
        fresh.layout(),
        recorded,
        "premise: a new volume lays out more"
    );
    let plan = recorded_on(&config, Some(DeviceKind::Nvme), &recorded).expect("the record plans");
    assert_eq!(delta_blocks(&plan.layout()), 16_387);
    let record = VolumeRecord {
        layout: recorded,
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let key = |n: u64| {
        let mut key = [0x52_u8; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        key
    };
    let object = vec![0x5A_u8; 1024];
    let (mut upload, mut published, mut waited) = (None, 0_u64, 0_u32);
    let mut cut = None::<Volume>;
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        if published < OBJECTS {
            let client = &mut round.clients[0];
            let fill = (&object[..], 86_400_000);
            let outcome = put_for(client, &mut upload, (key(published), 0), fill, round.now).0;
            if outcome == Some(UploadOutcome::Published) {
                published += 1;
            }
            return;
        }
        waited += 1;
        if journal_at_rest(round) || waited == 1_000 {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = || (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let (bytes, serving) = (config.volume_bytes, (1, Some(LAB)));
    single_reach_served(
        device(),
        &plan,
        bytes,
        (Role::Fresh, &volume),
        serving,
        script,
    );
    assert_eq!(published, OBJECTS);
    let cut = cut.expect("the power was cut behind the PUTs");

    let again = recorded_on(&config, Some(DeviceKind::Nvme), &recorded);
    let again = again.expect("the record plans at the restart");
    let (mut fetch, mut next, mut complete, mut installed) = (None, 0_u64, 0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        if next == OBJECTS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let client = &mut round.clients[0];
        let Some((outcome, bytes)) = get(client, &mut fetch, key(next), round.now) else {
            return;
        };
        let whole = matches!(outcome, Fetched::Complete) && bytes == object;
        (complete, next) = (complete + u64::from(whole), next + 1);
    };
    let restart = (Role::Restart, &cut);
    let exit = single_reach_served(device(), &again, bytes, restart, serving, script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        (installed, complete),
        (OBJECTS, OBJECTS),
        "the restart installs each object warm and serves it"
    );
}

/// What [`filled_fresh`] leaves: the volume, its plan and the cut of each publication behind the open's.
pub(super) struct Filled {
    pub(super) config: Config,
    pub(super) plan: Plan,
    pub(super) volume: Volume,
    pub(super) stepping: Stepping,
    members: u64,
    cuts: Vec<u64>,
}

/// A fresh tenure on the plan of an `ebs` volume publishes `members` objects of 1 KiB over four uploads at a time
/// and stops. Its passes write and read back runs of `run` units.
/// `flush_ns` replaces the age at which the plan's log seals an open block.
pub(super) fn filled_fresh(members: u64, run: u32, flush_ns: Option<u32>) -> Filled {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    use super::{Upload, put_for};
    use crate::net::UploadOutcome;

    type Job = Reverse<(u64, u64, u64, u32)>;
    type Lane = (Upload, Option<(u64, u32)>, Vec<u8>);
    roll_tests::reset();
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: members,
        object_bytes: 1 << 10,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let bounds = flush_ns.map(|flush_ns| super::SuffixBounds {
        limits: crate::storage::checkpoint::SuffixLimits {
            flush_ns,
            ..plan.suffix.limits
        },
        ..plan.suffix
    });
    let stepping = Stepping {
        pass_run: Some(run),
        bounds,
        ..LAB
    };
    let mut jobs: BinaryHeap<Job> = (0..members).map(|n| Reverse((0, n, n, 0))).collect();
    let mut lanes: Vec<Lane> = (0..4).map(|_| (None, None, Vec::new())).collect();
    let (mut published, mut seq) = (0_u64, members);
    let (mut cut, mut cuts) = (0_u64, Vec::new());
    let fill = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        if volume.shard().cut != cut {
            cut = volume.shard().cut;
            cuts.push(cut);
        }
        for (lane, (upload, job, object)) in lanes.iter_mut().enumerate() {
            if job.is_none() {
                match jobs.peek() {
                    Some(&Reverse((at, _, n, tries))) if at <= now => {
                        jobs.pop();
                        *object = ring_object(n, 1);
                        *job = Some((n, tries));
                    }
                    _ => continue,
                }
            }
            let (n, tries) = job.expect("a job");
            let put = (&object[..], 86_400_000);
            let client = &mut round.clients[lane % 2];
            let Some(outcome) = put_for(client, upload, (ring_key(n), 1), put, now).0 else {
                continue;
            };
            *job = None;
            match outcome {
                UploadOutcome::Published => published += 1,
                _ => {
                    seq += 1;
                    let wait = (5_000_u64 << tries.min(6)).min(320_000);
                    jobs.push(Reverse((now + wait, seq, n, tries + 1)));
                }
            }
        }
        if published == members {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, (2, Some(stepping)), fill);
    assert_eq!(
        (exit, published),
        (Exit::Stopped, members),
        "premise: the fresh tenure publishes each object"
    );
    Filled {
        config,
        plan,
        volume,
        stepping,
        members,
        cuts,
    }
}

/// What the restarted tenure of [`beside_late_units`] leaves: the entries its warm load installed, the fills its
/// log took and refused `Capacity`, the fills it refused otherwise, the longest time from a taken fill to a
/// `Capacity` refusal behind it, the cut of the publication at its open, and the cut of each publication that
/// followed the first fill.
#[derive(Debug)]
struct Beside {
    exit: Exit,
    installed: u64,
    taken: u64,
    refused: u64,
    other: u64,
    stop_us: u64,
    opened_cut: u64,
    cuts: Vec<u64>,
}

/// A tenure restarts over the volume of `filled`, loads its objects and publishes at its open. Its log then takes
/// `rate` evicting fills a second for `span_s` seconds. From the first of those fills on the device answers each
/// command of 32 KiB or more `late_us` behind its submit: the tenure's checkpoint-unit commands of a whole run,
/// one at a time. The device answers every command ahead of that fill, the open's pass among them, at the next
/// round.
fn beside_late_units(filled: &Filled, late_us: u64, (rate, span_s): (u64, u64)) -> Beside {
    use super::Stage;
    use crate::host::serve::loop_tests::ROUND_US;

    const RUN_SECTORS: u16 = 64;
    roll_tests::reset();
    let (config, plan, volume) = (&filled.config, &filled.plan, &filled.volume);
    let before = volume.shard().checkpoint.map(|named| named.session);
    let session = |volume: &Volume| volume.shard().checkpoint.map(|named| named.session);
    let span_us = span_s * 1_000_000;
    let (mut rounds, mut installed, mut began) = (0_u64, 0_u64, None::<u64>);
    let (mut due_all, mut taken, mut refused, mut other) = (0_u64, 0_u64, 0_u64, 0_u64);
    let (mut last_us, mut stop_us) = (0_u64, 0_u64);
    let (mut opened_cut, mut cut, mut cuts) = (0_u64, 0_u64, Vec::new());
    let beside = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        rounds += 1;
        if began.is_none() {
            let own = rounds.is_multiple_of(50) && session(volume) != before && opened(volume);
            if rounds == 100_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            if !own {
                return;
            }
            (began, installed, cut) = (Some(now), round.installed, volume.shard().cut);
            opened_cut = cut;
        }
        let at = now - began.expect("the fills began");
        if volume.shard().cut != cut {
            cut = volume.shard().cut;
            cuts.push(cut);
        }
        round.control.advance_to(now);
        let ready = round.control.ready(Stage::Post);
        let sized = round.control.candidates(Stage::Post);
        for (token, candidate) in ready.into_iter().zip(sized) {
            let sectors = u16::from_be_bytes([candidate.0[11], candidate.0[12]]);
            if sectors >= RUN_SECTORS {
                let _already_delayed = (round.control).try_delay(token, now - ROUND_US + late_us);
            }
        }
        let due = at.min(span_us) * rate / 1_000_000;
        while due_all < due {
            due_all += 1;
            match round.storage.probe_fill(now * 1_000) {
                Some(Ok(_)) => {
                    taken += 1;
                    last_us = at;
                }
                Some(Err(SuffixRefusal::Capacity)) => {
                    refused += 1;
                    stop_us = stop_us.max(at - last_us);
                }
                _ => other += 1,
            }
        }
        if at >= span_us {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let restart = (Role::Restart, volume);
    let serving = (2, Some(filled.stepping));
    let (exit, _) = tenure_under(plan, config.volume_bytes, restart, serving, beside);
    Beside {
        exit,
        installed,
        taken,
        refused,
        other,
        stop_us,
        opened_cut,
        cuts,
    }
}

const EBS_REGION: u64 = 16_387;

#[test]
fn a_table_that_fills_starts_its_first_pass_with_half_its_region_left_and_its_second_where_it_has_doubled()
 {
    let _memory = super::holding_mib(480);
    // An age of one nanosecond seals a block a turn, and the case counts blocks.
    let filled = filled_fresh(81_920, 8, Some(1));
    assert_eq!(delta_blocks(&filled.plan.layout()), EBS_REGION, "premise");
    let half = EBS_REGION - EBS_REGION / 2;
    let first = filled.cuts.first().copied().unwrap_or(u64::MAX);
    assert!(
        (half..half + 4).contains(&first),
        "the first pass beside the PUTs starts on the first turn with half the region left, at block 8,194 or \
         one of the three behind it, since four uploads end in a turn at the most: {:?}",
        filled.cuts
    );
    let second = filled.cuts.get(1).copied().unwrap_or(u64::MAX);
    assert!(
        (2 * half..2 * half + EBS_REGION / 4).contains(&second),
        "the second pass starts where the table holds more than twice the units of the first, between block \
         16,388, where half the region is left again, and a quarter of a region behind it; a pass that led \
         by its own time alone would cut past block 24,000: {:?}",
        filled.cuts
    );
}

#[test]
fn a_restarted_tenure_whose_unit_commands_answer_4_7_ms_late_from_its_first_fill_refuses_no_fill() {
    let _memory = super::holding_mib(430);
    let filled = filled_fresh(65_536, 8, None);
    let left = beside_late_units(&filled, 4_700, (400, 45));
    assert_eq!(
        (&left.exit, left.installed),
        (&Exit::Stopped, filled.members),
        "premise: the restart loads each object: {left:?}"
    );
    assert_eq!(
        left.cuts,
        [1, 2].map(|passes| left.opened_cut + cut_of(EBS_REGION, passes)),
        "the open's pass ran ahead of every fill, so the two passes beside the 18,000 fills start with half the \
         region left, 8,194 and 16,388 blocks above the open's cut, and the 400 commands of 4.7 ms of each end \
         with room left: {left:?}"
    );
    assert!(
        left.refused == 0 && left.stop_us <= 60_000,
        "no fill waits 60 ms for the log's capacity: {left:?}"
    );
}

#[test]
fn a_fresh_tenure_on_an_ebs_volume_at_30_000_fills_a_second_starts_its_first_pass_with_half_its_region_left()
 {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), EBS_REGION, "premise");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut began, mut due_all, mut refused) = (None::<u64>, 0_u64, 0_u64);
    let (mut cut, mut cuts) = (0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        if began.is_none() && !opened(&volume) {
            return;
        }
        let at = now - *began.get_or_insert(now);
        if volume.shard().cut != cut {
            cut = volume.shard().cut;
            cuts.push(cut);
        }
        let due = at * 30_000 / 1_000_000;
        while due_all < due {
            due_all += 1;
            let fill = round.storage.probe_fill(now * 1_000);
            refused += u64::from(fill == Some(Err(SuffixRefusal::Capacity)));
        }
        if at >= 9_000_000 {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, (1, Some(LAB)), script);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        (cuts.first(), refused),
        (Some(&(EBS_REGION - EBS_REGION / 2 + 1)), 0),
        "the open's pass ran with the log closed, so the first pass beside the fills starts where 8,194 blocks \
         are sealed. Its cut seals the open block, which holds the records of less than two milliseconds, so it \
         stands at 8,195, and the log refuses no fill for its capacity: {cuts:?}"
    );
}

#[test]
fn a_cut_beside_journal_writes_of_5_milliseconds_restarts_on_each_acknowledged_removal_with_no_wrong_byte()
 {
    let wrong = "the wrong form is a start that reads a torn command of 16 blocks as damage, or that serves a \
                 version whose INVALIDATE was acknowledged";
    let slow = Slow {
        write_us: 5_000,
        removals_a_round: 12,
    };
    LIMITS.set(Some(configured().limits));
    let (mut torn, mut kinds) = (Vec::new(), Vec::new());
    for drawn in [150, 311, 502, 760, 1_023, 1_400] {
        let planted = Planted {
            slow: Some(slow),
            ..Planted::default()
        };
        let back = cut_and_read_back(|_| drawn, planted);
        assert!(
            back.head >= drawn && !back.stalled && back.oldest_us > 5_000,
            "premise: a record waited longer than one write: {back:?}"
        );
        assert!(
            back.landed.len() > 8 && back.landed.contains(&true),
            "premise: the cut finds a command out and lands some of its blocks whole: {back:?}"
        );
        torn.push(torn_ahead_of_a_whole_block(&back.landed));
        assert_eq!(
            (&back.removed_but_served, &back.older, &back.other),
            (&Vec::new(), &Vec::new(), &Vec::new()),
            "{wrong}: {back:?}"
        );
        assert!(back.lost.is_empty(), "{wrong}: {back:?}");
        kinds.push((back.removed_and_missing, back.replaced_and_served));
    }
    LIMITS.set(None);
    assert!(
        kinds.iter().any(|kind| kind.0 >= 2) && kinds.iter().any(|kind| kind.1 >= 1),
        "premise: the cuts find keys whose INVALIDATE was acknowledged, missed and stored again: {kinds:?}"
    );
    assert!(
        torn.contains(&true),
        "premise: on the medium of a cut a torn block lies ahead of a whole one of the same command: {torn:?}"
    );
}

/// The stream's premises count what the client read: an INVALIDATE that was acknowledged, a PUT behind one, and a block
/// that the medium holds torn.
#[test]
fn an_untouched_key_and_a_first_put_count_as_no_removal_and_a_command_that_landed_whole_as_no_tear()
{
    use crate::net::Outcome as Fetched;
    let first = Known {
        stands: Some(1),
        ..Known::default()
    };
    let removed = Known {
        removed: 1,
        ..Known::default()
    };
    let again = Known {
        stands: Some(2),
        ..removed
    };
    let counts = |keys: [(Known, Option<u64>); 3]| {
        let mut back = ReadBack::default();
        for (n, (key, served)) in (0..).zip(keys) {
            let object = served.map(|version| stream_object(n, version));
            let outcome = match object {
                Some(_) => Fetched::Complete,
                None => Fetched::Missing,
            };
            let object = object.unwrap_or_default();
            back.answers((n, key, AT_REST), (outcome, &object));
        }
        assert!(
            back.removed_but_served.is_empty() && back.older.is_empty(),
            "{back:?}"
        );
        (back.removed_and_missing, back.replaced_and_served)
    };
    let untouched = (Known::default(), None);
    assert_eq!(counts([untouched, untouched, (first, Some(1))]), (0, 0));
    assert_eq!(
        counts([(removed, None), (again, Some(2)), untouched]),
        (1, 1)
    );
    assert!(!torn_ahead_of_a_whole_block(&[true; 16]));
    assert!(!torn_ahead_of_a_whole_block(&[true, true, false]));
    assert!(torn_ahead_of_a_whole_block(&[true, false, true]));
}
