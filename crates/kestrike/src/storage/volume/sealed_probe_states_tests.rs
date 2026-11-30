use std::collections::BTreeMap;

use super::super::device::sim::{Fault, Media, media};
use super::super::device::{BlockWrite, DeviceStatus, Operation};
use super::super::recovery::{MetadataOutcome, Slot};
use super::super::volume_fixture::{MEDIA, OneBlock, decoded_roots, fixture_format};
use super::bootstrap_tests::{
    FORMAT, LAYOUT, arena as root_arena, attach, over, submitted, tick, writes,
};
use super::sealed_sim_tests::{CANDIDATES, constructed, wide_root};
use super::volume_tests::storage as plain;

const OLDER: u16 = 0x8003;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SlotA {
    Own,
    Wide { unit: u32, older: bool },
    Torn { unit: u32 },
    NoMagic,
    Unreadable,
}

impl SlotA {
    fn all() -> Vec<Self> {
        let units = [8192u32, 12_288, 16_384];
        let mut all = vec![Self::Own, Self::NoMagic, Self::Unreadable];
        all.push(Self::Torn { unit: 4096 });
        for unit in units {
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
    Torn,
    TornLonger,
    Unreadable,
}

impl SlotB {
    const ALL: [Self; 5] = [
        Self::Absent,
        Self::Own,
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
}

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
    for (low, &start) in CANDIDATES.iter().enumerate() {
        for (high, &at) in CANDIDATES.iter().enumerate().skip(low + 1) {
            if state.wide[low].whole() && at < 2 * start && state.wide[high].header() {
                return Some(
                    "a whole longer root at a lower offset covers the offset, whose bytes are its padding",
                );
            }
        }
    }
    None
}

fn possible() -> (Vec<State>, BTreeMap<&'static str, usize>) {
    let (mut states, mut dropped) = (Vec::new(), BTreeMap::new());
    for a in SlotA::all() {
        for b in SlotB::ALL {
            for x in Offset::ALL {
                for y in Offset::ALL {
                    for z in Offset::ALL {
                        let state = State {
                            a,
                            b,
                            wide: [x, y, z],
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
    (states, dropped)
}

fn planted(state: State) -> (Media, Vec<u64>) {
    let store = media(MEDIA);
    let mut unreadable = Vec::new();
    let records =
        |unit: u32| move |block: &mut [u8]| block[12..16].copy_from_slice(&unit.to_le_bytes());
    let torn = |block: &mut [u8]| block[3000] ^= 1;
    match state.a {
        SlotA::Own => constructed(&store, Slot::A, |_| {}, false),
        SlotA::Wide { unit, older } => {
            let whole = wide_root(unit, older, Slot::A);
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
        SlotB::Torn => constructed(&store, Slot::B, torn, false),
        SlotB::TornLonger => constructed(&store, Slot::B, records(12_288), false),
        SlotB::Unreadable => unreadable.push(4096),
    }
    for (&at, held) in CANDIDATES.iter().zip(state.wide) {
        let unit = u32::try_from(at).expect("an offset inside the root area");
        let range = at as usize..2 * at as usize;
        match held {
            Offset::Absent => {}
            Offset::Unreadable => unreadable.push(at),
            Offset::Torn => {
                let mut root = wide_root(unit, false, Slot::B);
                root[5000] ^= 1;
                store.borrow_mut()[range].copy_from_slice(&root);
            }
            Offset::Layout | Offset::Older => {
                let root = wide_root(unit, held == Offset::Older, Slot::B);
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

fn ended(state: State) -> Ending {
    let (store, unreadable) = planted(state);
    let before = store.borrow()[..ROOT_AREA].to_vec();
    let (arena, storage) = (root_arena(), plain(2));
    let (disk, control) = over(&store);
    let mut volume = attach(&storage, &arena, disk);
    let mut seen = 0;
    for _ in 0..64 {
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
    assert_eq!(
        after == 0,
        store.borrow()[..ROOT_AREA] == before[..],
        "{state:?}: the root area changes exactly when a write was submitted"
    );
    if outcome == MetadataOutcome::Open {
        assert_eq!(
            decoded_roots(&store, LAYOUT).map(|root| root.map(|(format, _)| format)),
            [Some(FORMAT), Some(FORMAT)],
            "{state:?}: the RESET keeps the device's own format"
        );
    }
    Ending {
        outcome,
        writes: written,
        requested,
        after,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    NoRoot,
    Whole(bool),
    Failed,
}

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
    let offset = |at: u64| {
        CANDIDATES
            .iter()
            .position(|&c| c == at)
            .map(|i| state.wide[i])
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
        SlotA::Wide { unit, .. } | SlotA::Torn { unit } if unit > 4096 => Some(u64::from(unit)),
        _ => None,
    };
    if longer.is_some_and(|unit| pieces(4096, unit)) {
        return unreadable(Slot::A);
    }
    if let SlotA::Wide { unit, older } = state.a {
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
    let own = state.a == SlotA::Own || state.b == SlotB::Own;
    for at in CANDIDATES {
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
    let state = |a, b, wide| State { a, b, wide };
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
            "a blank device",
            state(SlotA::NoMagic, SlotB::Absent, NONE),
            MetadataOutcome::Unformatted,
        ),
    ]
}

#[test]
fn every_state_of_the_sealed_cold_probe_ends_as_the_cold_root_decision_rules() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let started = std::time::Instant::now();
    let (states, dropped) = possible();
    let mut endings: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    for &state in &states {
        let (ruled, ended) = (oracle(state), ended(state));
        if ruled != ended {
            failures.push(format!("{state:?}: ruled {ruled:?}, ended {ended:?}"));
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

const STATES: usize = 3235;
const DROPPED: usize = 4890;
