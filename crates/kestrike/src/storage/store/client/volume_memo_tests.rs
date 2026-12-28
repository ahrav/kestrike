//! VOLUME-MEMO: [`Client::read_volume`] returns what [`Client::read`] returns for the same stored bytes, decodes
//! a record's bytes once while they stand, and decodes again whenever they differ from the bytes it kept.
//!
//! Each case stores bytes under the volume key outside every client, so a record may follow any other record.

use super::volume_memo::VolumeMemo;
use crate::failover::evidence::Pair;
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key as PairKey};
use crate::failover::records::{
    AttachmentEvent, CodecError, CreationSource, ERA, EventKind, Layout, Lineage, MAX_EVENTS,
    Modification, Record, RecordedPair, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::sim::{host, instance, layout};
use crate::net::ownership::Shard;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Key, Outcome, Read, Store, StoreError, Version, WatermarkLog, Write, volume_decodes,
};
use crate::storage::store_tests::{OWNER, SPARE, client, record, seeded};

pub(super) fn key() -> Key {
    Key::Volume(record().active)
}

/// Stores `bytes` under the volume key, over whatever the store holds there, and returns the version they took.
pub(super) fn put(store: &Shared, bytes: Vec<u8>) -> Version {
    let held = store.0.borrow().current(&key()).map(|item| item.version);
    let write = match held {
        None => Write::Create(bytes),
        Some(expect) => Write::Exact {
            expect,
            value: bytes,
        },
    };
    match store.0.borrow_mut().write(&key(), &write) {
        Outcome::Committed(version) => version,
        other => panic!("{other:?}"),
    }
}

fn event(seq: u32, kind: EventKind, on: u64, era: u32) -> AttachmentEvent {
    AttachmentEvent {
        seq,
        kind,
        host: host(on),
        era,
        instance: None,
    }
}

/// A record that names its shard and holds the owner's attach, unbound, at era `era`.
pub(super) fn volume(era: u32) -> VolumeRecord {
    VolumeRecord {
        volume: record().active,
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![event(0, EventKind::Attach, OWNER, era)],
        shard: Some(record().shard),
    }
}

/// [`volume`] with `events` events in place of its one: attaches and detaches of the owner in turn.
fn volume_of(events: u32) -> VolumeRecord {
    let kinds = [EventKind::Detach, EventKind::Attach];
    VolumeRecord {
        next: events,
        events: (0..events)
            .map(|seq| event(seq, kinds[usize::from(seq % 2 == 0)], OWNER, ERA))
            .collect(),
        ..volume(ERA)
    }
}

/// The count of decodes `read` made of a volume record's bytes, with what it returned.
fn counted<R>(read: impl FnOnce() -> R) -> (u64, R) {
    let before = volume_decodes();
    let returned = read();
    (volume_decodes() - before, returned)
}

/// A read of the volume record through a client: [`Client::read_volume`], or a variant a control runs in its place.
type Reader = fn(&mut Client<Shared, MemLog>, VolumeId) -> Result<Read<VolumeRecord>, StoreError>;

impl<S: Store, L: WatermarkLog> Client<S, L> {
    /// A broken variant of [`Client::read_volume`] for the negative control of the memo's comparison: stored bytes
    /// of the kept bytes' length return the kept value, whatever they hold.
    fn read_volume_by_length(
        &mut self,
        volume: VolumeId,
    ) -> Result<Read<VolumeRecord>, StoreError> {
        let mut memo = std::mem::take(&mut self.volumes);
        let decode = |bytes: Vec<u8>| match memo.kept() {
            Some((kept, value)) if kept.len() == bytes.len() => Ok(value.clone()),
            _ => memo.decoded(bytes),
        };
        let none = &mut super::Resends::none();
        let read = self.fetch(Key::Volume(volume), decode, none);
        self.volumes = memo;
        self.settle_one(read)
    }
}

