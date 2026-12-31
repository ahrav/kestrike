//! Seeded and zeroed media both report `Unformatted` on cold attach, format on request, and reopen warm with an unwritten suffix tail.
//! A tenure that fills, captures and records an INSERT, a REPLACE and a REMOVE above its cut is then lost with its
//! host on each kind of medium, and the standby's warm load serves the eligible set its exact bytes and nothing else.

use std::rc::Rc;

use crate::failover::records::Suffix;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::budget::WorkBudget;
use crate::storage::device::sim::{Captured, Media, SimControl, media, sim_attached};
use crate::storage::device::{BlockWrite, Operation};
use crate::storage::extent::ExtentLocator;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::record::{Crc32c, RecordIdentity};
use crate::storage::recovery::delta::{Block, Record};
use crate::storage::recovery::delta_tests::packed_at;
use crate::storage::recovery::unwritten_tests::armed;
use crate::storage::recovery::{CaptureEntry, Layout, LoadCause, LoadRefusal, session_at};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{
    BUFFER, MEDIA, TestVolume, attach_under, bootstrap, config_for, decoded_roots, facts,
    fixture_format, identity_bytes, read_back, seeded_media,
};
use crate::storage::warm_sim::{
    append_suffix_to, attach_successor, block_unit, checkpointed, fill_beside, layout, object_key,
    prefix, range_records, removal_of, shard_store, shard_store_with, storage, suffix_idle,
    tenure_a_over, tick,
};
use crate::storage::{IO_UNIT, MetadataOutcome, ReadStatus, Readiness, ServingAuthority, Storage};

use super::bootstrap_tests::{read_starts, run, writes};
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::report::{SuffixEnd, WarmReport};
use super::warm_sim::{Opening, SUFFIX_LIMITS, opened_on, predecessor_session};

const ARBITRARY: u64 = 0xA70A_1CDE_5EED_0001;
const COUNT: u8 = 4;
const REMOVED: u8 = 2;
const REFUSED: (MetadataOutcome, Option<LoadCause>) = (
    MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
    Some(LoadCause::Saved),
);
fn roots() -> Layout {
    Layout {
        unit: IO_UNIT as u32,
        metadata_units: prefix(),
    }
}

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

fn arbitrary() -> Media {
    seeded_media(ARBITRARY)
}

fn nonzero(store: &Media, unit: usize) -> bool {
    let bytes = store.borrow();
    bytes[unit * IO_UNIT..(unit + 1) * IO_UNIT]
        .iter()
        .any(|&byte| byte != 0)
}

