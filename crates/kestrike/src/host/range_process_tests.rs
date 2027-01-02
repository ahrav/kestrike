use super::{Finished, Way};
use crate::host::owners::Over;
use crate::host::range_serves::tests::{DEADLINE, World, readying, run};
use crate::host::several::{Ground, stays, unformatted};
use crate::host::several_start::Unreadied;
use crate::native::{Cause, Held, ReleaseReport, ReleaseStage, SeveralEnded, Stage, Stays};
use crate::storage::device::calls;

type Ended = SeveralEnded<Over, &'static str>;

const NO_ROOM: &str =
    " bytes that its end kept mapped find no room in the host's table, and the process ends: ";

fn ended(over: Over, stopped: bool) -> Ended {
    SeveralEnded {
        body: Ok(over),
        release: Ok(ReleaseReport::default()),
        stopped,
        unlifted: None,
        unreturned: None,
    }
}

fn in_a_child(name: &str, case: fn()) {
    let id = format!("host::range_process::tests::{name}");
    crate::exact_child::run(&id, DEADLINE, case);
}

#[test]
fn each_end_of_the_loop_names_its_way_and_a_cycle_or_an_unproven_stop_takes_its_place() {
    for (over, own) in [
        (Over::Requested, Way::Asked),
        (Over::Closed, Way::Faulted),
        (Over::Silent(1), Way::Faulted),
        (Over::Kept, Way::Faulted),
        (Over::Full, Way::Spent),
        (Over::Done, Way::Spent),
    ] {
        for (cycle, expected) in [(false, own), (true, Way::Reset)] {
            let told = "no start follows until an operator has made the reset";
            match Finished::of(ended(over, true), cycle) {
                Finished::Proven { way, line } => {
                    assert_eq!(way, expected, "{over:?}, cycle {cycle}: {line}");
                    assert_eq!(line.contains(told), cycle, "{line}");
                }
                other => panic!("{over:?}: a stop that is shown leaves no device: {other:?}"),
            }
            match Finished::of(ended(over, false), cycle) {
                Finished::Unproven { reset, line } => {
                    assert_eq!(reset, cycle, "{over:?}: {line}");
                    let named = line.contains("; an owner's store cycle ended; ");
                    assert_eq!(named, cycle, "{line}");
                    assert!(
                        !line.contains(told),
                        "the act of the process's end holds the sentence, so the reason leaves it out: {line}"
                    );
                    assert!(
                        line.ends_with("; a device is left in reach of memory"),
                        "{line}"
                    );
                }
                other => panic!("{over:?}: a stop that is not shown is no proven end: {other:?}"),
            }
        }
    }
}

#[test]
fn a_release_step_that_refused_behind_every_stop_is_named_and_keeps_the_way() {
    let held = Held {
        stage: ReleaseStage::EnvironmentFinish,
        cause: Cause::Unproven,
        ran: vec![ReleaseStage::PortStop, ReleaseStage::Undo],
    };
    let unreturned = std::io::Error::other("the pool is read-only");
    let ended = SeveralEnded {
        release: Err(Stays::Stage(held)),
        unreturned: Some(unreturned),
        ..ended(Over::Requested, true)
    };
    let line = "the owners of the drive ended: a stop was asked; its release is held at EnvironmentFinish behind \
                [PortStop, Undo]: Unproven; the start's directories in the pool stay: the pool is read-only";
    let finished = Finished::Proven {
        way: Way::Asked,
        line: line.to_owned(),
    };
    assert_eq!(Finished::of(ended, false), finished);
}

#[test]
fn a_bring_up_refused_ahead_of_the_drive_s_split_starts_no_owner_and_gives_the_start_back() {
    let name =
        "a_bring_up_refused_ahead_of_the_drive_s_split_starts_no_owner_and_gives_the_start_back";
    in_a_child(name, || {
        let mut world = World::new(6);
        world.fails = Some(Stage::Registration);
        let seen = run(&world, |_| panic!("no owner's loop turns"));
        let Finished::Proven { way, line } = &seen.finished else {
            panic!("each function is shown stopped: {:?}", seen.finished);
        };
        assert_eq!(*way, Way::Refused, "{line}");
        assert!(
            line.starts_with("the start of the owners is refused: Registration("),
            "{line}"
        );
        assert!(seen.said.is_empty(), "{:#?}", seen.said);
        world.relocked();
    });
}

#[test]
fn a_drive_that_an_owner_reads_as_gone_ends_every_owner_and_the_process_on_a_fault() {
    let name = "a_drive_that_an_owner_reads_as_gone_ends_every_owner_and_the_process_on_a_fault";
    in_a_child(name, || {
        let mut world = World::new(7);
        world.loses = Some(1);
        let seen = run(&world, |_| false);
        let Finished::Proven { way, line } = &seen.finished else {
            panic!("the controller's disable is shown: {:?}", seen.finished);
        };
        assert_eq!(
            (seen.over, &seen.held[..], *way),
            (Over::Closed, &[][..], Way::Faulted),
            "{line}: {:#?}",
            seen.said
        );
        for owner in [0, 1] {
            let named = format!("owner {owner}: incarnation ");
            let ends = |line: &&String| line.starts_with(&named) && line.contains(" ended ");
            assert_eq!(
                seen.said.iter().filter(ends).count(),
                1,
                "owner {owner}: {:#?}",
                seen.said
            );
        }
    });
}

