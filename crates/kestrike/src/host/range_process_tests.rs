use super::{Finished, Way};
use crate::host::owners::Over;
use crate::host::range_serves::tests::{DEADLINE, World, run};
use crate::native::{Cause, Held, ReleaseReport, ReleaseStage, SeveralEnded, Stage, Stays};

type Ended = SeveralEnded<Over, &'static str>;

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
                    assert_eq!(line.contains(told), cycle, "{line}");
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