fn waits_and_formats(name: &str, store: &Media) {
    let before = store.borrow().clone();
    let (storage, buffers) = (storage(1), crate::storage::volume_fixture::arena_with(4, 9));
    let authority = ServingAuthority::fixture_under(session_at(2, 1)).laid_out(layout());
    let (mut volume, control) =
        attach_under(&storage, &buffers, store, authority).expect("the cold attach admits");
    let waited = run(&mut volume, &control);
    assert_eq!(
        (waited, writes(&control), read_starts(&control)),
        (MetadataOutcome::Unformatted, vec![], vec![0, 4096, 0, 4096]),
        "seed {ARBITRARY:#x}: the {name} medium waits unformatted behind two reads of each root slot and no write (Plant::MagicAlone fails here)"
    );
    assert!(*store.borrow() == before, "{name}: the medium is unchanged");
    let requested = volume.format_from(fixture_format);
    let opened = run(&mut volume, &control);
    assert_eq!(
        (requested, opened, writes(&control)),
        (Ok(()), MetadataOutcome::Open, vec![0, 4096]),
        "seed {ARBITRARY:#x}: the {name} medium formats slot A, then slot B, on request"
    );
    let roots = decoded_roots(store, roots());
    assert!(
        roots.iter().all(Option::is_some),
        "{name}: both roots decode after the format"
    );
    assert!(
        store.borrow()[2 * IO_UNIT..] == before[2 * IO_UNIT..],
        "{name}: the format wrote the two root blocks alone"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Reopened {
    warm: MetadataOutcome,
    tails: u32,
    damage: u32,
    installed: u64,
    removed: Result<(), LookupError>,
    kept: Result<(), LookupError>,
}

struct Parked;

impl Drop for Parked {
    fn drop(&mut self) {
        PARK.with(|park| park.set(false));
    }
}

fn reopens_warm(
    name: &str,
    store: &Media,
    refused: Option<(MetadataOutcome, Option<LoadCause>)>,
) -> Reopened {
    let a = tenure_a_over(Rc::clone(store), COUNT, content);
    let records = shard_store(a.named, false);
    let entry = |n: u8| {
        let held = a.entries.iter().find(|entry| entry.key == object_key(n));
        held.expect("premise: the checkpoint holds the object")
    };
    let suffix = [removal_of(entry(REMOVED)), removal_of(entry(COUNT))];
    let appended = append_suffix_to(&records, (0, BlockWrite::Atomic), &suffix, Some(1));
    assert!(
        appended.unreserved.is_none(),
        "premise: the suffix reserves"
    );
    let [(0, landed), (1, _)] = &appended.blocks[..] else {
        panic!("premise: the suffix seals LSN 0 and LSN 1");
    };
    let (certified, tail) = (block_unit(0) as usize, block_unit(1) as usize);
    store.borrow_mut()[certified * IO_UNIT..(certified + 1) * IO_UNIT].copy_from_slice(landed);
    assert_eq!(
        nonzero(store, tail),
        name == "arbitrary",
        "seed {ARBITRARY:#x}: the never-written unit of LSN 1 holds nonzero bytes on the arbitrary medium alone"
    );
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let (storage, buffers) = (storage(1), arena_with(4, 9));
    let (mut volume, control, _) = attach_successor(&storage, &buffers, store, authority, own);
    PARK.with(|park| park.set(true));
    let _parked = Parked;
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let (warm, reason) = (volume.metadata_outcome(), volume.open_reason().to_string());
    if let Some(refused) = refused {
        assert_eq!(
            (warm, volume.recovery_report().warm.cause),
            refused,
            "seed {ARBITRARY:#x}: the {name} medium's warm load ends in the refusal its control names: {reason}"
        );
    }
    assert_eq!(
        warm,
        MetadataOutcome::Open,
        "seed {ARBITRARY:#x}: the {name} medium reopens warm past the never-written tail of its suffix (Plant::MagicAlone fails here): {reason}"
    );
    let live = match volume.begin_replay(storage.feed_contract(), 0) {
        Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
        began => began == Ok(Readiness::Live),
    };
    assert!(live, "{name}: the warm volume reaches Live");
    let mut reader = storage.register().expect("a registration");
    let [removed, kept] =
        [REMOVED, COUNT].map(|n| lookup(&mut reader, &object_key(n), 4).map(drop));
    let loss = volume.recovery_report().warm;
    Reopened {
        warm,
        tails: loss.suffix_tails,
        damage: loss.suffix_damage,
        installed: loss.installed,
        removed,
        kept,
    }
}

#[test]
fn a_never_formatted_atomic_device_waits_formats_on_request_and_reopens_warm_whatever_bytes_it_holds()
 {
    for unit in [0, 1, block_unit(1) as usize, prefix() as usize] {
        assert!(
            nonzero(&arbitrary(), unit),
            "seed {ARBITRARY:#x}: unit {unit} holds nonzero bytes"
        );
    }
    let mut reopened = Vec::new();
    for (name, store) in [("zeroed", media(MEDIA)), ("arbitrary", arbitrary())] {
        waits_and_formats(name, &store);
        reopened.push(reopens_warm(name, &store, None));
    }
    let over_zeros = Reopened {
        warm: MetadataOutcome::Open,
        tails: 1,
        damage: 0,
        installed: u64::from(COUNT) - 1,
        removed: Err(LookupError::Missing),
        kept: Ok(()),
    };
    assert_eq!(reopened[0], over_zeros, "the zeroed medium");
    assert_eq!(reopened[1], over_zeros, "seed {ARBITRARY:#x}");
    let failed = armed(|| waits_and_formats("arbitrary", &arbitrary()));
    assert!(
        failed.contains("the arbitrary medium waits unformatted behind two reads of each root slot and no write (Plant::MagicAlone fails here)"),
        "{failed}"
    );
    let formatted = arbitrary();
    waits_and_formats("arbitrary", &formatted);
    let failed = armed(|| {
        reopens_warm("arbitrary", &formatted, Some(REFUSED));
    });
    assert!(
        failed.contains("the arbitrary medium reopens warm past the never-written tail of its suffix (Plant::MagicAlone fails here)"),
        "{failed}"
    );
}

/// The seeds of the filled media the cycle runs on.
const FILLS: [u64; 3] = [
    0xF111_0000_5EED_0001,
    0xF111_0000_5EED_0002,
    0xF111_0000_5EED_0003,
];
/// The objects of the cycle's checkpoint are `1..=CAPTURED`. Above the cut, [`INSERTED`] is published, [`REPLACED`]
/// is published again and [`REMOVED`] is invalidated.
const CAPTURED: u8 = 5;
const INSERTED: u8 = 6;
const REPLACED: u8 = 1;
/// The object nothing publishes.
const OUTSIDE: u8 = 7;
/// The blocks of the suffix that the cycle's tenure reserves.
const RESERVED: u64 = 16;

fn second() -> Vec<u8> {
    [&object_key(REPLACED)[..4], &[0x7E; 40][..]].concat()
}

/// [`seeded_media`] whose payload units hold only bytes at or above `0x80`. Each byte the cycle's objects store lies
/// below that, so a delivered byte at or above it is a byte of the fill.
fn filled(seed: u64) -> Media {
    let store = seeded_media(seed);
    let first = prefix() as usize * IO_UNIT;
    (store.borrow_mut()[first..].iter_mut()).for_each(|byte| *byte |= 0x80);
    store
}

fn span(unit: usize) -> std::ops::Range<usize> {
    unit * IO_UNIT..(unit + 1) * IO_UNIT
}

/// What the cycle's tenure leaves behind at the loss of its host.
struct Lost {
    /// The store double, whose record names the tenure's checkpoint, its cut and its uncertified suffix.
    records: Shared,
    /// The LSN of the first block of the suffix that no record reached.
    head: u64,
    /// The sequence number the suffix's next record would take.
    seq: u64,
    /// The entry of the INSERT above the cut.
    inserted: CaptureEntry,
    /// The device units that no write attempt of the tenure covers.
    unwritten: Vec<usize>,
    /// The device units of the volume's payload.
    payload: std::ops::Range<usize>,
}

fn publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, 'a>,
    control: &SimControl,
    (n, object): (u8, &[u8]),
) {
    assert!(
        object.iter().all(|&byte| byte < 0x80),
        "premise: object {n} stores no byte the fill can hold"
    );
    let key = object_key(n);
    let (_, published) = fill_beside(storage, volume, control, &key, (&key, &object[4..]));
    assert_eq!(published, Ok(()), "premise: object {n} publishes");
}

/// Ticks until every record of the suffix landed and the device holds no command.
fn rest(storage: &Storage<TestPlatform>, volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    for _ in 0..256 {
        if suffix_idle(storage) && control.outstanding() == 0 {
            return;
        }
        tick(volume, control);
    }
    panic!("premise: the suffix rests");
}

/// A cold tenure over `store` formats it, publishes the cycle's objects, writes one capture pass as its checkpoint,
/// records the three changes above the pass's cut, lands every record and is lost with no command on the device.
fn lost_over(store: &Media) -> Lost {
    let image = store.borrow().clone();
    let (storage, buffers) = (storage(1), arena_with(4, 9));
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end: RESERVED,
    };
    let authority = ServingAuthority::fixture_under(predecessor_session()).laid_out(layout());
    let (mut volume, control) =
        attach_under(&storage, &buffers, store, authority).expect("the cold attach admits");
    control.record_attempts();
    assert_eq!(
        run(&mut volume, &control),
        MetadataOutcome::Unformatted,
        "premise: the medium waits for the format that the bootstrap then requests"
    );
    bootstrap(&mut volume, &control);
    let open = (SUFFIX_LIMITS, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "premise: the tenure's suffix opens");
    for n in 1..=CAPTURED {
        publish(&storage, &mut volume, &control, (n, &content(n)));
    }
    rest(&storage, &mut volume, &control);
    let (pass, entries, named) = checkpointed(&storage, &mut volume, &control, shard(), None, None);
    let mut captured: Vec<_> = entries.iter().map(|entry| entry.key).collect();
    captured.sort_unstable();
    let published: Vec<_> = (1..=CAPTURED).map(object_key).collect();
    assert_eq!(
        captured, published,
        "premise: the pass captured each published object"
    );
    let proof = storage.cut_intact((shard(), own.session), pass);
    let cut = proof.expect("premise: the pass may publish").cut();
    for (n, object) in [(INSERTED, content(INSERTED)), (REPLACED, second())] {
        publish(&storage, &mut volume, &control, (n, &object));
    }
    let removed = storage.invalidate(&object_key(REMOVED), 4, &mut WorkBudget::new(1 << 20));
    assert!(
        removed.is_ok_and(|done| done.removed.is_some()),
        "premise: the removal is recorded"
    );
    rest(&storage, &mut volume, &control);
    let ends = storage.with_suffix(|log| (log.head(), log.next_seq()));
    let (head, seq) = ends.expect("premise: the suffix answers");
    assert!(
        cut < head && head < RESERVED,
        "premise: the changes stand in the blocks from the cut {cut} to the head {head}"
    );
    let attempts = control.attempts();
    let geometry = storage.pool().descriptor().geometry;
    drop(volume);

    let medium = store.borrow();
    let above = range_records(&medium, own.session, cut..head);
    let [
        Record::Insert(inserted),
        Record::Replace { old, .. },
        Record::Remove { identity, .. },
    ] = &above[..]
    else {
        panic!("premise: the three changes stand above the cut: {above:?}");
    };
    assert_eq!(
        [inserted.key, old.key, identity.key],
        [INSERTED, REPLACED, REMOVED].map(object_key)
    );
    let unwritten: Vec<usize> = (0..image.len() / IO_UNIT)
        .filter(|&unit| !attempts.iter().any(|attempt| attempt.covers(unit as u64)))
        .collect();
    assert!(
        (unwritten.iter()).all(|&unit| medium[span(unit)] == image[span(unit)])
            && (head..RESERVED).all(|lsn| unwritten.contains(&(block_unit(lsn) as usize))),
        "premise: a unit no attempt covers holds what it held ahead of the attach, the blocks from {head} on among them"
    );
    Lost {
        records: shard_store_with(named, false, 4, (cut, &[own])),
        head,
        seq,
        inserted: inserted.clone(),
        unwritten,
        payload: geometry.metadata_units() as usize..geometry.volume_units() as usize,
    }
}