#[test]
fn owners_planned_below_one_root_are_refused_under_the_lock_of_another_ahead_of_every_native_call()
{
    let name = "owners_planned_below_one_root_are_refused_under_the_lock_of_another_ahead_of_every_native_call";
    in_a_child(name, || {
        let (own, same, other) = (World::new(8), World::new(8), World::new(9));
        let permitted: Vec<u32> = (0..12).collect();
        let below = own.state().join("owner.0").display().to_string();
        let entry = "the mappings record another device entry under the owner lock";
        for (root, named) in [(same.state(), below.as_str()), (other.state(), entry)] {
            let Err(Unreadied::Failed(line)) = readying(&own, root, &permitted) else {
                panic!("{named}: the owners' directories stand below another root");
            };
            assert!(line.contains(named), "{named}: {line}");
            assert!(calls().is_empty(), "{named}: {:?}", calls());
        }
        for world in [&own, &same, &other] {
            world.relocked();
        }
        assert!(
            readying(&own, own.state(), &permitted).is_ok(),
            "control: the owners' own root"
        );
    });
}

#[test]
fn an_end_whose_kept_bytes_find_no_room_in_the_host_s_table_ends_the_process_and_names_the_sum() {
    let name = "an_end_whose_kept_bytes_find_no_room_in_the_host_s_table_ends_the_process_and_names_the_sum";
    in_a_child(name, || {
        let mut world = World::new(10);
        world.leaks = Some(0);
        world.holds_two_budgets_alone();
        let seen = run(&world, |now| {
            if now.served(0) > 0 && now.served(1) > 0 {
                now.stops(0);
            }
            false
        });
        let Finished::Proven { way, line } = &seen.finished else {
            panic!("each device is shown stopped: {:?}", seen.finished);
        };
        assert_eq!(
            (seen.over, &seen.held[..], *way),
            (Over::Full, &[][..], Way::Spent),
            "{line}: {:#?}",
            seen.said
        );
        let kept = |line: &String| line.starts_with("owner 0: ") && line.contains("its end kept ");
        assert!(seen.said.iter().any(kept), "{:#?}", seen.said);
        let named = |line: &&String| line.starts_with("owner 0: the ") && line.contains(NO_ROOM);
        let named: Vec<&String> = seen.said.iter().filter(named).collect();
        assert!(
            named.len() == 1 && named[0].contains("the host reports "),
            "one line names the refused sum: {:#?}",
            seen.said
        );
    });
}

#[test]
fn a_blank_drive_whose_first_owner_ends_for_good_ahead_of_its_format_ends_the_owner_that_waits_by_a_line()
 {
    let name = "a_blank_drive_whose_first_owner_ends_for_good_ahead_of_its_format_ends_the_owner_that_waits_by_a_line";
    in_a_child(name, || {
        let mut world = World::new(12);
        world.shuts = Some(0);
        let ended = std::cell::Cell::new(None::<std::time::Instant>);
        let seen = run(&world, |now| {
            if now.says("owner 0: ended ") && ended.get().is_none() {
                ended.set(Some(std::time::Instant::now()));
            }
            (ended.get()).is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(8))
        });
        let named = unformatted(1);
        let lines = seen.said.iter().filter(|line| **line == named).count();
        assert_eq!(
            (seen.over, &seen.held[..], lines),
            (Over::Done, &[][..], 1),
            "{:#?}",
            seen.said
        );
        let Finished::Proven { way, line } = &seen.finished else {
            panic!("no device was left: {:?}", seen.finished);
        };
        assert_eq!(
            *way,
            Way::Reset,
            "the first owner's store read ended its cycle: {line}"
        );
    });
}

#[test]
fn a_held_end_on_a_host_of_exactly_two_budgets_asks_for_no_room_and_its_neighbour_serves_on() {
    let name =
        "a_held_end_on_a_host_of_exactly_two_budgets_asks_for_no_room_and_its_neighbour_serves_on";
    in_a_child(name, || {
        let mut world = World::new(13);
        world.deaf = Some(1);
        world.holds_two_budgets_alone();
        let beside = std::cell::Cell::new(None);
        let seen = run(&world, |now| {
            if now.served(0) > 0 && now.served(1) > 0 {
                now.stops(1);
            }
            let held = stays(1, 2, true, Ground::Iommu);
            if now.says(&held) && beside.get().is_none() {
                beside.set(Some(now.served(0)));
            }
            beside.get().is_some_and(|at| now.served(0) >= at + 2)
        });
        assert_eq!(
            (seen.over, &seen.held[..]),
            (Over::Requested, &[1][..]),
            "{:#?}",
            seen.said
        );
        let full = seen.said.iter().any(|line| line.contains(NO_ROOM));
        assert!(!full, "{:#?}", seen.said);
    });
}

#[test]
fn behind_a_lost_port_an_owner_s_end_that_keeps_bytes_asks_for_no_room_on_a_full_host() {
    let name = "behind_a_lost_port_an_owner_s_end_that_keeps_bytes_asks_for_no_room_on_a_full_host";
    in_a_child(name, || {
        let mut world = World::new(20);
        (world.deaf, world.leaks) = (Some(1), Some(0));
        world.holds_two_budgets_alone();
        let held = stays(1, 2, true, Ground::Iommu);
        let seen = run(&world, |now| {
            if now.says(&held) {
                now.stops(0);
            } else if now.served(0) > 0 && now.served(1) > 0 {
                now.stops(1);
            }
            false
        });
        assert_eq!(
            (seen.over, &seen.held[..]),
            (Over::Done, &[1][..]),
            "{:#?}",
            seen.said
        );
        let kept = |line: &String| line.starts_with("owner 0: ") && line.contains("its end kept ");
        assert!(seen.said.iter().any(kept), "{:#?}", seen.said);
        let full = seen.said.iter().any(|line| line.contains(NO_ROOM));
        assert!(!full, "{:#?}", seen.said);
    });
}
