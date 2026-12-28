//! A single-host tenure reuses delta blocks and checkpoint slots after its own checkpoint publications settle.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    DeviceKind, LAB, Plan, Round, Stepping, Volume, configured, created, first_generation,
    fresh_tests, media, nvme_facts, opened, planned_on, shared_table, single, single_reach_served,
    single_reach_serving, volume_record,
};
use crate::failover::records::{Namespace, Reach, Record, ShardRecord, VolumeRecord, delta_blocks};
use crate::host::config::Config;
use crate::host::duties::roll_tests;
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};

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
    let (config, plan, volume) = single_reach(64);
    let region = delta_blocks(&plan.layout());
    let mut versions = BTreeMap::new();
    let mut removed = BTreeSet::new();
    let (mut upload, mut sent) = (None, 0_u64);
    let (mut rounds, mut open) = (0_u64, false);
    let (mut gone, mut acked) = (None::<(u64, u64, u64, u64)>, false);
    let (mut cut, mut named) = (None::<Volume>, (0_u32, 0_u64));
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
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
        if turned && upload.is_none() {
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
        let (n, version) = (sent % KEYS, 1 + sent / KEYS);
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
            }
            Some(other) => panic!("PUT {sent} ended {other:?}"),
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let (bytes, serving) = (config.volume_bytes, (1, Some(LAB)));
    let fresh = (Role::Fresh, &volume);
    let first = single_reach_served(device, &plan, bytes, fresh, serving, script);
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
    let second = single_reach_served(device, &plan, bytes, restart, serving, script);
    Restarted {
        region,
        named,
        sealed,
        wanted,
        read,
        installed,
        rolls,
        exits: (first, second),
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

const STREAM_KEYS: u64 = 16;
/// A view of the fixture is due every 500 rounds, so a view sent this far behind the store's last answer failed.
const SETTLE_ROUNDS: u64 = 1_000;
const AWAY_ROUNDS: u64 = 100_000;
const BEHIND_ROUNDS: u64 = 30_000;
const RESEND_ROUNDS: u64 = 2_000;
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
    let mut stands = [None::<u64>; STREAM_KEYS as usize];
    let mut leaving = [None::<(u64, u64)>; STREAM_KEYS as usize];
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
            let n = ((next + STREAM_KEYS / 2) % STREAM_KEYS) as usize;
            if let Some(version) = stands[n]
                && leaving[n].is_none_or(|(_, sent)| rounds >= sent + RESEND_ROUNDS)
                && client.invalidate(ring_key(n as u64), 0, version).is_ok()
            {
                leaving[n] = Some((version, rounds));
                seen.asked_away.1 += u64::from(away);
            }
            if putting.is_none() {
                putting = Some((next % STREAM_KEYS, 1 + next / STREAM_KEYS));
                next += 1;
                seen.asked_away.0 += u64::from(away);
            }
            fetching = fetching.or_else(|| {
                let from = next + 3;
                (0..STREAM_KEYS)
                    .map(|k| (from + k) % STREAM_KEYS)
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