/// Over unchanged bytes, changed bytes of the same length, bytes the decode refuses and the first bytes again,
/// `read_volume` returns the result, value and version of a plain read by a second client.
fn follows_a_plain_read(read_volume: Reader) {
    let store = seeded();
    put(&store, volume(ERA).encode());
    let (mut memoized, mut plain) = (client(&store), client(&store));
    for round in 0..3 {
        let read = read_volume(&mut memoized, record().active).unwrap();
        assert_eq!(read.value(), &volume(ERA), "unchanged bytes, round {round}");
        assert_eq!(
            read,
            plain.read::<VolumeRecord>(key()).unwrap(),
            "round {round}"
        );
    }
    assert_eq!(volume(ERA).encode().len(), volume(ERA + 1).encode().len());
    let second = put(&store, volume(ERA + 1).encode());
    let read = read_volume(&mut memoized, record().active).unwrap();
    assert_eq!(
        read.value(),
        &volume(ERA + 1),
        "changed bytes of the kept length are decoded again"
    );
    assert_eq!(read, plain.read::<VolumeRecord>(key()).unwrap());
    assert_eq!(read.version(), second);
    let mut torn = volume(ERA + 1).encode();
    torn.pop();
    put(&store, torn);
    let refused = read_volume(&mut memoized, record().active);
    assert_eq!(
        refused,
        Err(StoreError::Codec(CodecError::Length)),
        "a prefix of the kept bytes is decoded and refused"
    );
    assert_eq!(refused, plain.read::<VolumeRecord>(key()));
    let fourth = put(&store, volume(ERA + 1).encode());
    let read = read_volume(&mut memoized, record().active).unwrap();
    assert_eq!(
        (read.value(), read.version()),
        (&volume(ERA + 1), fourth),
        "the kept value serves equal bytes after a refusal, under the read's own version"
    );
    assert_eq!(read, plain.read::<VolumeRecord>(key()).unwrap());
}

/// SAME-AS-DECODE at the client: a memoized read returns what a plain read returns.
#[test]
fn a_memoized_read_returns_what_a_plain_read_returns_for_unchanged_changed_and_undecodable_bytes() {
    follows_a_plain_read(Client::read_volume);
}

/// Negative control for the memo's comparison: a memo that compares the bytes' lengths returns the kept record for
/// changed bytes of that length.
#[test]
#[should_panic(expected = "changed bytes of the kept length are decoded again")]
fn negative_control_a_memo_that_compares_lengths_returns_the_kept_record_for_changed_bytes() {
    follows_a_plain_read(Client::read_volume_by_length);
}

/// A memoized read follows a record through longer, shorter and equal encodings: each read returns the stored
/// record at its version, on the read that finds it changed and on the reads that find it standing.
#[test]
fn a_memoized_read_follows_a_record_that_grows_shrinks_and_stands() {
    let store = seeded();
    let (mut memoized, mut plain) = (client(&store), client(&store));
    for events in [1, 5, 16, 3, 3, 1, 9] {
        let version = put(&store, volume_of(events).encode());
        for round in 0..3 {
            let read = memoized.read_volume(record().active).unwrap();
            assert_eq!(
                read,
                plain.read::<VolumeRecord>(key()).unwrap(),
                "{events} events, round {round}"
            );
            assert_eq!(
                (read.value(), read.version()),
                (&volume_of(events), version),
                "{events} events, round {round}"
            );
        }
    }
}

