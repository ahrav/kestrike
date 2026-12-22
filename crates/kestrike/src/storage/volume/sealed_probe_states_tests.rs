use std::collections::BTreeMap;

use super::super::device::sim::{Fault, Media, media};
use super::super::device::{BlockWrite, DeviceStatus, Operation};
use super::super::recovery::{MetadataOutcome, Slot};
use super::super::volume_fixture::{MEDIA, OneBlock, decoded_roots, fixture_format};
use super::bootstrap_tests::{
    FORMAT, LAYOUT, arena as root_arena, attach, over, submitted, tick, writes,
};
use super::sealed_older_root_tests::{ADMITTED, REFUSED, older_root};
use super::sealed_sim_tests::{
    CANDIDATES, ROUNDS, cold_faulting, constructed, constructed_as, wide_root,
};
use super::volume_tests::storage as plain;
use crate::failover::records::MAX_ROOT_UNIT;

const OLDER: u16 = 0x8003;

/// The atomic root area rejects 32,768 bytes; 20,480 tests an untiled width. [`ADMITTED`] and [`REFUSED`] bracket the inclusive wider-read limit.
const UNITS: [u32; 7] = [8192, 12_288, 16_384, 32_768, 20_480, ADMITTED, REFUSED];

fn folds(unit: u32) -> bool {
    unit > 4096 && unit.is_multiple_of(4096) && unit <= ADMITTED
}

