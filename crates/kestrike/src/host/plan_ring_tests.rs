//! A single-host tenure reuses delta blocks and checkpoint slots after its own checkpoint publications settle.

use std::sync::atomic::Ordering;

use super::{
    DeviceKind, LAB, Plan, Round, Stepping, Volume, configured, created, first_generation,
    fresh_tests, media, nvme_facts, opened, planned_on, shared_table, single, single_reach_served,
    single_reach_serving, volume_record,
};
use crate::failover::records::{Reach, VolumeRecord, delta_blocks};
use crate::host::config::Config;
use crate::host::duties::roll_tests;
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;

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
    (config, plan, volume): (&Config, &Plan, &Volume),
    role: Role,
    changes: u64,
    stepping: Stepping,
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

/// A pass leads the capacity by the margin's 32 blocks and the block it lets in: at 200 changes a second a pass
/// of the fixture, which lasts under 5 ms, lets in one. The capacity at the open is the region's `J` blocks, and
/// each publication raises it to its cut and `J`, so pass `k` cuts at `k * (J - LEAD)` and the record names
/// capture `k + 1`, behind the open's.
const LEAD: u64 = 32 + 1;
/// The 1,027- and 4,099-block cases use a 128-block margin plus the one block admitted during a pass.
const WIDE_LEAD: u64 = 128 + 1;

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
        (9 * (259 - LEAD), 10),
        "nine passes, more than the four slots, the last inside the eighth region: {left:?}"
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
        (3 * (1_027 - WIDE_LEAD), 4),
        "{left:?}"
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
    assert_eq!((left.cut, left.capture), (4_099 - WIDE_LEAD, 2), "{left:?}");
}

/// A store that answers in 10 ms leaves 100 rounds between a Publish's answer and the step that raises the
/// capacity over its cut. A pass of 20 ms and more lets in at most 8 blocks at 200 changes a second, so each pass
/// leads the capacity by 40 blocks at the most and adds 219 or more: ten passes take the 2,072 blocks.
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

