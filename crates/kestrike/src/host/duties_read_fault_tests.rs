use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroU64};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture_tests::policy_every;
use super::step_tests::power_cut_tests::{copied_media, copied_store};
use super::step_tests::{Choices, STEP_US, tick_fills, warm_objects, wide};
use super::tests::{TEST_VIEW_US as VIEW_US, periods, records_for};
use super::{Duties, Linked};
use crate::failover::records::{FIRST_SLOT_UNIT, ShardRecord};
use crate::failover::report::{RecoveryStatus, VolumeEntry};
use crate::host::incarnation::settle;
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{
    ROUND_START, Shorted, Stage, TestOwner, staged_unsettled_as, take_over,
};
use crate::host::serve::tests::{inline, warm_volume_certified};
use crate::host::{Custody, Exit, HostGate};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{Captured, Fault, Media, SimControl};
use crate::storage::device::{DeviceStatus, Operation};
use crate::storage::gate_fixture::Control;
use crate::storage::page_coverage::Interval;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, region};
use crate::storage::{CacheVersion, EngineBudget, IO_UNIT, MetadataOutcome, Storage, WorkBudget};

const UNIT: u64 = IO_UNIT as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Root,
    Unit,
    Journal,
    Payload,
}

fn class_of(unit: u64) -> Class {
    let units = layout().units;
    if unit < FIRST_SLOT_UNIT {
        Class::Root
    } else if unit < units - region() {
        Class::Unit
    } else if unit < units {
        Class::Journal
    } else {
        Class::Payload
    }
}

/// [`Tap::observe`] attempts to inject `DeviceStatus::Kernel(-5)` into submitted reads and writes selected by `reads`
/// and `writes` whose ranges meet the `span` units from `unit`. The injections that the device accepted share the
/// limit `times`.
#[derive(Debug, Clone, Copy)]
struct Defect {
    unit: u64,
    span: u64,
    reads: bool,
    writes: bool,
    times: u64,
}

#[derive(Default)]
struct Tap {
    reads: Vec<u64>,
    long: u64,
    overflow: bool,
    defect: Option<Defect>,
    writes: Vec<u64>,
    failed: [u64; 2],
    missed: u64,
    storm: Option<Storm>,
}

/// `read_fail`, `read_lie` and `write_fail` express per-command probabilities in ten-thousandths. Every call to
/// `draw` advances `choices`, including calls that return `None`. `laid` counts the faults the device accepted:
/// read status faults, `CorruptSuccess`, `MisdirectedRead`, and write status faults, in index order.
struct Storm {
    choices: Choices,
    read_fail: u64,
    read_lie: u64,
    write_fail: u64,
    units: u64,
    laid: [u64; 4],
}

impl Storm {
    fn draw(&mut self, write: bool) -> Option<(usize, Fault)> {
        let failed = Fault::Status(DeviceStatus::Kernel(-5));
        let drawn = self.choices.next(10_000);
        if write {
            return (drawn < self.write_fail).then_some((3, failed));
        }
        if drawn < self.read_fail {
            return Some((0, failed));
        }
        if drawn >= self.read_fail + self.read_lie {
            return None;
        }
        Some(match self.choices.next(2) {
            0 => (1, Fault::CorruptSuccess),
            _ => {
                let source = self.choices.next(self.units) * UNIT;
                (2, Fault::MisdirectedRead { source })
            }
        })
    }
}

impl Tap {
    fn observe(&mut self, control: &SimControl) {
        let capture = control.capture();
        self.overflow |= capture.overflow;
        for event in &capture.events {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = *event
            else {
                continue;
            };
            let unit = device.start() / UNIT;
            let units = (device.end() - device.start()).div_ceil(UNIT);
            let write = operation == Operation::Write;
            if let Some(storm) = self.storm.as_mut()
                && let Some((kind, fault)) = storm.draw(write)
                && control.try_fault(token, fault).is_ok()
            {
                storm.laid[kind] += 1;
            }
            let hit = (self.defect)
                .filter(|defect| {
                    unit < defect.unit.saturating_add(defect.span) && defect.unit < unit + units
                })
                .filter(|defect| if write { defect.writes } else { defect.reads })
                .filter(|defect| self.failed[0] + self.failed[1] < defect.times);
            if hit.is_some() {
                match control.try_fault(token, Fault::Status(DeviceStatus::Kernel(-5))) {
                    Ok(()) => self.failed[usize::from(write)] += 1,
                    Err(_) => self.missed += 1,
                }
            }
            if write {
                self.writes.extend(unit..unit + units);
                continue;
            }
            self.long += u64::from(units > 1);
            self.reads.extend(unit..unit + units);
        }
        control.clear_capture();
    }
}

