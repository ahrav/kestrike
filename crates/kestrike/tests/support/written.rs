//! For `Family::AttachmentEra`, `Written::version` identifies the first event's era; for other supported
//! families, it identifies the record format.

use std::num::{NonZeroU16, NonZeroU32, NonZeroU64};

use kestrike::failover::attachments::InstanceId;
use kestrike::failover::evidence::Pair;
use kestrike::failover::identity::{Exhid, Incarnation, Key};
use kestrike::failover::loss::{JudgedTenure, Phase, Receipt, Request};
use kestrike::failover::records::{
    Ancestry, AttachmentEvent, CoveragePage, CreationSource, EventKind, Execution, Host, Layout,
    Lineage, NamedCheckpoint, Namespace, Reach, Record, RecordedPair, ShardRecord, StatedLimits,
    Suffix, TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::report::FellBack;
use kestrike::failover::rollout::Family;
use kestrike::failover::standbys::{Census, Zone};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::device::BlockWrite;
use kestrike::storage::{LoadCause, LoadRefusal};

pub struct Written {
    pub version: u32,
    pub key: &'static str,
    pub value: Vec<u8>,
}

fn stored(key: &'static str, value: Vec<u8>) -> Written {
    let version = u32::from(u16::from_be_bytes([value[4], value[5]]));
    Written {
        version,
        key,
        value,
    }
}

fn wide(record: ShardRecord) -> ShardRecord {
    let session = (3 << 32) | 6;
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session,
            capture: 2,
            units: 5,
        }),
        cut: 100,
        ancestry: Ancestry::new(&[Suffix {
            session,
            start: 100,
            certified: 150,
            end: 1 << 32,
        }])
        .unwrap(),
        ..record
    }
}

pub fn written(family: Family) -> Option<Vec<Written>> {
    let rows = match family {
        Family::ShardRecord => {
            let single = ShardRecord {
                spare: None,
                reach: Reach::Instance,
                binding: Some(TenureBinding {
                    instance: instance(),
                    execution: Execution::new([1, 2, 3, 4, 5, 6, 7, 8]),
                }),
                ..shard_record()
            };
            let narrow = [shard_record(), standby_record(), single];
            let accounted = ShardRecord {
                ancestry: Ancestry::accounting(FellBack {
                    refusal: LoadRefusal::StaleWrite,
                    cause: LoadCause::Saved,
                })
                .unwrap(),
                ..shard_record()
            };
            let records = narrow
                .iter()
                .cloned()
                .chain(narrow.iter().cloned().map(wide))
                .chain([accounted]);
            records
                .map(|record| stored("shard#7", record.encode()))
                .collect()
        }
        Family::VolumeRecord => {
            let bound = VolumeRecord {
                shard: None,
                ..volume_record()
            };
            let plain = VolumeRecord {
                pairs: Vec::new(),
                events: Vec::new(),
                ..bound.clone()
            };
            let mut stating = volume_record();
            stating.pairs[0].limits = Some(StatedLimits {
                slots: NonZeroU64::new(64).unwrap(),
                payload_units: NonZeroU64::new(4096).unwrap(),
                reserve_units: NonZeroU64::new(1).unwrap(),
                chunk_len: NonZeroU32::new(65536).unwrap(),
                encoding: BlockWrite::Sealed,
                largest_units: NonZeroU32::new(17).unwrap(),
                admitted: true,
            });
            [plain, bound, volume_record(), stating]
                .iter()
                .map(|record| stored("volume#vol-0a", record.encode()))
                .collect()
        }
        Family::CoveragePage => vec![stored("page#7#1", page().encode())],
        Family::Census => vec![stored("standbys#3", census_value())],
        Family::Receipt => vec![
            stored("replacement#7", receipt().encode()),
            stored("replacement#7", judged_receipt().encode()),
        ],
        Family::AttachmentEra => [1, 2, 3, u32::MAX]
            .into_iter()
            .map(|era| {
                let mut record = volume_record();
                record.events[0].era = era;
                Written {
                    version: era,
                    key: "volume#vol-0a",
                    value: record.encode(),
                }
            })
            .collect(),
        _ => return None,
    };
    Some(rows)
}

pub fn shard() -> Shard {
    Shard::new(7).unwrap()
}

