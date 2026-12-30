use super::super::disk::{Disk, QuiesceStatus};
use super::disk::{PICKS_PER_REMOVAL_READ, SCRIPTED_QPAIR, SpdkDisk};
use super::disk_tests::{Call, Kind, SCRIPT, Scripted, calls, live_rings, post, ready_masks};
use super::pairs_tests::{driver, limits_of, named_from, pick, submit_at};
use crate::native::Unregistered;
use crate::storage::ControllerEvent;

const PAGE: usize = 4096;
const ENTRIES: u32 = 8;

fn posting(case: &str, pages: &mut [u8]) -> SpdkDisk<'static, Scripted> {
    let limits = limits_of(ENTRIES, 10, 2);
    let disk = driver(&format!("scripted:empty-ring-{case}"), limits, 2, pages);
    SCRIPT.with_borrow_mut(|script| script.posts = true);
    disk
}

fn one_out_on_each(case: &str, pages: &mut [u8]) -> SpdkDisk<'static, Scripted> {
    let mut disk = posting(case, pages);
    for (token, unit) in [(0, 0), (1, 8)] {
        assert_eq!(
            submit_at(&mut disk, Kind::Read, (token, unit), pages),
            Ok(())
        );
    }
    let mark = calls().len();
    assert_eq!(disk.ring(), 2);
    assert_eq!(named_from(Call::Poll, mark), [0, 1]);
    disk
}

