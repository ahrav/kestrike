use super::cell::ops::budget;
use super::cell::owner::{
    Attach, CellRig, Cut, ENGINE_BUDGET, OpenRecord, Opened, Storages, Turn, clean_stop, open, stop,
};
use super::cell::owner_tests::{Scratch, shape};
use super::cell::sim::Sim;
use super::input::Member;
use super::plan::{restated, watermarked};
use super::rig::{Composed, Opening, made};
use crate::storage::MaintainError;
use crate::storage::test_platform::TestPlatform;

pub(super) fn member(attach_budget: usize) -> Member {
    let (_, planned, _) = shape().plan(false).unwrap();
    let largest = planned.largest_geometry().total_units();
    Member {
        retired_units: (u64::from(shape().concurrency) + 1) * largest,
        invalidate_share: (0, 1),
        replace_share: (0, 1),
        attach_budget,
        spare_slots: 0,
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
    let member = member(ENGINE_BUDGET);
    let shape = shape();
    let (_, planned, _) = shape.plan(false).unwrap();
    let largest = planned.largest_geometry().total_units();
    let made = watermarked(&shape, false, member.retired_units, 0).unwrap();
    let marks = made.config.volume().maintenance.expect("watermarks");
    let reserve = planned.volume().reserve_units;
    let floor = reserve + u64::from(shape.concurrency) * largest + member.retired_units;
    assert_eq!(made.low_units, [planned.placeable_ceiling(), floor]);
    assert_eq!(
        (marks.low_units, marks.min_free_slots, marks.retired_units),
        (floor, 1, member.retired_units)
    );
    let mut unmarked = restated(&made.config);
    unmarked.volume.maintenance = None;
    assert_eq!(unmarked.validate(), Ok(planned));
    let below = watermarked(&shape, false, largest - 1, 0).map(|made| made.low_units);
    let refused = below.unwrap_err();
    assert!(refused.starts_with("storage config: "), "{refused}");
}

struct Watch {
    made_at_observe: Option<u64>,
    over: bool,
}

impl Attach for Watch {
    fn admit(&mut self) -> Result<(), Cut> {
        Ok(())
    }

    fn observe(&mut self) {
        self.made_at_observe.get_or_insert(made());
    }

    fn turn(&mut self) -> Turn {
        match self.over {
            true => Turn::Over,
            false => Turn::Patience,
        }
    }
}

fn watched<'a>(
    rig: &mut Composed<'_, Sim<'a>>,
    dir: &std::path::Path,
    (warm, over): (bool, bool),
) -> (OpenRecord, u64) {
    let shape = shape();
    let mut watch = Watch {
        made_at_observe: None,
        over,
    };
    rig.opening(warm);
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &shape, &storages, &mut watch);
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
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
    clean_stop(rig, tenure, &mut || Ok(())).unwrap();
    (record, watch.made_at_observe.expect("an attach reading"))
}

#[test]
fn each_open_through_the_wrapper_attaches_a_watermarked_storage_made_ahead_of_the_attach_reading() {
    let shape = shape();
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, shape.bytes);
    let mut rig = Composed::over(&mut sim, &shape, member(ENGINE_BUDGET));
    let from = made();
    let (cold, at_observe) = watched(&mut rig, scratch.path(), (false, false));
    assert_eq!((cold.open, cold.fallback), (Opened::Cold, false));
    assert_eq!((at_observe, made()), (from + 1, from + 1));
    let (warm, at_observe) = watched(&mut rig, scratch.path(), (true, false));
    assert_eq!((warm.open, warm.fallback), (Opened::Warm, false));
    assert_eq!((at_observe, made()), (from + 2, from + 2));
    let (fallback, at_observe) = watched(&mut rig, scratch.path(), (true, true));
    assert_eq!((fallback.open, fallback.fallback), (Opened::Cold, true));
    assert_eq!((at_observe, made()), (from + 3, from + 4));
}

