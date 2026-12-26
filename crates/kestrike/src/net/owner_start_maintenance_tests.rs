//! PUT admission requires maintenance watermarks and either funded maintenance work or a declared
//! caller-maintainer.

use super::link::{Faults, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig, OwnerError, OwnerReport};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, drive, entries, key, payload, pool};
use super::parked::{PLANT, Plant};
use super::put::PutConfig;
use super::put_tests::{PUTLESS, start_or_retry};
use crate::storage::owner_fixture::{Device, TestPlatform, arena, publish, storage_watched};
use crate::storage::{EngineBudget, MaintainError, Storage, WorkBudget};

fn fixture(watermarked: bool) -> Storage<TestPlatform> {
    storage_watched(|marks| watermarked.then_some(marks))
}

const UNFUNDED: OwnerConfig = OwnerConfig {
    maintain_work: 0,
    ..OWNER
};

const DECLARED: OwnerConfig = OwnerConfig {
    caller_maintains: true,
    ..UNFUNDED
};

fn refuses_each_row() {
    let unpaid = OwnerConfig {
        maintain_work: 0,
        ..PUTLESS
    };
    let both = OwnerConfig {
        caller_maintains: true,
        ..OWNER
    };
    let rows = [
        (
            "PUTs, no watermarks",
            false,
            OWNER,
            Err(OwnerError::NoWatermarks),
        ),
        (
            "PUTs, no watermarks, a declared caller",
            false,
            DECLARED,
            Err(OwnerError::NoWatermarks),
        ),
        ("no PUTs, no watermarks", false, PUTLESS, Ok(())),
        (
            "PUTs, zero work, no declared caller",
            true,
            UNFUNDED,
            Err(OwnerError::NoMaintainer),
        ),
        ("PUTs, zero work, a declared caller", true, DECLARED, Ok(())),
        (
            "no PUTs, zero work, no declared caller",
            true,
            unpaid,
            Ok(()),
        ),
        ("PUTs, funded work", true, OWNER, Ok(())),
        ("PUTs, funded work, a declared caller", true, both, Ok(())),
    ];
    for (name, watermarked, config, expected) in rows {
        let started = start_or_retry(&fixture(watermarked), config);
        assert_eq!(started, expected, "{name}: {started:?}");
    }
}

#[test]
fn an_owner_with_puts_refuses_storage_without_watermarks_and_zero_work_without_a_declared_caller() {
    refuses_each_row();
}

/// `Planted` resets the thread's `PLANT` to `Plant::None` even when the control unwinds.
struct Planted;

impl Drop for Planted {
    fn drop(&mut self) {
        PLANT.with(|plant| plant.set(Plant::None));
    }
}

fn planted() -> Planted {
    PLANT.with(|plant| plant.set(Plant::MaintenanceUnchecked));
    Planted
}

/// `Plant::MaintenanceUnchecked` admits PUTs on storage without watermarks, so the first row gets `Ok(())`
/// instead of `Err(OwnerError::NoWatermarks)`.
#[test]
#[should_panic(expected = "PUTs, no watermarks: Ok(())")]
fn negative_control_a_start_without_the_maintenance_checks_fails_the_rows_at_the_storage_without_watermarks()
 {
    let _planted = planted();
    refuses_each_row();
}

#[test]
fn the_maintenance_checks_run_behind_the_maintenance_minimum_and_ahead_of_the_batch() {
    let short = OwnerConfig {
        maintain_work: 1,
        ..OWNER
    };
    let minimum = fixture(false).maintain_minimum();
    assert_eq!(
        start_or_retry(&fixture(false), short),
        Err(OwnerError::Maintenance { minimum })
    );
    let unbatched = |config| OwnerConfig { batch: 1, ..config };
    for (watermarked, config, expected) in [
        (false, UNFUNDED, OwnerError::NoWatermarks),
        (true, UNFUNDED, OwnerError::NoMaintainer),
        (true, OWNER, OwnerError::Batch),
    ] {
        let started = start_or_retry(&fixture(watermarked), unbatched(config));
        assert_eq!(started, Err(expected), "watermarks {watermarked}");
    }
    let unreserved = OwnerConfig {
        get_reserve: 0,
        ..UNFUNDED
    };
    assert_eq!(
        start_or_retry(&fixture(false), unreserved),
        Err(OwnerError::GetReserve)
    );
    let wide = OwnerConfig {
        request_slots: 7,
        ..UNFUNDED
    };
    let started = start_or_retry(&fixture(false), wide);
    assert!(
        matches!(
            started,
            Err(OwnerError::Capacity {
                slots: 7,
                puts: 2,
                ..
            })
        ),
        "{started:?}"
    );
}

const TURNS: u64 = 400;

fn retired_behind_the_turns(
    storage: &Storage<TestPlatform>,
    config: OwnerConfig,
) -> (OwnerReport, usize) {
    let retired = || {
        let ledger = storage.pool_report().and_then(|report| report.ledger);
        ledger.expect("a live pool").slots.retired
    };
    let (buffers, receive) = (arena(8), pool());
    let mut device = Device::new(storage, &buffers);
    publish(storage, &mut device, &key(1), 0, &payload(900, 31));
    let Device { volume, control } = device;
    let cache = storage.issue_cache().expect("the storage's cache");
    let registration = cache.register().expect("a registration");
    let entries = entries();
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries[..1],
        epoch: 1,
        put: &[],
    };
    let (_client_end, owner_end, net) = network(64, 8384, 30, [Faults::default(); 2]);
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let transport = Mux::new(vec![owner_end]);
    let mut budget = EngineBudget::new(1 << 26);
    let started = Owner::start(config, bundle, keys, transport, &receive, &mut budget);
    let mut owner = started
        .map_err(|refused| refused.error)
        .expect("a started owner");
    let removed = owner.invalidate(&key(1), 4, &mut WorkBudget::new(1 << 12));
    assert!(removed.is_ok(), "{removed:?}");
    assert_eq!(retired(), 1, "premise: the INVALIDATE retired the slot");
    drive(&mut [], &mut owner, &control, &[net], 0, TURNS, |_| false);
    (owner.report(), retired())
}

/// With watermarks and funded maintenance, the owner reclaims the retired slot within [`TURNS`] turns. Under
/// `Plant::MaintenanceUnchecked`, the slot stays retired for an owner over storage without watermarks, whose
/// maintenance calls end `NotConfigured`, and for an owner with zero work, which makes no call.
#[test]
fn the_turns_return_a_retired_slot_under_watermarks_and_funded_work_and_none_behind_the_planted_start()
 {
    let (report, retired) = retired_behind_the_turns(&fixture(true), OWNER);
    assert_eq!(retired, 0, "{report:?}");
    assert!(
        report.maintained > 0 && report.maintenance_refused == 0,
        "{report:?}"
    );
    let _planted = planted();
    let (report, retired) = retired_behind_the_turns(&fixture(false), OWNER);
    assert_eq!(retired, 1, "{report:?}");
    assert_eq!(
        (report.maintained, report.last_maintenance_refusal),
        (0, Some(MaintainError::NotConfigured)),
        "{report:?}"
    );
    assert_eq!(report.maintenance_refused, TURNS, "{report:?}");
    let (report, retired) = retired_behind_the_turns(&fixture(true), UNFUNDED);
    assert_eq!(retired, 1, "{report:?}");
    assert_eq!(
        (report.maintained, report.maintenance_refused),
        (0, 0),
        "{report:?}"
    );
}
