//! These tests read each device kind's on-disk journal after its owner runs the same seeded history.

use std::sync::atomic::Ordering;

use sha2::{Digest, Sha256};

use super::{
    LAB, Reach, Round, Upload, UploadOutcome, Volume, VolumeRecord, configured, created,
    first_generation, fresh_tests, hdd_facts, media, nvme_facts, opened, planned_on, put,
    shared_table, single, single_reach_served, tenure, turning_key, volume_record,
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
    kinds: std::collections::BTreeSet<u8>,
}

fn journal_of(volume: &Volume, layout: &crate::failover::records::Layout) -> Journal {
    const HEADER: usize = 116;
    const PARTS_AT: usize = 10;
    const PART_HEADER: usize = 16;
    let (media, units) = (volume.media.borrow(), journal_units(layout));
    let region = &media[units.start as usize * IO_UNIT..units.end as usize * IO_UNIT];
    let (mut read, mut digest) = (Journal::default(), Sha256::new());
    let written = |page: &&[u8]| page.iter().any(|&byte| byte != 0);
    for page in region.chunks(IO_UNIT).filter(written) {
        read.blocks += 1;
        digest.update(page);
        let payload = &page[HEADER..];
        let mut at = PARTS_AT;
        for _ in 0..payload[8] {
            let word = |from| u16::from_le_bytes([payload[at + from], payload[at + from + 1]]);
            let (kind, len, index) = (payload[at], usize::from(word(2)), word(12));
            if index == 0 {
                read.kinds.insert(kind);
            }
            at += PART_HEADER + len;
        }
    }
    let bytes = digest.finalize();
    read.digest = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    read
}

fn blank_volume(kind: DeviceKind, plan: &super::Plan, bytes: u64) -> Volume {
    if kind == DeviceKind::Ebs {
        return Volume::fresh(plan, bytes);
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
