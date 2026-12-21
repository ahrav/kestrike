use super::*;

/// Returns the write share and the idle write room of the rig's volume under `record`.
fn shares(record: Option<&str>) -> (u32, u32) {
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let shape = shape_of(1, 64, record);
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let volume = tenure.volume();
    let shares = (volume.write_share(), volume.write_room());
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
    shares
}

#[test]
fn the_cells_composition_gives_the_fills_three_table_commands_and_the_idle_metadata_slot() {
    assert_eq!(shares(None), (3, 4));
    assert_eq!(shares(Some(&record_of(262_144, 8, 0))), (7, 8));
}