/// `read_volume` decodes a record's bytes once while they stand, once more for each change, at every read of bytes
/// the decode refuses, and not at all for the kept bytes once they are stored again.
fn decodes_only_bytes_it_did_not_keep(read_volume: Reader) {
    let store = seeded();
    put(&store, volume(ERA).encode());
    let mut memoized = client(&store);
    let mut reads = |count: usize| {
        counted(|| {
            (0..count)
                .map(|_| read_volume(&mut memoized, record().active).is_ok())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        reads(3),
        (1, vec![true; 3]),
        "three reads of unchanged bytes decode once"
    );
    put(&store, volume(ERA + 1).encode());
    assert_eq!(
        reads(3),
        (1, vec![true; 3]),
        "a changed record is decoded again, once"
    );
    let mut torn = volume(ERA + 1).encode();
    torn.pop();
    put(&store, torn);
    assert_eq!(
        reads(2),
        (2, vec![false; 2]),
        "bytes that do not decode are decoded at every read"
    );
    put(&store, volume(ERA + 1).encode());
    assert_eq!(
        reads(1),
        (0, vec![true]),
        "the bytes the memo kept across the refusals are not decoded again"
    );
}

/// The memo's reads decode only the bytes the memo did not keep.
#[test]
fn an_unchanged_record_is_decoded_once_and_a_changed_one_again() {
    decodes_only_bytes_it_did_not_keep(Client::read_volume);
}

/// Negative control for the skipped decode: a read without the memo decodes unchanged bytes at every read.
#[test]
#[should_panic(expected = "three reads of unchanged bytes decode once")]
fn negative_control_a_read_without_the_memo_decodes_unchanged_bytes_at_every_read() {
    decodes_only_bytes_it_did_not_keep(|client, volume| client.read(Key::Volume(volume)));
}

/// A record of which one field at a time may change and stay a record the codec accepts: it retains no event 0, so
/// its force mark is free, and its next number leaves room behind its last event.
fn base() -> VolumeRecord {
    VolumeRecord {
        next: 4,
        events: vec![
            event(1, EventKind::Attach, OWNER, ERA),
            event(2, EventKind::Attach, SPARE, ERA),
        ],
        ..volume(ERA)
    }
}

/// [`base`] with each field changed alone, by the field's name.
fn one_field_changed() -> Vec<(&'static str, VolumeRecord)> {
    // A field added to the record fails this pattern until its change joins the list below.
    let VolumeRecord {
        volume: _,
        state: _,
        source: _,
        lineage: _,
        modification: _,
        layout: _,
        next: _,
        forced: _,
        fence: _,
        pairs: _,
        events: _,
        shard: _,
    } = base();
    let pair = RecordedPair {
        host: host(OWNER),
        pair: Pair {
            exhid: Exhid::new([9; 16]).unwrap(),
            key: PairKey::new(Epoch::new(1).unwrap(), Incarnation::new(2).unwrap()),
        },
        attach: 1,
        limits: None,
    };
    let mut events = base().events;
    events[1].era = ERA + 1;
    let changed = [
        VolumeRecord {
            volume: VolumeId::new("vol-0c").unwrap(),
            ..base()
        },
        VolumeRecord {
            state: VolumeState::Retired,
            ..base()
        },
        VolumeRecord {
            source: CreationSource::Foreign,
            ..base()
        },
        VolumeRecord {
            lineage: Lineage::Snapshot,
            ..base()
        },
        VolumeRecord {
            modification: Some(Modification::InProgress),
            ..base()
        },
        VolumeRecord {
            layout: Layout {
                units: layout().units + 1,
                ..layout()
            },
            ..base()
        },
        VolumeRecord {
            next: base().next + 1,
            ..base()
        },
        VolumeRecord {
            forced: true,
            ..base()
        },
        VolumeRecord {
            fence: (1 << 32) | 2,
            ..base()
        },
        VolumeRecord {
            pairs: vec![pair],
            ..base()
        },
        VolumeRecord { events, ..base() },
        VolumeRecord {
            shard: Shard::new(record().shard.get() + 1),
            ..base()
        },
    ];
    let names = [
        "volume",
        "state",
        "source",
        "lineage",
        "modification",
        "layout",
        "next",
        "forced",
        "fence",
        "pairs",
        "events",
        "shard",
    ];
    names.into_iter().zip(changed).collect()
}

/// A change of any one field of the kept record reads a fresh decode: the read that finds the changed bytes decodes
/// them once and returns the changed record, and the read that finds the first record stored again decodes that.
/// A record that names another volume than the key refuses, as a plain read refuses it, behind its own decode.
#[test]
fn a_change_of_each_field_of_a_record_reads_a_fresh_decode() {
    let store = seeded();
    put(&store, base().encode());
    let (mut memoized, mut plain) = (client(&store), client(&store));
    assert_eq!(
        memoized.read_volume(record().active).unwrap().value(),
        &base()
    );
    let cases = one_field_changed();
    for (at, (field, changed)) in cases.iter().enumerate() {
        assert_ne!(changed, &base(), "{field}");
        assert!(
            cases[..at].iter().all(|(_, earlier)| earlier != changed),
            "{field}"
        );
        let bytes = changed.encode();
        assert_eq!(
            VolumeRecord::decode(&bytes).as_ref(),
            Ok(changed),
            "{field}: the changed record is one the codec accepts"
        );
        let version = put(&store, bytes);
        let (decodes, read) = counted(|| memoized.read_volume(record().active));
        assert_eq!(decodes, 1, "{field}: the changed bytes are decoded");
        assert_eq!(read, plain.read::<VolumeRecord>(key()), "{field}");
        match *field {
            "volume" => assert_eq!(read, Err(StoreError::Codec(CodecError::Field))),
            _ => {
                let read = read.unwrap();
                assert_eq!(
                    (read.value(), read.version()),
                    (changed, version),
                    "{field}"
                );
            }
        }
        let restored = put(&store, base().encode());
        let (decodes, read) = counted(|| memoized.read_volume(record().active));
        assert_eq!(
            decodes, 1,
            "{field}: the first record's bytes are decoded again"
        );
        assert_eq!(
            read.as_ref().map(|read| (read.value(), read.version())),
            Ok((&base(), restored)),
            "{field}: the first record reads back"
        );
    }
    assert_eq!(cases.len(), 12);
}

/// KEPT-IS-DECODED and SAME-AS-DECODE at the memo: after every call, over a first record, the same bytes, changed
/// bytes of the kept length, longer and shorter records with more and fewer pairs, refused bytes and bytes of
/// another volume, the call returned what the decode returns for its bytes, and the memo is empty or keeps bytes
/// with the value they decode to. A refusal keeps what the memo held.
#[test]
fn the_kept_value_is_the_decode_of_the_kept_bytes_at_every_return() {
    let mut torn = volume_of(5).encode();
    torn.truncate(torn.len() - 3);
    let mut unmarked = base().encode();
    unmarked[0] ^= 0xFF;
    let fields = one_field_changed()
        .into_iter()
        .map(|(_, changed)| changed.encode());
    let sequence = [
        volume(ERA).encode(),
        volume(ERA).encode(),
        volume(ERA + 1).encode(),
    ]
    .into_iter()
    .chain([
        torn.clone(),
        volume(ERA + 1).encode(),
        volume_of(16).encode(),
        unmarked,
    ])
    .chain(fields)
    .chain([
        volume_of(2).encode(),
        Vec::new(),
        torn,
        volume_of(2).encode(),
    ]);
    let mut memo = VolumeMemo::default();
    assert!(memo.kept().is_none());
    let mut refused = 0;
    for (at, bytes) in sequence.enumerate() {
        let alone = VolumeRecord::decode(&bytes);
        let before = memo
            .kept()
            .map(|(bytes, value)| (bytes.to_vec(), value.clone()));
        assert_eq!(memo.decoded(bytes.clone()), alone, "call {at}");
        let kept = memo
            .kept()
            .map(|(bytes, value)| (bytes.to_vec(), value.clone()));
        match alone {
            Ok(value) => assert_eq!(kept, Some((bytes, value)), "call {at}"),
            Err(_) => {
                refused += 1;
                assert_eq!(kept, before, "call {at}: a refusal keeps the memo");
            }
        }
        let (bytes, value) = kept.expect("the first call decodes");
        assert_eq!(VolumeRecord::decode(&bytes), Ok(value), "call {at}");
    }
    assert_eq!(refused, 4);
}

/// A record the codec accepts, drawn from `draws`: up to [`MAX_EVENTS`] events over three hosts, pairs on some of
/// its attach and ended entries, every state, source, lineage and modification, and a fence. One draw in three is a
/// record format 2 expresses: consecutive unbound attaches, detaches and force-detaches and no shard. The others
/// hold events of every kind with numbering gaps, bound and unbound, and a shard or none.
fn drawn(draws: &mut SplitMix64) -> VolumeRecord {
    let mut pick = |bound: u64| draws.below(bound) as usize;
    let kinds = [
        EventKind::Attach,
        EventKind::Detach,
        EventKind::Force,
        EventKind::Ended,
        EventKind::Gone,
    ];
    let legacy = pick(3) == 0;
    let mut next = pick(3) as u32;
    let mut events = Vec::new();
    for _ in 0..pick(MAX_EVENTS as u64 + 1) {
        let (kind, on) = (
            kinds[pick(if legacy { 3 } else { 5 })],
            OWNER + pick(3) as u64,
        );
        let binds =
            !legacy && kind != EventKind::Detach && kind != EventKind::Force && pick(3) == 0;
        events.push(AttachmentEvent {
            instance: binds.then(|| instance(on)),
            ..event(next, kind, on, ERA + pick(2) as u32)
        });
        next += 1 + if legacy { 0 } else { pick(2) as u32 };
    }
    next += if legacy { 0 } else { pick(2) as u32 };
    let force = events.iter().any(|event| event.kind == EventKind::Force);
    // The force mark is free only on a record that no longer retains event 0.
    let departed = events.first().map_or(next, |event| event.seq) != 0;
    let pairs = (events.iter())
        .filter(|event| matches!(event.kind, EventKind::Attach | EventKind::Ended))
        .filter(|_| pick(2) == 0)
        .take(crate::failover::bounds::MAX_REGISTRANTS)
        .map(|event| RecordedPair {
            host: event.host,
            pair: Pair {
                exhid: Exhid::new([event.seq as u8 + 1; 16]).unwrap(),
                key: PairKey::new(
                    Epoch::new(1).unwrap(),
                    Incarnation::new(event.seq + 1).unwrap(),
                ),
            },
            attach: event.seq,
            limits: None,
        })
        .collect();
    VolumeRecord {
        volume: record().active,
        state: crate::failover::records::STATES[pick(5)],
        source: [CreationSource::Provisioned, CreationSource::Foreign][pick(2)],
        lineage: [Lineage::None, Lineage::Snapshot, Lineage::Clone][pick(3)],
        modification: [
            None,
            Some(Modification::InProgress),
            Some(Modification::Completed),
        ][pick(3)],
        layout: Layout {
            units: layout().units + pick(4) as u64,
            ..layout()
        },
        next,
        forced: force || (departed && pick(2) == 0),
        fence: [0, (1 << 32) | 2, (3 << 32) | 8][pick(3)],
        pairs,
        events,
        shard: [None, Some(record().shard), Shard::new(9)][if legacy { 0 } else { pick(3) }],
    }
}

/// Over 4,000 reads of drawn records, each read behind no write, a write of the stored record again, a write of
/// another drawn record or a write of bytes the decode refuses, a memoized read returns what a fresh decode of the
/// stored bytes returns, at the stored version, as a plain read does; it decodes exactly when the stored bytes
/// differ from the bytes its last decode kept; and the memo keeps bytes with the value they decode to
/// (KEPT-IS-DECODED).
#[test]
fn over_drawn_records_a_memoized_read_equals_a_fresh_decode_of_the_stored_bytes() {
    let mut draws = SplitMix64::new(0x5EED_CAC4ED);
    let pool: Vec<_> = (0..96).map(|_| drawn(&mut draws)).collect();
    let mut formats = [0; 3];
    for (at, record) in pool.iter().enumerate() {
        let bytes = record.encode();
        assert_eq!(
            VolumeRecord::decode(&bytes).as_ref(),
            Ok(record),
            "drawn record {at}"
        );
        formats[usize::from(bytes[5]) - 2] += 1;
    }
    assert!(
        formats.iter().all(|count| *count >= 8),
        "each volume format is drawn: {formats:?}"
    );
    let store = seeded();
    let mut version = put(&store, pool[0].encode());
    let (mut memoized, mut plain) = (client(&store), client(&store));
    let mut kept: Option<Vec<u8>> = None;
    let (mut hits, mut misses, mut refusals) = (0, 0, 0);
    for step in 0..4_000 {
        let stored = store.0.borrow().current(&key()).unwrap().value.clone();
        let written = match draws.below(8) {
            0..=3 => None,
            4 => Some(stored.clone()),
            5 | 6 => Some(pool[draws.below(pool.len() as u64) as usize].encode()),
            _ => {
                let mut torn = stored.clone();
                torn.truncate(draws.below(torn.len() as u64 + 1) as usize);
                Some(torn)
            }
        };
        if let Some(bytes) = written {
            version = put(&store, bytes);
        }
        let stored = store.0.borrow().current(&key()).unwrap().value.clone();
        let fresh = VolumeRecord::decode(&stored);
        let (decodes, read) = counted(|| memoized.read_volume(record().active));
        assert_eq!(read, plain.read::<VolumeRecord>(key()), "step {step}");
        match (&read, &fresh) {
            (Ok(read), Ok(fresh)) => {
                assert_eq!(
                    (read.value(), read.version()),
                    (fresh, version),
                    "step {step}"
                );
            }
            (Err(StoreError::Codec(refused)), Err(fresh)) => {
                assert_eq!(refused, fresh, "step {step}")
            }
            other => panic!("step {step}: {other:?}"),
        }
        let hit = kept.as_ref() == Some(&stored);
        assert_eq!(
            decodes,
            u64::from(!hit),
            "step {step}: a read decodes exactly the bytes it did not keep"
        );
        match (hit, fresh.is_ok()) {
            (true, _) => hits += 1,
            (false, true) => {
                misses += 1;
                kept = Some(stored);
            }
            (false, false) => refusals += 1,
        }
        let held = memoized.kept_volume();
        assert_eq!(
            held.map(|(bytes, _)| bytes),
            kept.as_deref(),
            "step {step}: the memo keeps the bytes of its last decode"
        );
        let decoded = held.map(|(bytes, value)| (VolumeRecord::decode(bytes), value.clone()));
        assert!(
            decoded.is_none_or(|(fresh, value)| fresh == Ok(value)),
            "step {step}: the kept value is the decode of the kept bytes"
        );
    }
    assert!(
        hits >= 1_000 && misses >= 500 && refusals >= 200,
        "{hits} {misses} {refusals}"
    );
}
