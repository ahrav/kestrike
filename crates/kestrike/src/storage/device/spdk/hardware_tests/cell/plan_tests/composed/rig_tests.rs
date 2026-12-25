use super::cell::ops::budget;
use super::cell::owner::{ENGINE_BUDGET, Opened, Storages, open, stop};
use super::cell::owner_tests::{Scratch, shape};
use super::cell::sim::Sim;
use super::plan::{restated, watermarked};
use super::rig::{Call, Composed, Composition};
use crate::storage::MaintainError;
use crate::storage::test_platform::TestPlatform;

fn composition() -> Composition {
    let (_, planned, _) = shape().plan(false).unwrap();
    let largest = planned.largest_geometry().total_units();
    Composition {
        retired_units: (u64::from(shape().concurrency) + 1) * largest,
        attach_budget: ENGINE_BUDGET,
    }
}

#[test]
fn the_restated_configuration_validates_to_the_cell_s_plan() {
    for warm in [false, true] {
        let (_, planned, _) = shape().plan(warm).unwrap();
        assert_eq!(restated(&planned).validate(), Ok(planned), "{warm}");
    }
}

#[test]
fn the_watermarked_plan_holds_the_structural_floor_and_the_cell_s_other_values() {
    let composition = composition();
    let shape = shape();
    let (_, planned, _) = shape.plan(false).unwrap();
    let largest = planned.largest_geometry().total_units();
    let made = watermarked(&shape, false, composition.retired_units).unwrap();
    let marks = made.config.volume().maintenance.expect("watermarks");
    let reserve = planned.volume().reserve_units;
    let floor = reserve + u64::from(shape.concurrency) * largest + composition.retired_units;
    assert_eq!(made.low_units, [planned.placeable_ceiling(), floor]);
    assert_eq!(
        (marks.low_units, marks.min_free_slots, marks.retired_units),
        (floor, 1, composition.retired_units)
    );
    let mut unmarked = restated(&made.config);
    unmarked.volume.maintenance = None;
    assert_eq!(unmarked.validate(), Ok(planned));
}

#[test]
fn a_cold_open_through_the_wrapper_attaches_a_watermarked_storage_made_ahead_of_the_attach() {
    let shape = shape();
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, shape.bytes);
    let mut rig = Composed::over(&mut sim, &shape, composition());
    rig.opening(false);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold);
    let storage = tenure.volume().storage();
    assert!(std::ptr::eq(
        storage,
        rig.attached().expect("an attached storage")
    ));
    let maintained = storage.maintain(&mut budget());
    assert!(
        !matches!(maintained, Err(MaintainError::NotConfigured)),
        "{maintained:?}"
    );
    assert_eq!(
        rig.calls,
        [
            Call::Made { warm: false },
            Call::Authority,
            Call::Attach { warm: false }
        ]
    );
    stop(&mut rig, tenure).unwrap();
}
