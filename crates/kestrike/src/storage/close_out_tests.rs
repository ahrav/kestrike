use super::budget::WorkBudget;
use super::close_out::{CLOSE_PASSES, CLOSE_STEP, CloseOut, CloseRefusal};
use super::closing::CloseBlockers;
use super::finalize::{Finalization, FinalizeCursor, FinalizeError, Phase, Progress};
use super::os::OsCode;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config, storage_from};
use super::test_platform::{Fail, Op, TestPlatform};
use super::{IO_UNIT, StorageConfig};

fn config(slots: usize) -> StorageConfig {
    StorageConfig {
        engine_budget: 1 << 32,
        volume: crate::storage::test_volume((slots + 1) * IO_UNIT, slots),
        ..storage_config(slots)
    }
}

/// The storage owns two mappings: the root and the control mapping.
fn storage(slots: usize) -> Storage<TestPlatform> {
    let config = config(slots).validate().unwrap();
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize(&config, &placement, TestPlatform::heap(PAGE)).unwrap()
}

/// `close_out` continues after slot inspection exhausts the first budget.
#[test]
fn a_slot_table_longer_than_a_step_s_budget_drains_with_every_mapping_unmapped() {
    let mut storage = storage(CLOSE_STEP + 1);
    let log = storage.platform.log();
    let mut mapped = log.mapped();
    assert_eq!(mapped.len(), 2, "the root and the control mapping");
    assert_eq!(
        self::storage(CLOSE_STEP + 1).finalize(&mut WorkBudget::new(CLOSE_STEP)),
        Err(FinalizeError::BudgetExhausted),
        "one budget ends inside a twin's inspection"
    );
    assert_eq!(storage.close_out(), Ok(()));
    assert_eq!(storage.phase(), Phase::Drained);
    mapped.reverse();
    assert_eq!(log.ranges(Op::Unmap), mapped, "each mapping unmapped once");
    assert_eq!(log.live(), 0);
}

/// `CloseOut::step` preserves the hindered-pass allowance when a call exhausts its budget.
#[test]
fn calls_that_end_on_their_budget_count_toward_no_bound_of_hindered_passes() {
    let keys = [1_usize << 16];
    let index = index_config(&keys, (1, 1), 1);
    let mut storage = storage_from(&config(1 << 16), &index, TestPlatform::heap(PAGE));
    let mut close = CloseOut::under(1 << 10);
    let (mut service, mut steps) = (0, 0);
    let drained = loop {
        service += usize::from(storage.finalize == FinalizeCursor::start());
        steps += 1;
        match close.step(&mut storage) {
            Ok(false) if steps < 1 << 12 => {}
            ended => break ended,
        }
    };
    assert_eq!(drained, Ok(true), "after {steps} steps");
    assert!(service > CLOSE_PASSES + 1, "{service} service steps");
    assert_eq!(storage.platform.log().live(), 0);
}

#[test]
fn a_budget_below_the_slot_service_s_minimum_ends_the_close_unpaid_with_every_mapping_kept() {
    let mut storage = storage(4);
    assert!(storage.service_minimum() > 8);
    let mut close = CloseOut::under(8);
    assert_eq!(close.step(&mut storage), Err(CloseRefusal::Unpaid));
    assert_eq!(close.step(&mut storage), Err(CloseRefusal::Unpaid));
    assert_eq!(storage.phase(), Phase::Live);
    assert_eq!(storage.platform.log().live(), 2);
}

#[test]
fn a_close_over_a_poisoned_pool_gate_ends_held_with_the_storage_s_bytes_mapped_and_counted() {
    let mut storage = storage(4);
    let log = storage.platform.log();
    std::thread::scope(|scope| {
        let poisoner = scope.spawn(|| {
            let _held = storage.live_pool().unwrap().lock().unwrap();
            panic!("poison the gate");
        });
        assert!(poisoner.join().is_err());
    });
    let poisoned = CloseBlockers {
        poisoned_gates: 1,
        ..CloseBlockers::default()
    };
    assert_eq!(storage.close_out(), Err(CloseRefusal::Held(poisoned)));
    assert_eq!(log.ranges(Op::Unmap), []);
    let mapped: usize = log.mapped().iter().map(|(_, len)| len).sum();
    assert!(mapped > 0);
    assert_eq!(storage.mapped_bytes(), mapped);
}

#[test]
fn a_close_whose_first_unmap_the_kernel_refuses_counts_the_retained_extent_alone() {
    let mut storage = storage(4);
    let log = storage.platform.log();
    storage.platform.fail_at(Fail {
        op: Op::Unmap,
        ordinal: 1,
        code: OsCode(16),
        region: None,
    });
    let (_, control) = log.mapped()[1];
    let kept = Finalization::Closing(Progress {
        released: 1,
        retained: 1,
        remaining: 0,
    });
    assert_eq!(storage.close_out(), Err(CloseRefusal::Stopped(kept)));
    assert_eq!(storage.mapped_bytes(), control);
    assert_eq!((log.live(), log.live_bytes()), (1, control));
}
