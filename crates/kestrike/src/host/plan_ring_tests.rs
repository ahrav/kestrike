//! A single-host tenure reuses delta blocks and checkpoint slots after its own checkpoint publications settle.

use std::sync::atomic::Ordering;

use super::{
    DeviceKind, LAB, Plan, Role, Round, Stepping, Volume, configured, created, first_generation,
    fresh_tests, media, nvme_facts, opened, planned, planned_on, shared_table, single,
    single_reach_serving, tenure_under, volume_record,
};
use crate::failover::records::{Reach, VolumeRecord, delta_blocks};
use crate::failover::takeover::tests::{d_host, designate};
use crate::host::config::Config;
use crate::host::duties::roll_tests;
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
fn turned_over(
    (config, plan, volume): &(Config, Plan, Volume),
    role: Role,
    (changes, strays_at): (u64, Option<u64>),
) -> Turned {
    roll_tests::reset();
    let (mut taken, mut refused) = (0_u64, None);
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
        rolls: roll_tests::starts(),
        region: delta_blocks(&plan.layout()),
        cut: record.cut,
        capture: record.checkpoint.map_or(0, |named| named.capture),
    }
}

fn a_tenure_of_shared_reach_turns(standby: bool) {
    let _turning = roll_tests::Turning::begin();
    let shared = shared_reach(64, standby);
    let slots = shared.1.layout().slots;
    let left = turned_over(&shared, Role::Fresh, (8 * 259, None));
    assert_eq!(left.region, 259, "premise: 256 blocks and three");
    assert_eq!(
        (left.taken, &left.refused, left.rolls, &left.exit),
        (8 * 259, &None, 0, &Exit::Stopped),
        "{left:?}"
    );
    assert!(
        8 * 259 - left.cut <= 259 && left.capture > slots,
        "the last cut stands within one region of the head, behind more publications than the {slots} slots: \
         {left:?}"
    );
    assert_eq!(shared.2.shard().standby.is_some(), standby);
    let again = turned_over(&shared, Role::Restart, (100, None));
    assert_eq!(
        (again.taken, &again.refused, &again.exit),
        (100, &None, &Exit::Stopped),
        "the restart opens over the turned region and takes changes: {again:?}"
    );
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

#[test]
fn a_stray_in_the_third_region_of_a_tenure_of_shared_reach_ends_its_turns_and_the_tenure_rolls() {
    let _turning = roll_tests::Turning::begin();
    let shared = shared_reach(64, true);
    let left = turned_over(&shared, Role::Fresh, (8 * 259, Some(2 * 259 + 100)));
    assert_eq!(
        (left.rolls, &left.exit),
        (1, &Exit::Rerun(Rerun::Planned)),
        "{left:?}"
    );
    assert!(
        (2 * 259 + 100..=2 * 259 + 101).contains(&left.taken) && left.cut == left.taken,
        "the log takes the change of the stray's own round at the most, and the roll's cut holds each: {left:?}"
    );
    let again = turned_over(&shared, Role::Restart, (100, None));
    assert_eq!(
        (again.taken, &again.refused, &again.exit),
        (100, &None, &Exit::Stopped),
        "{again:?}"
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
