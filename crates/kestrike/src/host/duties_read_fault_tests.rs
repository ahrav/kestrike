use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroU64};
use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::atomic::Ordering;

use super::capture_tests::policy_every;
use super::step_tests::power_cut_tests::{copied_media, copied_store};
use super::step_tests::{Choices, STEP_US, tick_fills, versioned, warm_objects, wide};
use super::tests::{TEST_VIEW_US as VIEW_US, periods, records_for};
use super::{Duties, Linked};
use crate::failover::records::FIRST_SLOT_UNIT;
use crate::failover::report::alarm_tests::{EntryRows, entry_rows, fired_on_entries};
use crate::failover::report::{RecoveryStatus, VolumeEntry};
use crate::host::incarnation::settle;
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{
    ROUND_START, Shorted, Stage, TestOwner, staged_unsettled_as, take_over,
};
use crate::host::serve::tests::{custody_reading, inline, warm_volume_certified};
use crate::host::{Exit, HostGate};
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
    overflow: bool,
    defect: Option<Defect>,
    failed: [u64; 2],
    missed: u64,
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
            if !write {
                self.reads.extend(unit..unit + units);
            }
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
    let Shorted {
        unbrought,
        rounds,
        given,
    } = shorted;
    let (_, outcome) = custody_reading(&unbrought.custody);
    let verdict = format!("{:?}", unbrought.verdict());
    let mut entries: Vec<VolumeEntry> = Vec::new();
    entries.extend(link.status.take().and_then(|status| status.entry));
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    let settled = settle(
        &HostGate::qualified(),
        unbrought,
        &mut client,
        given,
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

/// All tenures share one parse of the catalog's entry-scoped report rows.
static ROWS: LazyLock<EntryRows> = LazyLock::new(entry_rows);

/// `entries` must contain at least one entry and preserve publication order within one tenure. When
/// `entries.store.unknown` stays constant throughout a tenure, every time window has zero gain, so
/// `store-unknown-rate` stays silent.
fn firing(entries: &[VolumeEntry]) -> Vec<(&'static str, usize)> {
    let (counted, timed) = &*ROWS;
    let timed: Vec<(&str, &str)> = (timed.iter())
        .map(|(id, signal)| (id.as_str(), signal.as_str()))
        .collect();
    assert_eq!(timed, [("store-unknown-rate", "entries.store.unknown")]);
    let unknown = entries[0].store.unknown;
    let gained = entries.iter().any(|entry| entry.store.unknown != unknown);
    (counted.iter())
        .map(|id| (id.as_str(), fired_on_entries(id, entries)))
        .chain([(timed[0].0, usize::from(gained))])
        .filter(|(_, count)| *count != 0)
        .collect()
}

const SEEDS: [u64; 3] = [1, 2, 3];

#[path = "duties_storm_tests.rs"]
mod storm;
