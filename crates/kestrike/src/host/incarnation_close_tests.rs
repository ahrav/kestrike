use super::{Drive, Opening, World, incarnation_over};
use crate::host::Exit;
use crate::host::link::Link;
use crate::storage::test_platform::Op;
use crate::storage::warm_sim::{log_of, storage};
use crate::storage::{SlotIndex, SlotState};

#[test]
fn a_planned_stop_of_a_served_tenure_leaves_a_storage_that_closes_with_every_mapping_unmapped() {
    let (world, link) = (World::warm(false), Link::default());
    let mut storage = storage(1);
    let log = log_of(&storage);
    let ran = incarnation_over(&world, &link, Drive::plain(), &storage);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(ending.exit, Exit::Stopped);
    assert_eq!(ran.events, ["told", "turn", "stop", "lane"]);
    let resident = (0..64)
        .filter(|slot| {
            let state = storage.slot_state(SlotIndex(*slot));
            state.is_some_and(|(state, _)| state == SlotState::Resident)
        })
        .count();
    assert!(resident > 0, "the warm load's slots stand at the close");
    let mut mapped = log.mapped();
    assert_eq!(mapped.len(), 3, "the root, the control and the index");
    assert_eq!(storage.close_out(), Ok(()));
    mapped.reverse();
    assert_eq!(log.ranges(Op::Unmap), mapped, "one unmap a mapping");
    assert_eq!(log.live(), 0);
}