/// What the standby's warm load behind the host loss read, wrote and reported, and what objects `1..=OUTSIDE` serve
/// behind it.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    report: WarmReport,
    /// The device start and end of each read of the load, in order.
    reads: Vec<(u64, u64)>,
    writes: Vec<u64>,
    served: Vec<Option<Vec<u8>>>,
}

fn loaded_over(store: &Media, records: &Shared) -> Shown {
    let device = sim_attached(config_for(7), Rc::clone(store), facts(BUFFER));
    let clock = (ScriptedClock::trusted() as _, 1);
    let shown = opened_on(
        Opening::Takeover,
        storage(1),
        records,
        device,
        clock,
        |storage, volume, control| {
            let capture = control.capture();
            assert!(
                !capture.overflow,
                "premise: the capture holds the whole load"
            );
            let reads = capture.events.iter().filter_map(|event| match event {
                Captured::Submitted {
                    operation: Operation::Read,
                    device,
                    ..
                } => Some((device.start(), device.end())),
                _ => None,
            });
            let (reads, writes) = (reads.collect(), writes(control));
            let mut reader = storage.register().expect("a registration");
            let served = (1..=OUTSIDE).map(|n| match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(volume, control, &lease);
                    assert_eq!(delivered.status, ReadStatus::Complete, "object {n}");
                    Some(delivered.bytes)
                }
                Err(LookupError::Missing) => None,
                Err(other) => panic!("object {n}: {other:?}"),
            });
            Shown {
                served: served.collect(),
                report: volume.recovery_report().warm,
                reads,
                writes,
            }
        },
    );
    shown.expect("the load behind the host loss ends open")
}

