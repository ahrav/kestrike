use super::super::super::failed_read_leaves_tests::held;
use super::super::volume_tests::{BUFFER, attach_shaped, device_granting};
use super::super::write::RunState;
use super::*;
use crate::bind::DeviceKind;

const OUT: usize = 3;

const LARGE: usize = 5;

type Sets<'s> = Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>;

fn pages_storage() -> Storage<TestPlatform> {
    storage_changed(1, |volume| {
        (volume.write_join, volume.best_fit) = (JOIN, true);
        volume.slot_count = 32;
    })
    .expect("valid")
}

fn pages<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        table_depth: 24,
        ..AttachShape::EBS
    };
    attach_shaped(storage, arena, &shape, device_granting(&shape, BUFFER)).expect("attach")
}

fn first_byte(storage: &Storage<TestPlatform>, sets: &Sets<'_>, index: usize) -> u64 {
    device_byte(storage, sets[index].0.locator()) as u64
}

#[test]
fn the_newest_run_of_pages_waits_for_a_terminal_from_three_joined_commands_out_and_no_earlier() {
    let _nvme = held(DeviceKind::Nvme);
    let (storage, arena) = (pages_storage(), arena_with(4, 20));
    let (mut volume, control) = pages(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; 10]);
    control.clear_capture();
    for at in 0..OUT {
        assert_eq!(segment(&mut volume, &arena, sets[2 * at].1, 0, 1), Ok(()));
        volume.flush_writes();
        assert_eq!(
            (accepted_writes(&control).len(), volume.waiting_runs()),
            (at + 1, 0),
            "with {at} joined commands out a page goes at its own flush"
        );
    }
    for index in [7, 8, 6] {
        assert_eq!(segment(&mut volume, &arena, sets[index].1, 0, 1), Ok(()));
        volume.flush_writes();
    }
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (OUT, 1),
        "with three out three later pages gather in one run"
    );
    held_matches_census(&volume, "the waiting run");
    control.tick(1);
    poll(&mut volume, &mut Vec::with_capacity(8));
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[OUT..],
        [(first_byte(&storage, &sets, 6), 3 * UNIT)],
        "the first terminal sends the run"
    );
}

#[test]
fn a_lone_page_goes_at_its_flush_beside_five_commands_of_two_page_records_and_sends_none_of_them() {
    let _nvme = held(DeviceKind::Nvme);
    let (storage, arena) = (pages_storage(), arena_with(4, 20));
    let (mut volume, control) = pages(&storage, &arena);
    let mut units = vec![2; LARGE];
    units.extend([1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    control.clear_capture();
    assert_eq!(segment(&mut volume, &arena, sets[LARGE].1, 0, 1), Ok(()));
    for at in 0..LARGE {
        assert_eq!(segment(&mut volume, &arena, sets[at].1, 0, 2), Ok(()));
        assert_eq!(
            accepted_writes(&control).last(),
            Some(&(first_byte(&storage, &sets, at), 2 * UNIT)),
            "record {at} is its own command at its own call"
        );
    }
    let run = &volume.runs[volume.open_runs[0] as usize];
    assert_eq!((run.state, run.members.len()), (RunState::Open, 1));
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[LARGE..],
        [(first_byte(&storage, &sets, LARGE), UNIT)],
        "five commands of larger records hold no page back"
    );
    held_matches_census(&volume, "the page beside the larger records");
}
