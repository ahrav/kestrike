//! Seeded and zeroed media both report `Unformatted` on cold attach, format on request, and reopen warm with an unwritten suffix tail.

use std::rc::Rc;

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::{Media, media};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::recovery::unwritten_tests::armed;
use crate::storage::recovery::{Layout, LoadCause, LoadRefusal, session_at};
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{
    MEDIA, attach_under, decoded_roots, fixture_format, seeded_media,
};
use crate::storage::warm_sim::{
    append_suffix_to, attach_successor, block_unit, layout, object_key, prefix, removal_of,
    shard_store, storage, tenure_a_over, tick,
};
use crate::storage::{IO_UNIT, MetadataOutcome, Readiness, ServingAuthority};

use super::bootstrap_tests::{read_starts, run, writes};
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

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
    let region = u64::from(block_unit(0))..prefix();
    let cleared = region.clone().map(|unit| unit * IO_UNIT as u64);
    let written: Vec<u64> = cleared.chain([0, 4096]).collect();
    assert_eq!(
        (requested, opened, writes(&control)),
        (Ok(()), MetadataOutcome::Open, written),
        "seed {ARBITRARY:#x}: the {name} medium zeros each unit of its delta region, then formats slot A, then slot B, on request"
    );
    let roots = decoded_roots(store, roots());
    assert!(
        roots.iter().all(Option::is_some),
        "{name}: both roots decode after the format"
    );
    let (from, to) = (
        region.start as usize * IO_UNIT,
        region.end as usize * IO_UNIT,
    );
    let bytes = store.borrow();
    assert!(
        bytes[from..to].iter().all(|&byte| byte == 0),
        "{name}: the format zeroed the delta region"
    );
    assert!(
        bytes[2 * IO_UNIT..from] == before[2 * IO_UNIT..from] && bytes[to..] == before[to..],
        "{name}: the format wrote the delta region and the two root blocks alone"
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
    if name == "arbitrary" {
        let (from, to) = (
            block_unit(0) as usize * IO_UNIT,
            prefix() as usize * IO_UNIT,
        );
        store.borrow_mut()[from..to].copy_from_slice(&arbitrary().borrow()[from..to]);
    }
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