/// The eligible set is the checkpoint's objects with the three changes above the cut applied. The installed count
/// stands last, so a load that serves another key fails by the text on that key, and one that serves a byte of the
/// fill by the text on the fill.
fn judged(shown: &Shown, head: u64) {
    let loss = shown.report;
    assert_eq!(
        (loss.suffix_tails, loss.suffix_damage, loss.failed_units),
        (1, 0, 0),
        "the suffix ends in one tail and no damage"
    );
    assert_eq!(
        (loss.unread_units, loss.suffix_unread, loss.omitted),
        (0, 0, 0),
        "the load leaves nothing unread and omits no entry"
    );
    assert!(
        shown.writes.is_empty(),
        "the load writes {:?}",
        shown.writes
    );
    let read = |lsn: u64| {
        let at = u64::from(block_unit(lsn)) * IO_UNIT as u64;
        let whole = |&(start, end): &(u64, u64)| start <= at && at + IO_UNIT as u64 <= end;
        shown.reads.iter().any(whole)
    };
    assert!(
        (head..RESERVED).all(read),
        "the load reads the whole unit of each reserved block that no write reached"
    );
    let (within, outside) = shown.served.split_at(usize::from(INSERTED));
    assert!(
        outside == [None],
        "no key outside the eligible set serves: {outside:?}"
    );
    let of_the_fill = |served: &Option<Vec<u8>>| served.iter().flatten().any(|&byte| byte >= 0x80);
    assert!(
        !shown.served.iter().any(of_the_fill),
        "no served byte is a byte of the fill"
    );
    let eligible = (1..OUTSIDE).map(|n| match n {
        REPLACED => Some(second()),
        REMOVED => None,
        _ => Some(content(n)),
    });
    assert!(
        eligible.eq(within.iter().cloned()),
        "each eligible object serves its exact published bytes and the removed one misses: {within:?}"
    );
    assert_eq!(
        loss.installed,
        u64::from(CAPTURED),
        "the load installs the eligible set alone"
    );
}

