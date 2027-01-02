//! These tests read each device kind's on-disk journal after its owner runs the same seeded history.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use sha2::{Digest, Sha256};

use super::{
    Fetched, LAB, Reach, Round, Upload, UploadOutcome, Volume, VolumeRecord, configured, created,
    first_generation, fresh_tests, get, hdd_facts, media, nvme_facts, opened, planned_on, put,
    rotating, shared_table, single, single_reach_served, tenure, turning_key, volume_record,
};
use crate::bind::DeviceKind;
use crate::failover::rollout::{Family, FormatSet};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::journal_units;
use crate::net::owner_tests::OWNER;
use crate::storage::IO_UNIT;
use crate::storage::seeded::SplitMix64;

const KEYS: u64 = 48;
const HELD: u64 = 24;
const STEPS: usize = 400;
const EBS_GROUND: (usize, &str) = (
    101,
    "13ca77e58c28477c7f91bd1002d64456bb47c00502f1faa50d3cbb3f71982f1d",
);
const HDD_GROUND: (usize, &str) = (
    19,
    "11ec7cb6ae8b9e5ccfd67c4f7edea93169c4a80ce7d948e9a0243191de20f167",
);

#[derive(Debug, Clone, Copy)]
enum Step {
    Put { key: u32, len: usize },
    Invalidate { key: u32 },
}