pub fn volume(name: &str) -> VolumeId {
    VolumeId::new(name).unwrap()
}

pub fn host(number: u64) -> Host {
    Host::new(number).unwrap()
}

pub fn instance() -> InstanceId {
    InstanceId::new("i-0123456789abcdef0").unwrap()
}

pub fn layout() -> Layout {
    Layout {
        units: 64,
        slots: 4,
        slot_units: 3,
        entries: 65,
    }
}

pub fn shard_record() -> ShardRecord {
    ShardRecord {
        shard: shard(),
        generation: ShardGeneration::new(3).unwrap(),
        active: volume("vol-0a"),
        owner: host(11),
        attempts: 4,
        spare: Some((volume("vol-0b"), host(12))),
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(2).unwrap(),
        page_cap: NonZeroU32::new(4096).unwrap(),
        namespace: Namespace::new([7; 16]).unwrap(),
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

pub fn standby_record() -> ShardRecord {
    let session = |epoch: u64| (3 << 32) | epoch;
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: session(6),
            capture: 2,
            units: 5,
        }),
        cut: 100,
        ancestry: Ancestry::new(&[
            Suffix {
                session: session(6),
                start: 100,
                certified: 150,
                end: 200,
            },
            Suffix {
                session: session(8),
                start: 200,
                certified: 250,
                end: 300,
            },
        ])
        .unwrap(),
        standby: Some(host(13)),
        ..shard_record()
    }
}

pub fn volume_record() -> VolumeRecord {
    let event = |seq, kind, number, instance| AttachmentEvent {
        seq,
        kind,
        host: host(number),
        era: 2,
        instance,
    };
    VolumeRecord {
        volume: volume("vol-0a"),
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 3,
        forced: false,
        fence: 0,
        pairs: vec![
            RecordedPair {
                host: host(11),
                pair: Pair {
                    exhid: Exhid::new([0xab; 16]).unwrap(),
                    key: Key::attachment(Incarnation::new(2).unwrap()),
                },
                attach: 1,
                limits: None,
            },
            RecordedPair {
                host: host(12),
                pair: Pair {
                    exhid: Exhid::new([0xcd; 16]).unwrap(),
                    key: Key::attachment(Incarnation::new(3).unwrap()),
                },
                attach: 2,
                limits: None,
            },
        ],
        events: vec![
            event(1, EventKind::Attach, 11, Some(instance())),
            event(2, EventKind::Ended, 12, InstanceId::new("i-0a1b2c3d")),
        ],
        shard: Some(shard()),
    }
}

pub fn receipt() -> Receipt {
    Receipt {
        request: Request {
            namespace: Namespace::new([7; 16]).unwrap(),
            shard: shard(),
            generation: ShardGeneration::new(4).unwrap(),
        },
        layout: layout(),
        attempt: 2,
        phase: Phase::Created(volume("vol-0c")),
        held: true,
        released: false,
        fence: None,
        judged: None,
        cause: kestrike::failover::loss::Cause::Loss,
    }
}

pub fn judged_receipt() -> Receipt {
    Receipt {
        judged: Some(JudgedTenure {
            owner: host(11),
            attempts: 4,
            committed: true,
        }),
        ..receipt()
    }
}

pub fn page() -> CoveragePage {
    CoveragePage {
        fence: 9,
        saturated: false,
        entries: (0..40).collect(),
        ..CoveragePage::default()
    }
}

pub fn census_value() -> Vec<u8> {
    let (version, zone, count) = (1u16, 3u16, 2u16);
    let mut value = b"STBY".to_vec();
    for half in [version, zone, count] {
        value.extend(half.to_be_bytes());
    }
    for (shard, generation, owner, attempts, host) in
        [(7u32, 3u32, 11u64, 4u32, 12u64), (9, 5, 21, 2, 22)]
    {
        value.extend(shard.to_be_bytes());
        value.extend(generation.to_be_bytes());
        value.extend(owner.to_be_bytes());
        value.extend(attempts.to_be_bytes());
        value.extend(host.to_be_bytes());
    }
    let census = Census::decode(&value).unwrap();
    assert_eq!(census.zone(), Zone(3));
    assert_eq!(census.len(), 2);
    value
}