fn seen(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> (Vec<u64>, Vec<usize>, bool) {
    let mark = calls().len();
    let picked = pick(disk, room);
    (picked, named_from(Call::Poll, mark), disk.drained())
}

#[test]
fn a_completion_on_one_pair_alone_is_taken_in_the_pick_in_which_it_stands() {
    for (on, room, turned) in [
        (1, 8, 0),
        (1, 8, 1),
        (1, 1, 0),
        (1, 1, 1),
        (0, 8, 0),
        (0, 1, 1),
    ] {
        let mut pages = vec![0u8; 2 * PAGE];
        let case = format!("alone-{on}-{room}-{turned}");
        let mut disk = one_out_on_each(&case, &mut pages);
        for _ in 0..turned {
            assert_eq!(seen(&mut disk, room), (vec![], vec![], true), "{case}");
        }
        post(SCRIPTED_QPAIR + on, 1);
        assert_eq!(
            seen(&mut disk, room),
            (vec![on as u64], vec![on], room > 1),
            "{case}: the pair with nothing posted is passed over"
        );
        post(SCRIPTED_QPAIR + 1 - on, 1);
        assert_eq!(
            seen(&mut disk, room),
            (vec![1 - on as u64], vec![1 - on], room > 1),
            "{case}"
        );
    }
}

#[test]
fn a_pick_whose_room_the_first_pair_spends_leaves_the_second_pair_s_completion_to_the_next() {
    let mut pages = vec![0u8; 2 * PAGE];
    let mut disk = one_out_on_each("room", &mut pages);
    post(SCRIPTED_QPAIR, 1);
    post(SCRIPTED_QPAIR + 1, 1);
    let (first, polled, drained) = seen(&mut disk, 1);
    assert_eq!((first.len(), polled.len(), drained), (1, 1, false));
    let (second, other, _) = seen(&mut disk, 1);
    assert_eq!((second.len(), other.len()), (1, 1));
    assert_ne!(polled, other, "each pair is polled once");
    assert_ne!(first, second, "each token is reported once");
    let mut disk = one_out_on_each("both", &mut pages);
    post(SCRIPTED_QPAIR, 1);
    post(SCRIPTED_QPAIR + 1, 1);
    let (mut both, polled, drained) = seen(&mut disk, 8);
    both.sort_unstable();
    assert_eq!((both, polled.len(), drained), (vec![0, 1], 2, true));
}

#[test]
fn a_lost_controller_is_seen_in_the_pick_whichever_pair_is_empty() {
    for turned in [0, 1] {
        for posted in [Some(0), Some(1), None] {
            let mut pages = vec![0u8; 2 * PAGE];
            let case = format!("lost-{turned}-{posted:?}");
            let mut disk = one_out_on_each(&case, &mut pages);
            for _ in 0..turned {
                assert!(seen(&mut disk, 8).0.is_empty(), "{case}");
            }
            if let Some(pair) = posted {
                post(SCRIPTED_QPAIR + pair, 1);
            }
            SCRIPT.with_borrow_mut(|script| {
                script.failed.extend(posted.is_none().then_some(true));
                script.poll.push_back((-libc::ENXIO, false));
            });
            let (picked, polled, drained) = seen(&mut disk, 8);
            assert_eq!(
                (picked, polled.len(), drained),
                (vec![], 1, false),
                "{case}"
            );
            assert!(disk.lost(), "{case}");
            assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
            assert_eq!(seen(&mut disk, 8), (vec![], vec![], false), "{case}");
        }
    }
}

#[test]
fn a_pair_with_an_unsent_command_is_polled_though_its_ring_is_empty() {
    let mut pages = vec![0u8; 2 * PAGE];
    let mut disk = posting("unsent", &mut pages);
    assert_eq!(submit_at(&mut disk, Kind::Read, (0, 0), &mut pages), Ok(()));
    assert_eq!(seen(&mut disk, 8), (vec![], vec![0], true));
    assert_eq!(seen(&mut disk, 8), (vec![], vec![], true));
    assert_eq!(submit_at(&mut disk, Kind::Read, (1, 8), &mut pages), Ok(()));
    assert_eq!(seen(&mut disk, 8), (vec![], vec![1], true));
    assert_eq!(seen(&mut disk, 8), (vec![], vec![], true));
}

#[test]
fn the_pick_that_reads_the_removal_flag_polls_each_pair_with_a_command_out() {
    let mut pages = vec![0u8; 2 * PAGE];
    let mut disk = one_out_on_each("whole", &mut pages);
    for round in 0..2 {
        for _ in 1..PICKS_PER_REMOVAL_READ {
            assert_eq!(seen(&mut disk, 8), (vec![], vec![], true));
        }
        let mark = calls().len();
        assert!(pick(&mut disk, 8).is_empty());
        let mut polled = named_from(Call::Poll, mark);
        polled.sort_unstable();
        assert_eq!(polled, [0, 1], "round {round}");
        assert!(calls()[mark..].contains(&Call::Requested), "round {round}");
    }
}

#[test]
fn a_pair_s_completions_are_each_taken_as_they_are_posted_three_times_around_its_ring() {
    let mut pages = vec![0u8; 2 * PAGE];
    let mut disk = one_out_on_each("around", &mut pages);
    for turn in 0..3 * ENTRIES {
        post(SCRIPTED_QPAIR + 1, 1);
        assert_eq!(seen(&mut disk, 8), (vec![1], vec![1], true), "turn {turn}");
        assert_eq!(submit_at(&mut disk, Kind::Read, (1, 8), &mut pages), Ok(()));
        assert_eq!(disk.ring(), 1, "turn {turn}");
        assert_eq!(seen(&mut disk, 8), (vec![], vec![], true), "turn {turn}");
    }
}

#[test]
fn a_pick_that_passes_over_a_pair_reads_the_failure_flag_once_and_an_idle_pick_reads_it_never() {
    let mut pages = vec![0u8; 2 * PAGE];
    let mut disk = one_out_on_each("flag", &mut pages);
    let read = |disk: &mut SpdkDisk<'_, Scripted>| {
        let mark = calls().len();
        pick(disk, 8);
        let made = calls();
        made[mark..]
            .iter()
            .filter(|&&call| call == Call::Failed)
            .count()
    };
    assert_eq!(
        [read(&mut disk), read(&mut disk)],
        [1, 1],
        "both pairs are passed over"
    );
    post(SCRIPTED_QPAIR + 1, 1);
    assert_eq!(
        read(&mut disk),
        2,
        "one read certifies the poll, one stands for the pair passed over"
    );
    post(SCRIPTED_QPAIR, 1);
    assert_eq!(read(&mut disk), 1, "the last command's poll is certified");
    assert_eq!(read(&mut disk), 0, "no command is out");
}

#[test]
fn a_driver_s_rings_outlive_every_end_but_its_detach() {
    let mut pages = vec![0u8; 2 * PAGE];
    let held = live_rings();
    let mut unproven = one_out_on_each("ends-unproven", &mut pages);
    let enabled = std::iter::repeat_n(ready_masks(), 4);
    SCRIPT.with_borrow_mut(|script| script.registers.extend(enabled));
    for _ in 0..3 {
        assert_eq!(unproven.quiesce(), QuiesceStatus::Pending);
    }
    drop(unproven);
    assert_eq!(live_rings(), held + 2, "the controller may still post");
    drop(one_out_on_each("ends-running", &mut pages));
    assert_eq!(live_rings(), held + 4, "a dropped running driver");
    let mut disk = one_out_on_each("ends-detached", &mut pages);
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(live_rings(), held + 6, "a proven stop alone frees none");
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
    let disk = disk.detach(&Unregistered::scripted()).unwrap_err();
    assert_eq!(live_rings(), held + 6, "a refused detach");
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
    assert_eq!(
        live_rings(),
        held + 4,
        "the detach frees its own driver's two"
    );
}
