//! A warm load counts by the month ends that the volume's clock provider names at the attach: the deadline it gives a restored entry, and the units it takes for expired ones where the restored set passes the capacity.

use super::super::super::device::sim::SimControl;
use super::super::super::portable::scripted::ScriptedClock;
use super::super::super::portable::{
    ClockScale, LeapReport, LeapSource, LeapTable, PhysicalClock, Reading, clock_seal,
};
use super::super::super::recovery::CaptureEntry;
use super::super::super::recovery::LoadCause::Limit;
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::TestVolume;
use super::super::super::{IO_UNIT, LoadRefusal, MetadataOutcome, Storage};
use super::super::clock::Clock;
use super::super::journal_tests::storage_with;
use super::Stage;
use super::tests::{handed, narrow, reach, relaunch_in, settle, written};

const SECOND: u64 = 1_000_000_000;
/// 2027-07-01T00:00:00Z, the month behind a month end that the build's table does not know.
const JULY: u64 = 1_814_400_000;
/// The monotonic sample of each load.
const SAMPLE: u64 = 5 * SECOND;

/// A scripted provider that names the month ends of a host's list.
struct Listed {
    clock: Box<dyn PhysicalClock>,
    table: LeapTable,
}

impl clock_seal::Sealed for Listed {}

impl PhysicalClock for Listed {
    fn scale(&self) -> ClockScale {
        self.clock.scale()
    }

    fn read(&mut self) -> Reading {
        self.clock.read()
    }

    fn leaps(&mut self) -> LeapTable {
        self.table.clone()
    }
}

/// The provider of `volume` becomes one that reads the day behind the end of June 2027 and whose host's list runs to the end of that year, with a leap second at the end of June where `leap` is set.
fn listed(storage: &Storage<TestPlatform>, volume: &mut TestVolume<'_, '_>, leap: bool) {
    let (clock, script) = ScriptedClock::with_script();
    let at = (JULY + 86_400) * SECOND;
    script.trusted(at, at);
    let june: &[(u64, i64)] = if leap { &[(JULY, 1)] } else { &[] };
    let table = LeapTable::new(june, JULY + 180 * 86_400, LeapSource::Host);
    volume.clock = Clock::new(Box::new(Listed { clock, table }));
    storage.platform.ticks(&[Some(SAMPLE)]);
}

/// `entry` with a pair of two days of life from the day ahead of the month end and `left` nanoseconds of labels behind the load's reading.
fn lasting(entry: &CaptureEntry, left: u64) -> CaptureEntry {
    CaptureEntry {
        deadline_ns: (JULY + 86_400) * SECOND + left,
        lifetime_ms: 2 * 86_400_000 + (left / 1_000_000) as u32,
        ..entry.clone()
    }
}

/// A restored entry whose life has met the end of June 2027 loses a second where the host's list names a leap second there, and nothing where it names none. The volume's report names the host's list and its date.
#[test]
fn a_load_gives_a_restored_entry_its_life_by_the_hosts_list() {
    let (store, entries, _) = written(1);
    let entries = [lasting(&entries[0], 100 * SECOND)];
    let deadline = |leap: bool| {
        let load = |storage: &Storage<TestPlatform>, _| handed(storage, entries.to_vec());
        relaunch_in(
            narrow,
            &store,
            &[],
            load,
            |storage, volume, control: &SimControl| {
                listed(storage, volume, leap);
                let report = LeapReport {
                    known_until: JULY + 180 * 86_400,
                    source: LeapSource::Host,
                };
                assert_eq!(volume.report().clock.leaps, report);
                reach(volume, control, Stage::Install);
                let warm = volume.metadata.warm.as_ref().unwrap();
                let placed = (warm.converted.iter())
                    .flat_map(|piece| piece.placed.iter().chain(&piece.late));
                placed.map(|placed| placed.expires_at_s).collect::<Vec<_>>()
            },
        )
    };
    assert_eq!((deadline(false), deadline(true)), (vec![105], vec![104]));
}

fn two_units_usable() -> Storage<TestPlatform> {
    storage_with(|volume| {
        let payload = (volume.raw_bytes / IO_UNIT) as u64 - volume.metadata_units;
        volume.reserve_units = payload - 2;
    })
}

/// Three entries of one unit pass two usable units. Where the host's list names a leap second that ends the life of one, its unit is taken off and the refusal names no cause. Where it names none, all three are alive and the cause is the capacity.
#[test]
fn a_load_past_the_capacity_takes_an_entry_for_expired_by_the_hosts_list() {
    let (store, entries, _) = written(3);
    let lives = [100 * SECOND, 100 * SECOND, 3 * SECOND / 2];
    let entries: Vec<_> = (entries.iter().zip(lives))
        .map(|(entry, left)| lasting(entry, left))
        .collect();
    let cause = |leap: bool| {
        let load = |storage: &Storage<TestPlatform>, _| handed(storage, entries.clone());
        relaunch_in(
            two_units_usable,
            &store,
            &[],
            load,
            |storage, volume, control: &SimControl| {
                listed(storage, volume, leap);
                settle(volume, control);
                let refused = MetadataOutcome::Unloadable(LoadRefusal::Units);
                assert_eq!(volume.metadata_outcome(), refused);
                volume.recovery_record().warm.cause
            },
        )
    };
    assert_eq!((cause(false), cause(true)), (Some(Limit), None));
}