/// For a whole or torn slot A, `unit` is the older layout's slot B byte offset when `folds(unit)` holds and `unit` exceeds `MAX_ROOT_UNIT`.
fn older_unit(a: SlotA) -> Option<u32> {
    match a {
        SlotA::Wide { unit, .. } | SlotA::Torn { unit }
            if folds(unit) && u64::from(unit) > MAX_ROOT_UNIT =>
        {
            Some(unit)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SlotA {
    Own,
    Plain,
    Disagree,
    Wide { unit: u32, older: bool },
    Torn { unit: u32 },
    NoMagic,
    Unreadable,
}

impl SlotA {
    fn all() -> Vec<Self> {
        let mut all = vec![Self::Own, Self::NoMagic, Self::Unreadable];
        all.extend([Self::Plain, Self::Disagree]);
        all.push(Self::Torn { unit: 4096 });
        for unit in UNITS {
            all.push(Self::Torn { unit });
            all.extend([false, true].map(|older| Self::Wide { unit, older }));
        }
        all
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SlotB {
    Absent,
    Own,
    Plain,
    Disagree,
    Torn,
    TornLonger,
    Unreadable,
}

impl SlotB {
    const ALL: [Self; 7] = [
        Self::Absent,
        Self::Own,
        Self::Plain,
        Self::Disagree,
        Self::Torn,
        Self::TornLonger,
        Self::Unreadable,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Offset {
    Absent,
    Torn,
    Layout,
    Older,
    Unreadable,
}

impl Offset {
    const ALL: [Self; 5] = [
        Self::Absent,
        Self::Torn,
        Self::Layout,
        Self::Older,
        Self::Unreadable,
    ];

    fn whole(self) -> bool {
        matches!(self, Self::Layout | Self::Older)
    }

    fn header(self) -> bool {
        self.whole() || self == Self::Torn
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    a: SlotA,
    b: SlotB,
    wide: [Offset; 3],
    /// The block at the byte [`older_unit`] names for `a`; `Absent` for every other slot A.
    older: Offset,
}

impl State {
    /// The entries pair slot B positions with their contents in bootstrap read order.
    fn positions(self) -> Vec<(u64, Offset)> {
        let older = older_unit(self.a).map(|unit| (u64::from(unit), self.older));
        CANDIDATES.into_iter().zip(self.wide).chain(older).collect()
    }
}

#[unit_fixture]
fn impossible(state: State) -> Option<&'static str> {
    if let SlotA::Wide { unit, .. } = state.a {
        let b = !matches!(state.b, SlotB::Absent | SlotB::Unreadable);
        let offsets = CANDIDATES
            .iter()
            .zip(state.wide)
            .any(|(&at, held)| at < u64::from(unit) && held.header());
        if b || offsets {
            return Some(
                "a whole longer root in slot A covers the offset, whose bytes are its padding",
            );
        }
    }
    let positions = state.positions();
    for (low, &(start, lower)) in positions.iter().enumerate() {
        for &(at, held) in &positions[low + 1..] {
            if lower.whole() && at < 2 * start && held.header() {
                return Some(
                    "a whole longer root at a lower offset covers the offset, whose bytes are its padding",
                );
            }
        }
    }
    None
}

#[unit_fixture]
fn possible() -> (Vec<State>, BTreeMap<&'static str, usize>) {
    let (mut states, mut dropped) = (Vec::new(), BTreeMap::new());
    for a in SlotA::all() {
        let olders = match older_unit(a) {
            Some(_) => &Offset::ALL[..],
            None => &[Offset::Absent][..],
        };
        for b in SlotB::ALL {
            for x in Offset::ALL {
                for y in Offset::ALL {
                    for z in Offset::ALL {
                        for &older in olders {
                            let state = State {
                                a,
                                b,
                                wide: [x, y, z],
                                older,
                            };
                            match impossible(state) {
                                Some(reason) => *dropped.entry(reason).or_default() += 1,
                                None => states.push(state),
                            }
                        }
                    }
                }
            }
        }
    }
    (states, dropped)
}

fn disagree(block: &mut [u8]) {
    block[2048..2056].copy_from_slice(&4u64.to_le_bytes());
}

fn whole_root(unit: u32, older: bool, slot: Slot) -> Vec<u8> {
    match u64::from(unit) <= MAX_ROOT_UNIT {
        true => wide_root(unit, older, slot),
        false => older_root(unit, older, slot),
    }
}

fn planted(state: State) -> (Media, Vec<u64>) {
    let store = media(MEDIA);
    let mut unreadable = Vec::new();
    let records =
        |unit: u32| move |block: &mut [u8]| block[12..16].copy_from_slice(&unit.to_le_bytes());
    let torn = |block: &mut [u8]| block[3000] ^= 1;
    let plain = BlockWrite::Atomic;
    match state.a {
        SlotA::Own => constructed(&store, Slot::A, |_| {}, false),
        SlotA::Plain => constructed_as(plain, &store, Slot::A, |_| {}, false),
        SlotA::Disagree => constructed(&store, Slot::A, disagree, true),
        SlotA::Wide { unit, older } => {
            let whole = whole_root(unit, older, Slot::A);
            store.borrow_mut()[..whole.len()].copy_from_slice(&whole);
        }
        SlotA::Torn { unit: 4096 } => constructed(&store, Slot::A, torn, false),
        SlotA::Torn { unit } => constructed(&store, Slot::A, records(unit), false),
        SlotA::NoMagic => constructed(&store, Slot::A, |block| block[..8].fill(0), false),
        SlotA::Unreadable => unreadable.push(0),
    }
    match state.b {
        SlotB::Absent => {}
        SlotB::Own => constructed(&store, Slot::B, |_| {}, false),
        SlotB::Plain => constructed_as(plain, &store, Slot::B, |_| {}, false),
        SlotB::Disagree => constructed(&store, Slot::B, disagree, true),
        SlotB::Torn => constructed(&store, Slot::B, torn, false),
        SlotB::TornLonger => constructed(&store, Slot::B, records(12_288), false),
        SlotB::Unreadable => unreadable.push(4096),
    }
    for (at, held) in state.positions() {
        let unit = u32::try_from(at).expect("an offset of at most the wider read's bound");
        let range = at as usize..2 * at as usize;
        match held {
            Offset::Absent => {}
            Offset::Unreadable => unreadable.push(at),
            Offset::Torn => {
                let mut root = whole_root(unit, false, Slot::B);
                root[5000] ^= 1;
                store.borrow_mut()[range].copy_from_slice(&root);
            }
            Offset::Layout | Offset::Older => {
                let root = whole_root(unit, held == Offset::Older, Slot::B);
                store.borrow_mut()[range].copy_from_slice(&root);
            }
        }
    }
    (store, unreadable)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ending {
    outcome: MetadataOutcome,
    writes: usize,
    requested: Result<(), MetadataOutcome>,
    after: usize,
}

const ROOT_AREA: usize = 32_768;

const SPAN: usize = 2 * REFUSED as usize;

fn ended(state: State) -> (Ending, bool) {
    let (store, unreadable) = planted(state);
    let before = store.borrow()[..SPAN].to_vec();
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    let mut seen = 0;
    for _ in 0..ROUNDS {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        let reads = submitted(&control, Operation::Read);
        for &(token, start) in &reads[seen..] {
            if unreadable.contains(&start) {
                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
        }
        seen = reads.len();
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let written = writes(&control).len();
    let requested = volume.format_from(fixture_format);
    for _ in 0..8 {
        tick(&mut volume, &control);
    }
    let after = writes(&control).len();
    let unchanged = store.borrow()[..SPAN] == before[..];
    assert_eq!(
        after == 0,
        store.borrow()[..ROOT_AREA] == before[..ROOT_AREA],
        "{state:?}: the root area changes exactly when a write was submitted"
    );
    if outcome == MetadataOutcome::Open {
        assert_eq!(
            decoded_roots(&store, LAYOUT).map(|root| root.map(|(format, _)| format)),
            [Some(FORMAT), Some(FORMAT)],
            "{state:?}: the RESET keeps the device's own format"
        );
    }
    (
        Ending {
            outcome,
            writes: written,
            requested,
            after,
        },
        unchanged,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    NoRoot,
    Whole(bool),
    Failed,
}

#[unit_fixture]
fn oracle(state: State) -> Ending {
    let refused = |outcome| Ending {
        outcome,
        writes: 0,
        requested: Err(outcome),
        after: 0,
    };
    let unreadable = |slot| refused(MetadataOutcome::SlotUnreadable { slot });
    let foreign = |slot| {
        refused(MetadataOutcome::ForeignFormat {
            slot,
            version: OLDER,
        })
    };
    let positions = state.positions();
    let offset = |at: u64| {
        positions
            .iter()
            .find(|&&(start, _)| start == at)
            .map(|&(_, held)| held)
    };
    let bad = |at: u64| match at {
        4096 => state.b == SlotB::Unreadable,
        at => offset(at) == Some(Offset::Unreadable),
    };
    let pieces = |from: u64, to: u64| (from..to).step_by(4096).any(bad);
    let read = |at: u64| match offset(at) {
        Some(Offset::Unreadable) => Read::Failed,
        Some(held) if held.header() && pieces(at + 4096, 2 * at) => Read::Failed,
        Some(Offset::Layout) => Read::Whole(false),
        Some(Offset::Older) => Read::Whole(true),
        _ => Read::NoRoot,
    };
    let longer = match state.a {
        SlotA::Unreadable => return unreadable(Slot::A),
        SlotA::Wide { unit, .. } | SlotA::Torn { unit } if folds(unit) => Some(u64::from(unit)),
        _ => None,
    };
    if longer.is_some_and(|unit| pieces(4096, unit)) {
        return unreadable(Slot::A);
    }
    if let SlotA::Wide { unit, older } = state.a
        && folds(unit)
    {
        return match (read(u64::from(unit)), older) {
            (Read::Failed, _) => unreadable(Slot::B),
            (_, true) => foreign(Slot::A),
            (Read::Whole(true), false) => foreign(Slot::B),
            (_, false) => refused(MetadataOutcome::FormatMismatch),
        };
    }
    if state.b == SlotB::Unreadable {
        return unreadable(Slot::B);
    }
    let own = matches!(state.a, SlotA::Own | SlotA::Plain)
        || matches!(state.b, SlotB::Own | SlotB::Plain);
    for &(at, _) in &positions {
        match read(at) {
            Read::NoRoot => {}
            Read::Failed => return unreadable(Slot::B),
            Read::Whole(false) => return refused(MetadataOutcome::FormatMismatch),
            Read::Whole(true) if own => {
                return refused(MetadataOutcome::Unsupported {
                    slot: Slot::B,
                    version: OLDER,
                });
            }
            Read::Whole(true) => return foreign(Slot::B),
        }
    }
    match own {
        true => Ending {
            outcome: MetadataOutcome::Open,
            writes: 2,
            requested: Err(MetadataOutcome::Open),
            after: 2,
        },
        false => Ending {
            outcome: MetadataOutcome::Unformatted,
            writes: 0,
            requested: Ok(()),
            after: 2,
        },
    }
}

const NONE: [Offset; 3] = [Offset::Absent; 3];

fn named() -> Vec<(&'static str, State, MetadataOutcome)> {
    let state = |a, b, wide| State {
        a,
        b,
        wide,
        older: Offset::Absent,
    };
    let beside_torn = |unit, b, older| State {
        a: SlotA::Torn { unit },
        b,
        wide: NONE,
        older,
    };
    let torn = SlotA::Torn { unit: 4096 };
    let longer = SlotA::Torn { unit: 12_288 };
    let at = |held| [Offset::Absent, held, Offset::Absent];
    vec![
        (
            "a torn root beside the device's own root",
            state(torn, SlotB::Own, NONE),
            MetadataOutcome::Open,
        ),
        (
            "a whole root of a longer recorded unit in slot A",
            state(
                SlotA::Wide {
                    unit: 12_288,
                    older: false,
                },
                SlotB::Absent,
                NONE,
            ),
            MetadataOutcome::FormatMismatch,
        ),
        (
            "a longer layout's whole slot B behind a slot A that lost its magic",
            state(SlotA::NoMagic, SlotB::Absent, at(Offset::Older)),
            MetadataOutcome::ForeignFormat {
                slot: Slot::B,
                version: OLDER,
            },
        ),
        (
            "the device's own root at byte 4096 behind a failed longer read of slot A",
            state(longer, SlotB::Own, NONE),
            MetadataOutcome::Open,
        ),
        (
            "a torn root at byte 4096 that records a longer unit",
            state(SlotA::Own, SlotB::TornLonger, NONE),
            MetadataOutcome::Open,
        ),
        (
            "the device's own root beside a whole root of a longer layout",
            state(SlotA::NoMagic, SlotB::Own, at(Offset::Layout)),
            MetadataOutcome::FormatMismatch,
        ),
        (
            "a root whose sector identities disagree beside the device's own root",
            state(SlotA::Disagree, SlotB::Own, NONE),
            MetadataOutcome::Open,
        ),
        (
            "a root at byte 4096 whose sector identities disagree beside the device's own root",
            state(SlotA::Own, SlotB::Disagree, NONE),
            MetadataOutcome::Open,
        ),
        (
            "two roots whose sector identities disagree",
            state(SlotA::Disagree, SlotB::Disagree, NONE),
            MetadataOutcome::Unformatted,
        ),
        (
            "a root of the atomic encoding beside a root whose sector identities disagree",
            state(SlotA::Disagree, SlotB::Plain, NONE),
            MetadataOutcome::Open,
        ),
        (
            "a blank device",
            state(SlotA::NoMagic, SlotB::Absent, NONE),
            MetadataOutcome::Unformatted,
        ),
        (
            "a whole root of the older version that records 32,768 bytes alone in slot A",
            state(
                SlotA::Wide {
                    unit: 32_768,
                    older: true,
                },
                SlotB::Absent,
                NONE,
            ),
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: OLDER,
            },
        ),
        (
            "a torn slot A that records 32,768 bytes, read at that length",
            state(SlotA::Torn { unit: 32_768 }, SlotB::Absent, NONE),
            MetadataOutcome::Unformatted,
        ),
        (
            "a whole root that records the wider read's bound",
            state(
                SlotA::Wide {
                    unit: ADMITTED,
                    older: true,
                },
                SlotB::Absent,
                NONE,
            ),
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: OLDER,
            },
        ),
        (
            "a whole root above the wider read's bound, judged on the bytes held",
            state(
                SlotA::Wide {
                    unit: REFUSED,
                    older: true,
                },
                SlotB::Absent,
                NONE,
            ),
            MetadataOutcome::Unformatted,
        ),
        (
            "a whole older root at byte 32,768 beside a torn slot A that records 32,768 bytes",
            beside_torn(32_768, SlotB::Absent, Offset::Older),
            MetadataOutcome::ForeignFormat {
                slot: Slot::B,
                version: OLDER,
            },
        ),
        (
            "that older root beside the device's own root at byte 4096",
            beside_torn(32_768, SlotB::Own, Offset::Older),
            MetadataOutcome::Unsupported {
                slot: Slot::B,
                version: OLDER,
            },
        ),
        (
            "a whole root of this version at the wider read's bound beside a torn slot A that records it",
            beside_torn(ADMITTED, SlotB::Own, Offset::Layout),
            MetadataOutcome::FormatMismatch,
        ),
        (
            "the root at byte 32,768 with one byte changed",
            beside_torn(32_768, SlotB::Absent, Offset::Torn),
            MetadataOutcome::Unformatted,
        ),
        (
            "zero bytes at byte 32,768 beside the device's own root at byte 4096",
            beside_torn(32_768, SlotB::Own, Offset::Absent),
            MetadataOutcome::Open,
        ),
        (
            "a failed read at byte 32,768 beside the device's own root at byte 4096",
            beside_torn(32_768, SlotB::Own, Offset::Unreadable),
            MetadataOutcome::SlotUnreadable { slot: Slot::B },
        ),
        (
            "a whole older root at byte 32,768 beside a whole slot A of this version that records 32,768 bytes",
            MIXED,
            MetadataOutcome::ForeignFormat {
                slot: Slot::B,
                version: OLDER,
            },
        ),
    ]
}

const MIXED: State = State {
    a: SlotA::Wide {
        unit: 32_768,
        older: false,
    },
    b: SlotB::Absent,
    wide: NONE,
    older: Offset::Older,
};

#[unit_fixture]
/// A state qualifies if it plants a whole root in slot A with a unit admitted by [`folds`], or at a slot B position the scan reads: a longer layout's, or the older layout's at the byte [`older_unit`] names. The predicate counts planted roots even when a probe read fails.
fn verifies_whole(state: State) -> bool {
    matches!(state.a, SlotA::Wide { unit, .. } if folds(unit))
        || state.positions().iter().any(|(_, held)| held.whole())
}

#[unit_fixture]
/// Over a state [`verifies_whole`] admits, the attach and a format request write nothing and the media stays unchanged.
fn writes_nothing(state: State, ended: Ending, unchanged: bool) -> Result<(), String> {
    match verifies_whole(state) && (ended.writes != 0 || ended.after != 0 || !unchanged) {
        true => Err(format!(
            "{state:?}: {} writes at the attach, {} after a format request, media unchanged {unchanged}",
            ended.writes, ended.after
        )),
        false => Ok(()),
    }
}

#[test]
fn every_state_of_the_sealed_cold_probe_ends_as_the_cold_root_decision_rules() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let started = std::time::Instant::now();
    let (states, dropped) = possible();
    let mut endings: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    for &state in &states {
        let (ruled, (ended, unchanged)) = (oracle(state), ended(state));
        if ruled != ended {
            failures.push(format!("{state:?}: ruled {ruled:?}, ended {ended:?}"));
        }
        if let Err(written) = writes_nothing(state, ended, unchanged) {
            failures.push(written);
        }
        let row = match ruled.outcome {
            MetadataOutcome::Open => "opens over the device's own root",
            MetadataOutcome::Unformatted => "unformatted",
            MetadataOutcome::SlotUnreadable { .. } => "a needed read failed",
            MetadataOutcome::FormatMismatch => "root-format",
            MetadataOutcome::ForeignFormat { .. } => "root-foreign",
            MetadataOutcome::Unsupported { .. } => "root-unsupported",
            other => panic!("{state:?}: the rules name no ending {other:?}"),
        };
        *endings.entry(row).or_default() += 1;
    }
    for (name, state, outcome) in named() {
        assert!(states.contains(&state), "{name}: {state:?} is a state");
        assert_eq!(oracle(state).outcome, outcome, "{name}");
    }
    println!(
        "{} states in {:?}; dropped {dropped:?}; endings {endings:?}",
        states.len(),
        started.elapsed()
    );
    assert!(
        failures.is_empty(),
        "{} of {} states end against the rules:\n{}",
        failures.len(),
        states.len(),
        failures[..failures.len().min(20)].join("\n")
    );
    assert_eq!(
        (states.len(), dropped.values().sum::<usize>()),
        (STATES, DROPPED),
        "the count of states the generator runs and drops"
    );
}

const STATES: usize = 13729;
const DROPPED: usize = 41396;

#[test]
fn the_zero_write_assertion_fails_when_the_wider_read_is_capped_at_this_builds_root_unit() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let _capped = super::super::recovery::sealed_tests::fold_capped();
    let (states, _) = possible();
    let whole: Vec<State> = states
        .into_iter()
        .filter(|&state| verifies_whole(state))
        .collect();
    let failed: Vec<(State, String)> = whole
        .iter()
        .filter_map(|&state| {
            let (ended, unchanged) = ended(state);
            let failure = writes_nothing(state, ended, unchanged).err()?;
            Some((state, failure))
        })
        .collect();
    println!(
        "under the capped fold the zero-write assertion fails in {} of {} states that plant a whole root; first: {}",
        failed.len(),
        whole.len(),
        failed
            .first()
            .map_or("none", |(_, failure)| failure.as_str())
    );
    let fails = |state: State| failed.iter().any(|&(failing, _)| failing == state);
    let alone = |older| State {
        a: SlotA::Wide {
            unit: 32_768,
            older,
        },
        b: SlotB::Absent,
        wide: NONE,
        older: Offset::Absent,
    };
    for older in [false, true] {
        assert!(
            fails(alone(older)),
            "the assertion fails over the whole root of 32,768 bytes alone in slot A when the read is capped, older {older}"
        );
    }
    for held in [Offset::Layout, Offset::Older] {
        let state = State {
            a: SlotA::Torn { unit: 32_768 },
            b: SlotB::Absent,
            wide: NONE,
            older: held,
        };
        assert!(
            fails(state),
            "the assertion fails over a whole root at byte 32,768 beside a torn slot A when the read is capped, {held:?}"
        );
    }
}

#[test]
fn a_whole_older_root_at_byte_32768_beside_a_whole_slot_a_of_this_version_refuses_foreign_at_slot_b()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, unreadable) = planted(MIXED);
    assert!(unreadable.is_empty());
    let before = store.borrow().clone();
    let (outcome, writes, reads) = cold_faulting(&store, None);
    let foreign = MetadataOutcome::ForeignFormat {
        slot: Slot::B,
        version: OLDER,
    };
    assert_eq!((outcome, writes), (foreign, 0));
    assert_eq!(
        reads,
        (0..65_536).step_by(4096).collect::<Vec<u64>>(),
        "slot A's eight pieces, then slot B's eight pieces at byte 32,768"
    );
    assert!(*store.borrow() == before, "the media is unchanged");
}

#[test]
fn a_probe_that_skips_the_sector_identity_opens_over_a_root_whose_sector_identities_disagree() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let states = [
        (SlotA::Disagree, SlotB::Absent),
        (SlotA::NoMagic, SlotB::Disagree),
    ];
    for (a, b) in states {
        let state = State {
            a,
            b,
            wide: NONE,
            older: Offset::Absent,
        };
        let (kept, unchanged) = ended(state);
        assert_eq!(kept, oracle(state));
        assert_eq!(
            (kept.outcome, unchanged),
            (MetadataOutcome::Unformatted, false)
        );
        let _planted = super::super::recovery::sealed_tests::skips_identity();
        let (opened, _) = ended(state);
        assert_eq!(
            (opened.outcome, opened.writes),
            (MetadataOutcome::Open, 2),
            "the probe opened over a root whose sector identities disagree"
        );
    }
}