fn kept_through_the_ring(payload: u64, keys: u64, total: u64, work: usize) -> Kept {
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
    let probe = planned_on(&sized(1 << 30), DeviceKind::Nvme).expect("the keys plan");
    let prefix = probe.layout().units;
    let config = sized((prefix + payload) * IO_UNIT as u64);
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
fn an_owner_of_single_reach_that_evicts_through_four_regions_keeps_the_keys_it_published_last() {
    let kept = kept_through_the_ring(32_768, 65_536, 65_536, 4);
    assert_eq!(kept.region, 16_387);
    assert_eq!(
        (kept.published, kept.rolls, &kept.exit),
        (65_536, 0, &Exit::Stopped),
        "{kept:?}"
    );
    assert!(kept.cut > 2 * 16_387 && kept.capture >= 4, "{kept:?}");
    assert!(kept.members >= 32_000, "premise: {kept:?}");
    let refused: u64 = kept.refused.values().sum();
    assert!(
        refused * 1_000 <= kept.published
            && kept
                .refused
                .keys()
                .all(|kind| kind == "Failed(ObjectPressure)"),
        "a pass starts ahead of the capacity by the blocks it lets in, so the log refuses fewer than one PUT \
         in a thousand: {kept:?}"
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
    /// `Unanswered` follows `Replace` with a 250-microsecond flush interval. Device commands remain pending from
    /// the stop round onward. The variant carries the teardown's patience in microseconds.
    Unanswered(u64),
    /// With a 215-millisecond flush interval, the script raises the attempts of the stored shard record on the
    /// first `Published` outcome that brings `sent` above `2 * KEYS`.
    Deposed,
    Evicted,
    Busy,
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
}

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

    use super::{get, put, single_reach_served};
    use crate::host::recover::Role;
    use crate::net::UploadOutcome;

    const KEYS: u64 = 8;
    roll_tests::reset();
    let (config, mut plan, volume) = single_reach(64);
    let mut stepping = LAB;
    if end == End::Resting {
        (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (300_000_000, 150_000_000);
        stepping.pass_run = Some(1);
    }
    let acknowledged = matches!(
        end,
        End::Put(_)
            | End::Replace(_)
            | End::Unanswered(_)
            | End::Deposed
            | End::Evicted
            | End::Busy
    );
    let flush_ns = match end {
        End::Put(flush_ns) | End::Replace(flush_ns) => Some(flush_ns),
        End::Unanswered(_) => Some(250_000),
        End::Deposed | End::Evicted | End::Busy => Some(215_000_000),
        _ => None,
    };
    if let Some(flush_ns) = flush_ns {
        let limits = crate::storage::checkpoint::SuffixLimits {
            flush_ns,
            ..super::SUFFIX_SMALL.limits
        };
        stepping.bounds = Some(super::SuffixBounds {
            limits,
            ..super::SUFFIX_SMALL
        });
    }
    if let End::Unanswered(patience_us) = end {
        super::PATIENCE.set(Some(patience_us));
    }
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
    let script = &mut |round: &mut Round<'_, '_>| {
        if rested {
            after += 1;
            let read = round.storage.with_suffix(|log| (log.head(), log.durable()));
            ends[1] = read.ok().or(ends[1]);
            let held = round.storage.domain_report();
            members = held.map(|domain| domain.members as u64).or(members);
            evicted = round.storage.maintain_totals().evicted;
            if end == End::Busy && after == 1 {
                crate::storage::SUFFIX_BUSY.set(1);
            }
        }
        if cut.is_some() || rested {
            return;
        }
        if end == End::Evicted && round.storage.maintain_totals().evicted > 0 {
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
        let (n, version) = match end {
            End::Put(_) if sent >= 2 * KEYS => (KEYS, 1),
            End::Evicted if sent >= 2 * KEYS => (sent - KEYS, 1),
            _ => (sent % KEYS, 1 + sent / KEYS),
        };
        if removed.contains(&n) {
            sent += 1;
            return;
        }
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
            None => {}
            Some(UploadOutcome::Published) => {
                versions.insert(n, version);
                sent += 1;
                let rests = round.storage.with_suffix(|log| !log.idle());
                if end == End::Resting && sent >= 200 && rests == Ok(true) {
                    rested = true;
                    round.stop.store(true, Ordering::Relaxed);
                }
                if acknowledged && sent > 2 * KEYS && end != End::Evicted {
                    (rested, pending) = (true, rests == Ok(true));
                    let read = round.storage.with_suffix(|log| (log.head(), log.durable()));
                    ends[0] = read.ok();
                    match end {
                        End::Deposed => {
                            crate::failover::takeover::tests::rewrite(&volume.store, |record| {
                                crate::failover::records::ShardRecord {
                                    attempts: record.attempts + 1,
                                    ..record
                                }
                            });
                        }
                        End::Unanswered(_) => {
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
    let (bytes, serving) = (config.volume_bytes, (1, Some(stepping)));
    let fresh = (Role::Fresh, &volume);
    let first = single_reach_served(device, &plan, bytes, fresh, serving, script);
    super::PATIENCE.set(None);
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
    let (mut fetch, mut read, mut installed) = (None, Vec::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        let Some(&(n, _)) = wanted.get(read.len()) else {
            round.stop.store(true, Ordering::Relaxed);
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
        End::Deposed | End::Unanswered(_) => first.clone(),
        _ => single_reach_served(device, &plan, bytes, restart, serving, script),
    };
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
    for flush_ns in [1, 250_000, 70_000_000, 215_000_000] {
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
fn a_stop_beside_a_block_write_that_never_answers_ends_at_its_patience_with_the_owner_kept() {
    let left = restarted(End::Unanswered(40_000));
    assert_eq!(left.exits.0, Exit::Stopped, "{left:?}");
    assert!(left.pending, "premise: {left:?}");
    assert_eq!(
        (left.after, left.kept),
        (402, true),
        "a patience of 40 ms is 400 rounds of 100 microseconds: the teardown's first clock read, 200 rounds of \
         the seal and the read that passes its half, then 199 polls of the drain and the read that passes \
         what is left; the device holds the block's write, so the owner comes back with it: {left:?}"
    );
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
    let left = restarted(End::Evicted);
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
        assert!(left.installed >= 7, "the restart loads warm: {left:?}");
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
        if at >= to_us + 3_000_000 {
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

#[test]
fn an_owner_whose_pressed_pass_takes_ten_seconds_is_acknowledged_3_500_changes_a_second() {
    carries(24_000_000, 3_500, (15, 45));
}

#[test]
fn an_owner_whose_pressed_pass_takes_ten_seconds_is_acknowledged_4_500_changes_a_second() {
    carries(24_000_000, 4_500, (15, 45));
}

#[test]
fn an_owner_whose_pressed_pass_takes_thirty_seconds_is_acknowledged_3_500_changes_a_second() {
    carries(75_000_000, 3_500, (35, 95));
}

#[test]
fn an_owner_whose_pressed_pass_takes_thirty_seconds_is_acknowledged_4_500_changes_a_second() {
    carries(75_000_000, 4_500, (35, 95));
}