fn drawn() -> Vec<Step> {
    let mut rng = SplitMix64::new(0x695);
    let mut step = |_| {
        let key = rng.below(KEYS) as u32;
        let len = [1_000, 4_096, 5_000, 12_000][rng.below(4) as usize];
        match rng.below(5) {
            0 => Step::Invalidate { key },
            _ => Step::Put { key, len },
        }
    };
    (0..STEPS).map(&mut step).collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Journal {
    blocks: usize,
    digest: String,
    kinds: BTreeSet<u8>,
}

/// The first part of each record that opens in `page`: its kind, the record's count of parts and the part's body.
fn parts(page: &[u8]) -> Vec<(u8, u16, &[u8])> {
    const FIRST_SECTOR: usize = 512;
    const HEADER: usize = 116;
    const PART_HEADER: usize = 16;
    let payload = &page[HEADER..];
    let (mut parts, mut at) = (Vec::new(), 10);
    for _ in 0..payload[8] {
        let word = |from| u16::from_le_bytes([payload[at + from], payload[at + from + 1]]);
        let (kind, len) = (payload[at], usize::from(word(2)));
        let (index, count) = (word(12), word(14));
        let body = at + PART_HEADER;
        at = body + len;
        if index == 0 {
            parts.push((kind, count, &payload[body..at]));
        }
    }
    let sealed = &page[16..24] == b"IMGCKDS1";
    assert!(
        !sealed || HEADER + at <= FIRST_SECTOR,
        "premise: a sealed block's records lie ahead of its second sector"
    );
    parts
}

fn journal_of(volume: &Volume, layout: &crate::failover::records::Layout) -> Journal {
    let (media, units) = (volume.media.borrow(), journal_units(layout));
    let region = &media[units.start as usize * IO_UNIT..units.end as usize * IO_UNIT];
    let (mut read, mut digest) = (Journal::default(), Sha256::new());
    let written = |page: &&[u8]| page.iter().any(|&byte| byte != 0);
    for page in region.chunks(IO_UNIT).filter(written) {
        read.blocks += 1;
        digest.update(page);
        read.kinds
            .extend(parts(page).into_iter().map(|(kind, ..)| kind));
    }
    let bytes = digest.finalize();
    read.digest = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    read
}

fn blank_volume(kind: DeviceKind, plan: &super::Plan, bytes: u64) -> Volume {
    match kind {
        DeviceKind::Ebs => return Volume::fresh(plan, bytes),
        DeviceKind::Hdd => return rotating(plan, bytes),
        DeviceKind::Nvme => {}
    }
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

fn written(kind: DeviceKind, history: &[Step]) -> Journal {
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 28,
        keys_max: HELD,
        ..configured()
    };
    let plan = planned_on(&config, kind).expect("the configuration plans");
    let bytes = config.volume_bytes;
    let volume = blank_volume(kind, &plan, bytes);
    let (mut done, mut asked) = (0, false);
    let mut upload: Upload = None;
    let script = &mut |round: &mut Round<'_, '_>| {
        let log = round.storage.with_suffix(|log| log.is_open());
        if !opened(&volume) || log != Ok(true) {
            return;
        }
        let Some(&step) = history.get(done) else {
            let pending = round.storage.with_suffix(|log| log.pending_records());
            round.stop.store(pending == Ok(0), Ordering::Relaxed);
            return;
        };
        let client = &mut round.clients[0];
        let ended = match step {
            Step::Put { key, len } => {
                let object = vec![key as u8 | 1; len];
                let named = (turning_key(key), done as u64 + 1);
                let end = put(client, &mut upload, named, &object, round.now).0;
                assert!(
                    end.is_none_or(|end| end == UploadOutcome::Published),
                    "{kind}: step {done}: {end:?}"
                );
                end.is_some()
            }
            Step::Invalidate { key } => {
                let through = done as u64;
                asked = asked || client.invalidate(turning_key(key), 0, through).is_ok();
                client.take_invalidated().is_some()
            }
        };
        if ended {
            (done, asked) = (done + 1, false);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let exit = match kind {
        DeviceKind::Ebs => tenure(&plan, bytes, fresh, (1, true), script).0,
        DeviceKind::Nvme | DeviceKind::Hdd => {
            let facts = match kind {
                DeviceKind::Hdd => hdd_facts(bytes),
                _ => nvme_facts(bytes),
            };
            single_reach_served((kind, facts), &plan, bytes, fresh, (1, Some(LAB)), script)
        }
    };
    assert_eq!((exit, done), (Exit::Stopped, history.len()), "{kind}");
    journal_of(&volume, &plan.layout())
}

#[test]
fn one_history_leaves_the_long_removals_on_ebs_and_hdd_and_the_short_ones_on_nvme_alone() {
    let history = drawn();
    let kinds = [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme];
    let journals = kinds.map(|kind| written(kind, &history));
    let [ebs, hdd, nvme] = &journals;
    let ground = |blocks, digest: &str| Journal {
        blocks,
        digest: digest.to_owned(),
        kinds: [1, 2, 3].into(),
    };
    assert_eq!(*ebs, ground(EBS_GROUND.0, EBS_GROUND.1), "ebs");
    assert_eq!(*hdd, ground(HDD_GROUND.0, HDD_GROUND.1), "hdd");
    assert_eq!(nvme.kinds, [1, 7, 8].into(), "{nvme:?}");
    let mut read = journals.iter().flat_map(|read| &read.kinds);
    assert_eq!(
        read.any(|kind| [7, 8].contains(kind)),
        FormatSet::current().versions(Family::SuffixRun).writes.1 == 7,
        "the format table declares the short form where an owner of some kind writes it"
    );
}

fn object_of(at: usize, len: usize) -> Vec<u8> {
    let mut object = vec![0x5A; len];
    object[..8].copy_from_slice(&(at as u64 + 1).to_le_bytes());
    object
}

fn lived(
    plan: &super::Plan,
    (role, volume, bytes): (Role, &Volume, u64),
    (from, history): (usize, &[Step]),
) -> (u64, Vec<(Fetched, Vec<u8>)>) {
    let (mut at, mut asked, mut installed) = (from, false, 0);
    let (mut upload, mut fetch): (Upload, _) = (None, None);
    let mut read = Vec::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        let log = round.storage.with_suffix(|log| log.is_open());
        if !opened(volume) || log != Ok(true) {
            return;
        }
        let client = &mut round.clients[0];
        if let Some(&step) = history.get(at - from) {
            let ended = match step {
                Step::Put { key, len } => {
                    let named = (turning_key(key), at as u64 + 1);
                    let end = put(client, &mut upload, named, &object_of(at, len), round.now).0;
                    let stored = end.is_none_or(|end| end == UploadOutcome::Published);
                    assert!(stored, "step {at}: {end:?}");
                    end.is_some()
                }
                Step::Invalidate { key } => {
                    let through = at as u64;
                    asked = asked || client.invalidate(turning_key(key), 0, through).is_ok();
                    client.take_invalidated().is_some()
                }
            };
            if ended {
                (at, asked) = (at + 1, false);
            }
            return;
        }
        if read.len() < KEYS as usize {
            let key = turning_key(read.len() as u32);
            read.extend(get(client, &mut fetch, key, round.now));
            return;
        }
        let pending = round.storage.with_suffix(|log| log.pending_records());
        round.stop.store(pending == Ok(0), Ordering::Relaxed);
    };
    let device = (DeviceKind::Nvme, nvme_facts(bytes));
    let exit = single_reach_served(device, plan, bytes, (role, volume), (1, Some(LAB)), script);
    assert_eq!((exit, at), (Exit::Stopped, from + history.len()));
    (installed, read)
}

#[derive(Debug, Default)]
struct Replayed {
    own: usize,
    earlier: usize,
    /// The keys that an insert stores again behind a short removal of the running session that names them.
    again: BTreeSet<[u8; 32]>,
}

fn word(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap())
}

fn lsn(page: &[u8]) -> u64 {
    word(&page[48..56])
}

fn session(page: &[u8]) -> u64 {
    word(&page[56..64])
}

/// The blocks that a start reads and the ones below its cut, in the order of their LSNs: those whose session and LSN
/// lie in a suffix of the shard record, inside its region and below its certified end where a later session follows.
fn blocks(volume: &Volume, layout: &crate::failover::records::Layout) -> Vec<Vec<u8>> {
    let (media, units) = (volume.media.borrow(), journal_units(layout));
    let region = &media[units.start as usize * IO_UNIT..units.end as usize * IO_UNIT];
    let shard = volume.shard();
    let suffixes = shard.ancestry.as_slice();
    let read = |page: &[u8]| {
        suffixes.iter().enumerate().any(|(at, suffix)| {
            let closed = suffixes[at + 1..]
                .iter()
                .any(|later| later.session != suffix.session);
            let end = if closed { suffix.certified } else { suffix.end };
            let end = end.min(suffix.start + crate::failover::records::delta_blocks(layout));
            suffix.session == session(page) && (suffix.start..end).contains(&lsn(page))
        })
    };
    let written = |page: &&[u8]| page.iter().any(|&byte| byte != 0);
    let pages = region.chunks(IO_UNIT).filter(written);
    let mut pages: Vec<_> = pages
        .filter(|page| read(page))
        .map(<[u8]>::to_vec)
        .collect();
    pages.sort_by_key(|page| lsn(page));
    pages
}

/// The short removals that a start reads: those of a block of [`blocks`] from the cut on. A removal names its
/// key by the insert of its own allocation and session, which can stand below the cut. A key is stored again where an
/// insert of it follows a removal that names an object of the removal's own session.
fn short_removals_above_the_cut(
    volume: &Volume,
    layout: &crate::failover::records::Layout,
) -> Replayed {
    let (mut found, mut keys) = (Replayed::default(), BTreeMap::new());
    let (mut gone, cut) = (BTreeSet::new(), volume.shard().cut);
    for page in &blocks(volume, layout) {
        for (kind, count, body) in parts(page) {
            assert_eq!(count, 1, "premise: each record stands whole in one block");
            let new = match kind {
                7 | 8 => {
                    let earlier = body[8] & 0x80 != 0;
                    let of = match earlier {
                        true => word(&body[9..17]),
                        false => session(page),
                    };
                    if lsn(page) >= cut {
                        found.own += usize::from(!earlier);
                        found.earlier += usize::from(earlier);
                        let named = keys.get(&(word(&body[..8]), of)).filter(|_| !earlier);
                        gone.extend(named.copied());
                    }
                    &body[if earlier { 17 } else { 9 }..]
                }
                _ => body,
            };
            if !new.is_empty() {
                let key: [u8; 32] = new[..32].try_into().unwrap();
                if gone.contains(&key) {
                    found.again.insert(key);
                }
                keys.insert((word(&new[32..40]), word(&new[40..48])), key);
            }
        }
    }
    found
}

#[test]
fn a_start_over_short_removals_misses_each_removed_key_and_serves_a_key_stored_again_behind_one() {
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 28,
        keys_max: HELD,
        ..configured()
    };
    let (plan, bytes) = (planned_on(&config, DeviceKind::Nvme), config.volume_bytes);
    let plan = plan.expect("the configuration plans");
    let volume = blank_volume(DeviceKind::Nvme, &plan, bytes);
    let history = drawn();
    let (first, second) = history[..STEPS / 2 + 24].split_at(STEPS / 2);
    let mut lasts = vec![(None, false); KEYS as usize];
    let mut left = Vec::new();
    for (tenure, (from, steps)) in [
        (0, first),
        (STEPS / 2, &[][..]),
        (STEPS / 2, second),
        (STEPS / 2 + 24, &[][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let role = if tenure == 0 {
            Role::Fresh
        } else {
            Role::Restart
        };
        let shown = short_removals_above_the_cut(&volume, &plan.layout());
        let (installed, read) = lived(&plan, (role, &volume, bytes), (from, steps));
        for (at, step) in (from..).zip(steps) {
            match *step {
                Step::Put { key, len } => lasts[key as usize].0 = Some(object_of(at, len)),
                Step::Invalidate { key } => lasts[key as usize] = (None, true),
            }
        }
        let (mut removed, mut again, mut evicted) = (0, 0, 0);
        for (key, ((stored, gone), (outcome, body))) in lasts.iter().zip(&read).enumerate() {
            match (stored, outcome) {
                (None, _) => {
                    assert_eq!(*outcome, Fetched::Missing, "tenure {tenure}: key {key}");
                    removed += usize::from(*gone);
                }
                (Some(_), Fetched::Missing) => evicted += 1,
                (Some(object), _) => {
                    assert_eq!(*outcome, Fetched::Complete, "tenure {tenure}: key {key}");
                    assert!(
                        body == object,
                        "tenure {tenure}: key {key}: its last upload"
                    );
                    again += usize::from(*gone);
                }
            }
        }
        assert!(
            removed > 0 && again > 0 && evicted > 0,
            "premise: tenure {tenure}: {removed} removed, {again} stored again, {evicted} evicted"
        );
        assert!(tenure == 0 || installed > 0, "tenure {tenure} started warm");
        if steps.is_empty() {
            let served = (lasts.iter().zip(&read).enumerate())
                .filter(|(key, ((stored, _), (outcome, _)))| {
                    stored.is_some()
                        && *outcome == Fetched::Complete
                        && shown.again.contains(&turning_key(*key as u32))
                })
                .count();
            assert!(
                shown.own > 0 && served > 0,
                "premise: tenure {tenure} reads short removals, and serves a key stored again behind one: {shown:?}"
            );
            assert_eq!(
                read, left,
                "tenure {tenure}: each key answers as it did ahead of the stop"
            );
        }
        if tenure == 3 {
            assert!(
                shown.earlier > 0,
                "premise: some name an earlier session: {shown:?}"
            );
        }
        left = read;
    }
}

/// The records of `page`: each one's kind, and the allocation and session that it names first, the removed entry's where
/// it removes one.
fn named(page: &[u8]) -> Vec<(u8, u64, u64)> {
    let of = |(kind, _, body): (u8, u16, &[u8])| match kind {
        1..=3 => (kind, word(&body[32..40]), word(&body[40..48])),
        7 | 8 if body[8] & 0x80 == 0 => (kind, word(&body[..8]), session(page)),
        _ => panic!("premise: no record of kind {kind} that names an earlier session"),
    };
    parts(page).into_iter().map(of).collect()
}

/// The keys that an owner stores ahead of the checkpoint, of which an INVALIDATE takes the first out behind it.
const STORED: u32 = 8;

/// Sends the PUT of `key` at `version`, or asks for its end, and returns whether it was published.
fn stores(round: &mut Round<'_, '_>, upload: &mut Upload, (key, version): (u32, u64)) -> bool {
    let (object, named) = (object_of(key as usize, 1_000), (turning_key(key), version));
    let end = put(&mut round.clients[0], upload, named, &object, round.now).0;
    let stored = end.is_none_or(|end| end == UploadOutcome::Published);
    assert!(stored, "key {key}: {end:?}");
    end.is_some()
}

/// A tenure under the plan of `nvme` stores [`STORED`] keys, and the last of them again, a block each, until a pass is due
/// that publishes a checkpoint of them all. Behind its cut the journal ends in two records: the removal of key 0, and the
/// insert of a key that takes the slot key 0 left. The slot's count is set back by `back` ahead of that claim, so with a
/// `back` of 1 both objects hold one allocation and one session. Returns the key that came, and each key that the owner
/// served ahead of its stop and the start behind it misses.
fn missed_by_a_start(short: bool, back: u32) -> (u32, Vec<u32>) {
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 28,
        keys_max: HELD,
        ..configured()
    };
    let mut plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    plan.configured.volume.short_removals = short;
    let storage = plan.configured.validate();
    plan.storage = storage.expect("the plan's storage in either form");
    plan.capture.time_ceiling_ns /= 100;
    let (bytes, layout) = (config.volume_bytes, plan.layout());
    let volume = blank_volume(DeviceKind::Nvme, &plan, bytes);
    let deferred = crate::failover::records::delta_blocks(&layout) / u64::from(layout.slots);
    let (mut upload, mut fetch): (Upload, _) = (None, None);
    let (mut stored, mut version, mut first) = (0, 1, None);
    let (mut asked, mut gone) = (false, false);
    let (mut comes, mut placed, mut read) = (None, false, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let log = round.storage.with_suffix(|log| {
            log.is_open()
                .then(|| (log.head(), log.pending_records() == 0))
        });
        let Some((head, durable)) = log.ok().flatten().filter(|_| opened(&volume)) else {
            return;
        };
        if stored < STORED {
            stored += u32::from(stores(round, &mut upload, (stored, 1)));
            return;
        }
        if first.is_none() && durable {
            first = Some((head, named(&blocks(&volume, &layout)[0])[0]));
        }
        let Some((filled, (_, allocation, _))) = first else {
            return;
        };
        if volume.shard().cut < filled {
            if upload.is_some() || (durable && head - volume.shard().cut <= deferred) {
                let again = (STORED - 1, version + 1);
                version += u64::from(stores(round, &mut upload, again));
            }
            return;
        }
        if !gone {
            let client = &mut round.clients[0];
            asked = asked || client.invalidate(turning_key(0), 0, 1).is_ok();
            gone = client.take_invalidated().is_some();
            return;
        }
        let slot = (allocation >> 32) as usize;
        let takes = |&key: &u32| {
            let key = turning_key(key);
            round.storage.sets_back_the_claim(slot, &key, back)
        };
        comes = comes.or_else(|| (STORED..KEYS as u32).find(takes));
        match comes {
            Some(key) if !placed => placed = stores(round, &mut upload, (key, 1)),
            Some(_) if read.len() < KEYS as usize => {
                let key = turning_key(read.len() as u32);
                read.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
            }
            _ => round.stop.store(placed && durable, Ordering::Relaxed),
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(bytes));
    let fresh = (Role::Fresh, &volume);
    let exit = single_reach_served(device, &plan, bytes, fresh, (1, Some(LAB)), script);
    assert_eq!(exit, Exit::Stopped);
    let (came, (_, (_, allocation, session))) = comes.zip(first).expect("a key came");
    let cut = volume.shard().cut;
    let pages = blocks(&volume, &layout);
    let above = pages.iter().filter(|page| lsn(page) >= cut);
    let mut above: Vec<_> = above.flat_map(|page| named(page)).collect();
    let ends = above.split_off(above.len().saturating_sub(2));
    let removal = if short { 7 } else { 2 };
    assert_eq!(
        ends,
        [
            (removal, allocation, session),
            (1, allocation + 1 - u64::from(back), session)
        ],
        "premise: short {short}, back {back}: the journal ends in the removal of key 0 and the insert of key {came}"
    );
    assert!(
        !above.contains(&(1, allocation, session)),
        "premise: the insert of key 0 stands below the cut {cut}"
    );
    let (_, behind) = lived(&plan, (Role::Restart, &volume, bytes), (0, &[]));
    let mut missed = Vec::new();
    for (key, (ahead, behind)) in (0..).zip(read.iter().zip(&behind)) {
        if behind.0 == Fetched::Missing && ahead.0 == Fetched::Complete {
            missed.push(key);
            continue;
        }
        assert_eq!(behind, ahead, "short {short}, back {back}: key {key}");
    }
    assert_eq!(read[came as usize].0, Fetched::Complete, "premise");
    (came, missed)
}

/// What one pair for one entry is worth to the short form. A short removal names a pair and no key, so where the slot's
/// count is issued twice in a session, the removal of the first object names the second one too. The first stands in the
/// checkpoint, so no insert of the log takes the removal up: the replay keeps the pair and leaves out the insert that
/// carries it. The long form states the key and the version beside the pair, and they are not the second object's.
#[test]
fn a_second_object_under_one_count_and_session_is_lost_to_a_start_over_short_removals_and_kept_by_one_over_long_ones()
 {
    let runs = [(true, 1), (false, 1), (true, 0)];
    let ended = runs.map(|(short, back)| missed_by_a_start(short, back));
    let key = ended[0].0;
    assert_eq!(
        ended,
        [(key, vec![key]), (key, vec![]), (key, vec![])],
        "the key that came and the keys that the start misses, in the short form with one count twice, in the long form \
         with one count twice, and in the short form with each count once. Key {key} came under the allocation and \
         session of key 0, which the journal removes ahead of it"
    );
}