/// The cycle on a zeroed medium and on three filled ones: each load passes [`judged`], and a filled medium's load
/// issues the reads of the zeroed one's, gives its warm load's report and serves what it serves. The one member apart
/// is the class of the suffix's first hole, blank over zeros and a failed header over the fill.
#[test]
fn a_warm_load_behind_a_host_loss_serves_the_eligible_set_alone_whatever_bytes_its_unwritten_units_hold()
 {
    let cycled = |store: Media, filled: bool| {
        let opens = |mut units: std::ops::Range<usize>, magic: &[u8]| {
            units.all(|unit| store.borrow()[span(unit)].starts_with(magic) == filled)
        };
        let journal = block_unit(0) as usize..prefix() as usize;
        assert!(
            opens(0..2, b"IMGCMETA") && opens(journal, b"IMGCREC1"),
            "premise: each root slot and each journal unit opens with its magic on a filled medium alone"
        );
        let lost = lost_over(&store);
        let payload = |unit: &&usize| lost.payload.contains(*unit);
        let mut unwritten = lost.unwritten.iter().filter(payload).peekable();
        assert!(
            unwritten.peek().is_some()
                && unwritten.all(|&unit| {
                    let bytes = &store.borrow()[span(unit)];
                    bytes.iter().all(|&byte| (byte >= 0x80) == filled)
                }),
            "premise: some payload unit of the volume takes no attempt, and each such unit holds bytes no object \
             stores on a filled medium alone"
        );
        let shown = loaded_over(&store, &lost.records);
        judged(&shown, lost.head);
        let hole = match filled {
            true => SuffixEnd::Header,
            false => SuffixEnd::Blank,
        };
        let none = SuffixEnd::None;
        assert_eq!(shown.report.suffix_ends.ends, [hole, none, none, none]);
        shown
    };
    let zeroed = cycled(media(MEDIA), false);
    for seed in FILLS {
        let mut shown = cycled(filled(seed), true);
        shown.report.suffix_ends = zeroed.report.suffix_ends;
        assert_eq!(shown, zeroed, "seed {seed:#x}");
    }
}

/// Two units that no attempt covers take a block of the tenure's own shard, session and position, with the sequence
/// number the log would give next, and the payload record that block's INSERT names, whose body is what the fill left
/// there. The block passes every check of its format, so a correct load takes it for a record; the premise shows that
/// load, and [`judged`] refuses the key that it serves, ahead of its look at the bytes.
#[test]
#[should_panic(expected = "no key outside the eligible set serves")]
fn control_a_forged_record_on_unwritten_units_serves_a_key_outside_the_eligible_set() {
    let store = filled(FILLS[0]);
    let lost = lost_over(&store);
    let storage = storage(1);
    let free = |unit: &usize| lost.unwritten.contains(unit);
    let unit = lost.payload.clone().rev().find(free);
    let unit = unit.expect("premise: a payload unit no attempt covers");
    let start = (unit - lost.payload.start) as u64;
    let entry = CaptureEntry {
        key: object_key(OUTSIDE),
        allocation: (63 << 32) | 1,
        extents: vec![ExtentLocator::new(start, 1).expect("one unit").bits()],
        ..lost.inserted
    };
    let identity = RecordIdentity {
        key: entry.key,
        allocation: entry.allocation,
        session: entry.session,
        version: entry.version,
    };
    let body = store.borrow()[span(unit)][..40].to_vec();
    let object = [&entry.key[..4], &body].concat();
    let record = identity_bytes(&storage, &identity, &object[..4], &body);
    let block = Block {
        shard: shard(),
        session: entry.session,
        lsn: lost.head,
    };
    let block = packed_at(block, [(lost.seq, &Record::Insert(entry))]);
    let forged = [
        (block_unit(lost.head) as usize, &block[0][..]),
        (unit, &record[..]),
    ];
    for (unit, bytes) in forged {
        assert!(lost.unwritten.contains(&unit), "premise: unit {unit}");
        store.borrow_mut()[span(unit)].copy_from_slice(bytes);
    }
    let shown = loaded_over(&store, &lost.records);
    assert_eq!(
        (shown.report.installed, shown.served.last()),
        (u64::from(CAPTURED) + 1, Some(&Some(object))),
        "premise: the load takes the forged record and its key reads complete with bytes of the fill"
    );
    judged(&shown, lost.head);
}
