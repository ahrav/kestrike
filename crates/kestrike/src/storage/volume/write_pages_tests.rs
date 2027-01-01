use super::super::super::failed_read_leaves_tests::held;
use super::super::volume_tests::{BUFFER, attach_shaped, device_granting};
use super::super::write::RunState;
use super::*;
use crate::bind::DeviceKind;
use crate::storage::volume_fixture::pools_with;

const LARGE: usize = 5;

type Sets<'s> = Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>;

fn pages_storage(pages_out: u32) -> Storage<TestPlatform> {
    pages_storage_to(JOIN, pages_out)
}

fn pages_storage_to(join: u32, pages_out: u32) -> Storage<TestPlatform> {
    storage_changed(1, |volume| {
        (volume.write_join, volume.best_fit) = (join, true);
        volume.pages_out = pages_out;
        volume.slot_count = 32;
    })
    .expect("valid")
}

fn pages<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    pages_to(storage, arena, BUFFER)
}

fn pages_to<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    transfer: u32,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        table_depth: 24,
        ..AttachShape::EBS
    };
    attach_shaped(storage, arena, &shape, device_granting(&shape, transfer)).expect("attach")
}

fn first_byte(storage: &Storage<TestPlatform>, sets: &Sets<'_>, index: usize) -> u64 {
    device_byte(storage, sets[index].0.locator()) as u64
}

#[test]
fn the_newest_run_of_pages_waits_for_a_terminal_from_its_share_of_joined_commands_out_and_no_earlier()
 {
    for (asked, out) in [(0, 3), (1, 1), (2, 2), (3, 3), (9, 3)] {
        let _nvme = held(DeviceKind::Nvme);
        let (storage, arena) = (pages_storage(asked), arena_with(4, 20));
        let (mut volume, control) = pages(&storage, &arena);
        volume.begin_write_turn(8, 100);
        volume.expect_company(super::super::write::Company::Waits);
        let sets = adjacent(&storage, &mut volume, &[1; 10]);
        control.clear_capture();
        for at in 0..out {
            assert_eq!(segment(&mut volume, &arena, sets[2 * at].1, 0, 1), Ok(()));
            volume.flush_writes();
            assert_eq!(
                (accepted_writes(&control).len(), volume.waiting_runs()),
                (at + 1, 0),
                "asked {asked}: with {at} joined commands out a page goes at its own flush"
            );
        }
        for index in [7, 8, 6] {
            assert_eq!(segment(&mut volume, &arena, sets[index].1, 0, 1), Ok(()));
            volume.flush_writes();
        }
        assert_eq!(
            (accepted_writes(&control).len(), volume.waiting_runs()),
            (out, 1),
            "asked {asked}: with {out} out three later pages gather in one run"
        );
        held_matches_census(&volume, "the waiting run");
        control.tick(1);
        poll(&mut volume, &mut Vec::with_capacity(8));
        volume.flush_writes();
        assert_eq!(
            accepted_writes(&control)[out..],
            [(first_byte(&storage, &sets, 6), 3 * UNIT)],
            "asked {asked}: the first terminal sends the run"
        );
    }
}

#[test]
fn a_run_behind_its_owner_s_part_goes_at_four_pages_or_at_25_us_and_behind_three_out_it_stays() {
    let _nvme = held(DeviceKind::Nvme);
    const LONG: u32 = 2 * JOIN;
    let platform = TestPlatform::heap(4096);
    let arena = pools_with(platform, (4, LONG), (20, LONG), 4096, 0);
    let storage = pages_storage_to(LONG, 1);
    let (mut volume, control) = pages_to(&storage, &arena, LONG);
    let sets = adjacent(&storage, &mut volume, &[1; 14]);
    let mut page = |at_us: u64, index: Option<usize>| {
        volume.begin_write_turn(8, at_us);
        if let Some(index) = index {
            assert_eq!(segment(&mut volume, &arena, sets[index].1, 0, 1), Ok(()));
        }
        volume.flush_writes();
        (accepted_writes(&control).len(), volume.waiting_runs())
    };
    control.clear_capture();
    assert_eq!(page(100, Some(0)), (1, 0), "nothing of the owner is out");
    assert_eq!(page(100, Some(2)), (1, 1), "its part is one");
    assert_eq!(page(124, None), (1, 1), "24 us old, one page");
    assert_eq!(page(125, None), (2, 0), "25 us old");
    for (index, seen) in [(4, (2, 1)), (5, (2, 1)), (6, (2, 1)), (7, (3, 0))] {
        assert_eq!(page(200, Some(index)), seen, "page {index} of four");
    }
    for index in 9..14 {
        assert_eq!(page(300, Some(index)), (3, 1), "three are out");
    }
    assert_eq!(page(400, None), (3, 1), "three are out, 100 us later");
    held_matches_census(&volume, "the run behind three");
}

#[test]
fn a_lone_page_goes_at_its_flush_beside_five_commands_of_two_page_records_and_sends_none_of_them() {
    let _nvme = held(DeviceKind::Nvme);
    let (storage, arena) = (pages_storage(0), arena_with(4, 20));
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

/// A record of two pages does not join, so its command leaves in the call that offers it, on a reading of its own: a window that ends behind the turn's deadline sample refuses it.
#[test]
fn a_record_of_two_pages_offered_at_the_window_s_end_sends_no_command() {
    let _nvme = held(DeviceKind::Nvme);
    let (storage, arena) = (pages_storage(0), arena_with(4, 20));
    let (mut volume, control) = pages(&storage, &arena);
    let time = Rc::new(Cell::new(0));
    volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    let sets = adjacent(&storage, &mut volume, &[2, 2]);
    let end = (volume.authority.machine.window_end()).expect("the window has an end");
    time.set(end - 1);
    volume.poll_terminals(0, &Vec::with_capacity(8));
    control.clear_capture();
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 2), Ok(()));
    time.set(end);
    assert_eq!(
        segment(&mut volume, &arena, sets[1].1, 0, 2),
        Err(Refusal::Closed)
    );
    assert_eq!(
        accepted_writes(&control),
        [(first_byte(&storage, &sets, 0), 2 * UNIT)],
        "the command offered inside the window alone"
    );
}