#[test]
fn the_wrapper_s_planner_and_its_attach_take_the_member_s_budget() {
    let shape = shape();
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, shape.bytes);
    assert_eq!(sim.planner().budget, ENGINE_BUDGET);
    let doubled = 2 * ENGINE_BUDGET;
    let mut rig = Composed::over(&mut sim, &shape, member(doubled));
    assert_eq!(rig.planner().budget, doubled);
    rig.opening(false);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    stop(&mut rig, tenure.unwrap_or_else(|| panic!("{record:?}"))).unwrap();
    assert_eq!(sim.budget, doubled);
}

#[test]
fn a_restart_of_a_shape_with_no_warm_guard_draws_its_session_over_one_cold_storage() {
    let small = shape();
    let unguarded = super::cell::owner::Shape {
        bytes: 5 << 40,
        ..shape()
    };
    assert_eq!(unguarded.guard(), Ok(None));
    assert!(small.guard().unwrap().is_some());
    let arena = small.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, small.bytes);
    let from = made();
    let mut rig = Composed::over(&mut sim, &unguarded, member(ENGINE_BUDGET));
    rig.opening(true);
    let drawn = rig.authority();
    assert!(
        drawn.is_ok(),
        "{:?}",
        drawn.err().map(|refused| refused.reason)
    );
    assert_eq!(made(), from + 1, "one storage, made at the draw");
    assert!(rig.authority().is_ok());
    assert_eq!(made(), from + 1);
}

super::cell::binding::head_form! {
#[test]
fn with_no_shape_named_the_composed_attach_runs_the_product_s_shape_of_each_kind_as_the_measure_command_s_does()
 {
    use super::cell::clocked::{Clocked, Clocks};
    use super::cell::owner::shut;
    use super::cell::shape::Record;
    use crate::storage::volume_fixture::facts_for;
    use crate::storage::{AttachFacts, QueueGrant};
    fn facts_of(word: &str, capacity: u64) -> Option<AttachFacts> {
        let (kind, shape) = crate::host::plan::planned_shape(word);
        let mut facts = facts_for(capacity, shape.buffer_bytes);
        facts.kind = kind;
        facts.identify.grant(QueueGrant {
            entries: 128,
            commands: 96,
            pairs: crate::storage::AttachShape::queue_pairs(kind),
            part: 262_144,
        });
        Some(facts)
    }
    let compared = |word: &str, composed: bool| {
        let mut shape = shape();
        shape.record = Record::selected(word, None).unwrap();
        assert!(shape.record.is_some(), "{word}");
        let arena = shape.cell_arena(TestPlatform::heap(4096));
        let storage = shape.storage(false).unwrap();
        let mut rig = Sim::shaped(&arena, &shape);
        rig.facts = Some(match word {
            "nvme" => |capacity| facts_of("nvme", capacity),
            "hdd" => |capacity| facts_of("hdd", capacity),
            _ => |capacity| facts_of("ebs", capacity),
        });
        let clocks = Clocks::scripted();
        match composed {
            false => {
                let mut clocked = Clocked::over(&mut rig, &clocks);
                let authority = clocked.authority().unwrap();
                let volume = clocked.try_attach(&storage, authority).unwrap();
                shut(&mut clocked, volume).unwrap();
            }
            true => {
                let member = member(ENGINE_BUDGET);
                let mut wrapped = Composed::over(&mut rig, &shape, member).clocked(Some(&clocks));
                wrapped.opening(false);
                let mut clocked = Clocked::over(&mut wrapped, &clocks);
                let authority = clocked.authority().unwrap();
                let volume = clocked.try_attach(&storage, authority).unwrap();
                shut(&mut clocked, volume).unwrap();
            }
        }
        (clocks.compared().expect("both objects"), clocks.selected())
    };
    for word in ["ebs", "nvme", "hdd"] {
        let (measured, measured_selected) = compared(word, false);
        let ((shape_run, shape_product), selected) = compared(word, true);
        assert_eq!(shape_run, shape_product, "{word}");
        assert_eq!((shape_run, shape_product), measured, "{word}");
        assert_eq!(
            (selected, measured_selected),
            (Some(true), Some(true)),
            "{word}"
        );
    }
}
}