struct Untap;

impl Drop for Untap {
    fn drop(&mut self) {
        ROUND_START.with(|observer| *observer.borrow_mut() = None);
    }
}

fn tapped<R>(tap: &Rc<RefCell<Tap>>, run: impl FnOnce() -> R) -> R {
    let seen = Rc::clone(tap);
    ROUND_START.with(|observer| {
        *observer.borrow_mut() = Some(Box::new(move |_, control| {
            seen.borrow_mut().observe(control);
        }));
    });
    let _untap = Untap;
    run()
}

struct ShortEnd {
    exit: Exit,
    outcome: Option<MetadataOutcome>,
    verdict: String,
    fell: String,
    entries: Vec<VolumeEntry>,
}

fn body(n: u8, fill: u64) -> Vec<u8> {
    let mut body = [0xa5; 40];
    body[1..9].copy_from_slice(&fill.to_le_bytes());
    [&object_key(n)[..4], &body[..]].concat()
}

fn got(outcome: Fetched, bytes: &mut Vec<u8>) -> Result<Option<Vec<u8>>, String> {
    match outcome {
        Fetched::Complete => Ok(Some(std::mem::take(bytes))),
        Fetched::Missing if bytes.is_empty() => Ok(None),
        other => Err(format!("{other:?}")),
    }
}

fn short(shorted: Shorted<'_>, link: &Link, store: &Shared) -> ShortEnd {
    use crate::host::fallback::Fallback;
    use crate::host::incarnation::Fell;
    let Shorted { unbrought, rounds } = shorted;
    let outcome = match &unbrought.custody {
        Custody::Driver { .. } => None,
        Custody::Volume { volume, .. } => Some(volume.metadata_outcome()),
        Custody::Owner(owner) => Some(owner.volume_metadata_outcome()),
    };
    let verdict = format!("{:?}", unbrought.verdict());
    let mut entries: Vec<VolumeEntry> = Vec::new();
    entries.extend(link.status.take().and_then(|status| status.entry));
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    let settled = settle(
        &HostGate::qualified(),
        unbrought,
        &mut client,
        &mut recovery,
        (&link.status, NonZeroU32::MIN),
        (|| rounds.round(), 1_000_000),
    );
    entries.extend(link.status.take().and_then(|status| status.entry));
    entries.extend(settled.unpublished.as_ref().and_then(|status| status.entry));
    let fell = match &settled.fallback {
        Fell::Back(Fallback::Dropped(_)) => "Dropped".to_owned(),
        Fell::Back(other) => format!("{other:?}"),
        Fell::Unwound => "Unwound".to_owned(),
    };
    ShortEnd {
        exit: settled.exit.clone(),
        outcome,
        verdict,
        fell,
        entries,
    }
}

const ENTRY_ROWS: [&str; 28] = [
    "store-regression",
    "store-instance-change",
    "retirement-requested",
    "hold-recorded-holder",
    "hold-no-holder",
    "hold-device",
    "hold-store",
    "unknown-recovery-write",
    "suffix-only",
    "load-refused",
    "load-refused-clock",
    "enumeration-foreign",
    "registrant-foreign",
    "retention-damage",
    "read-defect",
    "chain-at-cap",
    "handoff-due",
    "exit-restarting",
    "exit-stuck",
    "coverage-saturated",
    "first-hit-slow",
    "recovery-stuck",
    "mutation-backlog-full",
    "suffix-backlog-full",
    "publication-stuck",
    "enumeration-unlisted",
    "registrant-ended",
    "withdrawn-unverified",
];

fn firing(entries: &[VolumeEntry]) -> Vec<(&'static str, usize)> {
    use crate::failover::report::alarm_tests::fired_on_entries;
    if entries.is_empty() {
        return Vec::new();
    }
    (ENTRY_ROWS.iter())
        .filter_map(|id| {
            let fired = std::panic::catch_unwind(|| fired_on_entries(id, entries));
            match fired {
                Ok(0) => None,
                Ok(count) => Some((*id, count)),
                Err(_) => Some((*id, usize::MAX)),
            }
        })
        .collect()
}

const SEEDS: [u64; 3] = [1, 2, 3];

#[path = "duties_storm_tests.rs"]
mod storm;
