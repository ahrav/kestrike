//! A single-host tenure reuses delta blocks and checkpoint slots after its own checkpoint publications settle.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    DeviceKind, LAB, LostPublish, Plan, Round, Stepping, Volume, configured, created,
    first_generation, fresh_tests, media, nvme_facts, opened, planned_on, shared_table, single,
    single_reach_serving, volume_record,
};
use crate::failover::records::{Reach, Record, ShardRecord, VolumeRecord, delta_blocks};
use crate::host::config::Config;
use crate::host::duties::roll_tests;
use crate::host::lane::Lane;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::MemLog;
use crate::storage::store::{Client as StoreClient, Key};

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
    rolls: u32,
    region: u64,
    cut: u64,
    capture: u32,
}

fn turned(keys: u64, changes: u64) -> Turned {
    turned_under(keys, changes, LAB)
}

fn turned_under(keys: u64, changes: u64, stepping: Stepping) -> Turned {
    roll_tests::reset();
    let (config, plan, volume) = single_reach(keys);
    let (mut taken, mut refused) = (0_u64, None);
    let (mut rounds, mut open) = (0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !rounds.is_multiple_of(50) {
            return;
        }
        open = open || opened(&volume);
        if !open {
            return;
        }
        match round.storage.probe_append(round.now * 1_000) {
            Some(Ok(_)) => taken += 1,
            verdict => refused = refused.or(Some(verdict)),
        }
        if taken == changes || refused.is_some() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let serving = (1, Some(stepping));
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let held = (config.volume_bytes, &volume);
    let exit = single_reach_serving(device, &plan, held, serving, script);
    let record = volume.shard();
    Turned {
        exit,
        taken,
        refused,
        rolls: roll_tests::starts(),
        region: delta_blocks(&plan.layout()),
        cut: record.cut,
        capture: record.checkpoint.map_or(0, |named| named.capture),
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
    removed_and_missing: u64,
    removed_but_served: Vec<(u64, u64)>,
    replaced_and_served: u64,
    /// Each `(key, version)` records a served version that differs from the key's last PUT version.
    older: Vec<(u64, u64)>,
    /// `lost` holds each missed key whose last PUT ended `Published` [`AT_REST`] rounds or more ahead of the cut.
    lost: Vec<u64>,
    other: Vec<String>,
    stalled: bool,
    landed_over: Option<bool>,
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
    let (config, plan, volume) = stream_volume();
    let region = delta_blocks(&plan.layout());
    let journal = plan.layout().units - region..plan.layout().units;
    let drawn = drawn(region);
    let mut known = vec![Known::default(); STREAM_KEYS as usize];
    let (mut rounds, mut visits, mut upload) = (0_u64, 0_u64, None);
    let mut removing = None::<(u64, u64, u64)>;
    let (mut cut, mut head_at_cut, mut lead) = (None::<Volume>, 0_u64, 0_u64);
    let (mut moved, mut stalled) = ((0_u64, 0_u64), false);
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
            round.control.cut(7);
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
    let (bytes, serving) = (config.volume_bytes, (1, Some(LAB)));
    FLOORLESS.set(planted.capacity);
    let fresh = (Role::Fresh, &volume);
    single_reach_served(device(), &plan, bytes, fresh, serving, script);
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
        let key = known[next as usize];
        let version = (bytes.get(8..16)).map(|field| u64::from_le_bytes(field.try_into().unwrap()));
        match (outcome, version) {
            (Fetched::Complete, Some(version)) if bytes == stream_object(next, version) => {
                if key.stands.is_none() && key.open.is_none() {
                    back.removed_but_served.push((next, version));
                } else if Some(version) != key.stands && Some(version) != key.open {
                    back.older.push((next, version));
                } else {
                    back.replaced_and_served += 1;
                }
            }
            (Fetched::Missing, _) if key.stands.is_none() => back.removed_and_missing += 1,
            (Fetched::Missing, _) if key.leaving || key.settled + AT_REST > rounds => {}
            (Fetched::Missing, _) => back.lost.push(next),
            (other, _) => {
                (back.other).push(format!("key {next}: {other:?}, {} bytes", bytes.len()))
            }
        }
        next += 1;
    };
    let restart = (Role::Restart, &cut);
    let exit = single_reach_served(device(), &plan, bytes, restart, serving, script);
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
        back.removed_and_missing >= 4 && back.replaced_and_served >= 4,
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
