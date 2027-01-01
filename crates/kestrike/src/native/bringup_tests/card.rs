//! Release retains memory until the scripted function resets, because the function keeps writing while its bus-master enable reads clear.

use super::super::ena_reset::DEV_RESET;
use super::super::ena_reset::tests::Act;
use super::*;

fn started(
    process: &mut Process,
    fail: Option<Stage>,
    lines: Option<&Handoff>,
) -> Ended<(), Refused> {
    process.script.physical.set(true);
    let (ended, _) = process.start_writing(fail, None, &admitting(), lines, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    ended
}

const BEHIND_THE_PROBE: [Option<Stage>; 15] = [
    Some(Stage::Registration),
    Some(Stage::CallerAttach),
    Some(Stage::PortAttach),
    Some(Stage::Map),
    Some(Stage::Verify),
    Some(Stage::CallerCheck),
    Some(Stage::View),
    Some(Stage::HeaderPool),
    Some(Stage::PayloadPool),
    Some(Stage::ReceivePool),
    Some(Stage::PortStart),
    Some(Stage::Stations),
    Some(Stage::Wire),
    Some(Stage::Burst),
    None,
];

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn no_release_gives_memory_back_ahead_of_the_function_s_own_reset() {
    for stage in BEHIND_THE_PROBE {
        let mut process = Process::new();
        let ended = started(&mut process, stage, None);
        ended.release.expect("the release ran to its end");
        let card = &process.script.card;
        assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
        assert!(!card.writes(), "{stage:?}: the function still writes");
        assert_eq!(process.unmaps(), 1, "{stage:?}: the arena unmaps once");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn no_release_gives_memory_back_behind_deletes_that_went_unanswered() {
    for stage in [Some(Stage::Stations), Some(Stage::Burst), None] {
        let mut process = Process::new();
        process.script.card.deletes.set(false);
        let ended = started(&mut process, stage, None);
        ended.release.expect("the release ran to its end");
        let card = &process.script.card;
        assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
        assert!(!card.writes(), "{stage:?}: the function still writes");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_reset_that_is_not_shown_keeps_the_memory_and_names_the_next_act() {
    for stage in BEHIND_THE_PROBE {
        let mut process = Process::new();
        process.script.card.resets.set(false);
        let kept = Kept::default();
        let lines = Handoff::over(kept.clone(), "unshown-reset", 16, 4096).unwrap();
        let held = started(&mut process, stage, Some(&lines)).release;
        let held = held.expect_err("the release is held");
        assert_eq!(
            (held.stage, held.cause),
            (ReleaseStage::PortStop, Cause::Unproven),
            "{stage:?}"
        );
        assert_eq!(process.unmaps(), 0, "{stage:?}: no unmap call");
        assert_eq!(process.mapped(), 1, "{stage:?}: the arena stays mapped");
        assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0), "{stage:?}");
        let line = kept.text();
        for words in [
            "no stop is shown of the function at ",
            "reset in progress stayed clear in DEV_STS for 100ms",
            "send it no signal, and ask for a reboot of the host by a platform reset",
        ] {
            assert_eq!(line.matches(words).count(), 1, "{stage:?}: {line}");
        }
    }
}

/// The three refusals of a start that claimed its network function, as a
/// hosted start does, each over a process that `prepare` set up ahead of
/// the claim and whose function's reset cannot be shown. The release is
/// held at the port's stop as unproven, behind the caller's stop alone on
/// the arm whose caller attached and behind its one ask of the claim's
/// stop, which is shown: the function's bus mastering reads off. Nothing
/// was given back: the card records no stage, the script was called for
/// nothing behind the ask, the arena made no unmap call and stays mapped,
/// and no teardown watchdog was armed. The supervisor was asked nothing, so
/// the start's caller reads the hold. `writes` is what the card's control
/// register took.
fn a_claimed_start_is_held_with_nothing_given_back(prepare: impl Fn(&Process), writes: &[Act]) {
    let arms = [
        (Stage::Registration, &[][..]),
        (Stage::CallerAttach, &[]),
        (Stage::PortAttach, &[ReleaseStage::CallerStop]),
    ];
    for (stage, ran) in arms {
        let mut process = Process::new();
        prepare(&process);
        Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
            .expect("the scripted function is claimed");
        let (left, called, process) = left_behind_the_probe(process, Some(stage), None);
        let held = Left {
            mastering: false,
            release: Err(Held {
                stage: ReleaseStage::PortStop,
                cause: Cause::Unproven,
                ran: ran.to_vec(),
            }),
        };
        assert_eq!(left, held, "{stage:?}");
        let stops = ran.iter().copied();
        let through: Vec<_> = stops.clone().map(Step::Down).chain([Step::Ask]).collect();
        assert_eq!(called, through, "{stage:?}: nothing behind the ask");
        let card = &process.script.card;
        assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
        assert!(card.writes(), "{stage:?}: premise: the card still writes");
        let acts = stops.map(Act::Release).chain(writes.iter().copied());
        let acts: Vec<_> = acts.collect();
        assert_eq!(card.acts(), acts, "{stage:?}: the writes of the reset");
        assert_eq!(process.unmaps(), 0, "{stage:?}: no unmap call");
        assert_eq!(process.mapped(), 1, "{stage:?}: the arena stays mapped");
        assert_eq!(process.stages.armed, 0, "{stage:?}: no teardown watchdog");
        assert_eq!(process.supervisor.requests(), 0, "{stage:?}");
    }
}

/// A claimed function that clears its bus mastering and shows no reset
/// holds the release of each of the three refusals, as
/// [`a_claimed_start_is_held_with_nothing_given_back`] reads it: the clear
/// reads back and the reset is written once, which the device never shows
/// begun.
///
/// The case rejects a release that takes the claim's clear for the
/// function's stop, which undoes, finishes and unmaps over a card that
/// still writes; one that asks the reset and drops its error; and one that
/// asks the supervisor where the reset is not shown.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_claimed_function_whose_reset_is_not_shown_holds_the_release_with_nothing_given_back() {
    let deaf = |process: &Process| process.script.card.resets.set(false);
    a_claimed_start_is_held_with_nothing_given_back(deaf, &[Act::Control(DEV_RESET)]);
}

/// A claimed function that no port of the start's environment holds, and
/// whose bus mastering reads off, holds the release of each of the three
/// refusals, as [`a_claimed_start_is_held_with_nothing_given_back`] reads
/// it: nothing resets a function through a port that is not there, so the
/// card takes no write, and a register that reads bus mastering off does
/// not show that a card its environment probed writes no more.
///
/// The case rejects a release that takes bus mastering read off, with no
/// request pending, for the stop of a function it cannot reset, which
/// undoes, finishes and unmaps over a card that still writes.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_claimed_function_that_no_port_holds_keeps_the_release_held_where_bus_mastering_reads_off() {
    let unheld = |process: &Process| {
        process.script.unheld.set(true);
        process.script.function.set(Some(PROBED & !BUS_MASTER));
    };
    a_claimed_start_is_held_with_nothing_given_back(unheld, &[]);
}

/// A claimed function that no port of the start's environment holds, and
/// of which the environment's log shows no probe, is asked no reset: its
/// environment never called it. On each of the three refusals the release
/// asks the claim's stop once, which writes nothing and reads bus mastering
/// off, names the port's stop at the ask's place and runs to its end with
/// the arena's one unmap. The script's card took no write, and the
/// supervisor was asked nothing.
///
/// The case cannot require that the card records no stage given back. The
/// script's card writes from its construction, whether or not an
/// environment probed it, so it counts the stages of this release although
/// this environment never called it.
///
/// The case rejects a release that holds a function its environment never
/// probed, which keeps the start's process with nothing that shows the
/// function to write, and one that writes a reset to a function the start
/// is not shown to control.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_claimed_function_that_its_environment_never_probed_is_asked_no_reset() {
    use ReleaseStage::{ArenaRelease, CallerDetach, CallerStop, EnvironmentFinish, PortStop, Undo};
    let arms: [(Stage, &[ReleaseStage]); 3] = [
        (
            Stage::Registration,
            &[PortStop, EnvironmentFinish, ArenaRelease],
        ),
        (
            Stage::CallerAttach,
            &[PortStop, Undo, EnvironmentFinish, ArenaRelease],
        ),
        (
            Stage::PortAttach,
            &[
                CallerStop,
                PortStop,
                Undo,
                CallerDetach,
                EnvironmentFinish,
                ArenaRelease,
            ],
        ),
    ];
    for (stage, release) in arms {
        let mut process = Process::new();
        process.script.unheld.set(true);
        process.script.unprobed.set(true);
        process.script.function.set(Some(PROBED & !BUS_MASTER));
        Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
            .expect("the scripted function is claimed");
        let (left, called, process) = left_behind_the_probe(process, Some(stage), None);
        let released = Left {
            mastering: false,
            release: Ok(ReleaseReport {
                stages: release.to_vec(),
            }),
        };
        assert_eq!(left, released, "{stage:?}");
        // The ask stands where the release names the port's stop, and is no release step of the script's.
        let step = |down: &ReleaseStage| match down {
            PortStop => Step::Ask,
            down => Step::Down(*down),
        };
        let calls: Vec<_> = release.iter().map(step).collect();
        assert_eq!(called, calls, "{stage:?}: one ask, at the port's stop");
        let acts = process.script.card.acts();
        let written = acts.iter().any(|act| matches!(act, Act::Control(_)));
        assert!(!written, "{stage:?}: the card took a write: {acts:?}");
        assert_eq!(process.unmaps(), 1, "{stage:?}: the arena unmaps once");
        assert_eq!(process.supervisor.requests(), 0, "{stage:?}");
    }
}

const UNREADY_CLAIMED: &str = concat!(
    "native::bringup_tests::card::",
    "an_unready_environment_s_release_resets_the_claimed_function_ahead_of_its_finish",
);

/// The fourth refusal behind a live environment: a page hold refused inside
/// an initialization that returned 0 leaves the environment live and not
/// ready, and the start ends by that hold's name with no port attached. Under
/// a claim its release asks the claim's stop and then the function's reset at
/// the port's stop, ahead of the environment's finish and the arena's
/// release: over a card that resets, the card records no release stage that
/// gave memory back while it could write, and its two writes of the reset
/// stand ahead of the finish. Over a card that shows no reset the release is
/// held at the port's stop as unproven with nothing run: the environment is
/// not finished, the arena makes no unmap call and stays mapped, and the
/// supervisor is asked nothing.
///
/// The case rejects a release that finishes a live environment behind the
/// claim's clear alone, and one that resets the function on the three
/// refusals behind a ready environment and not on this one. It runs in a
/// child of its own, since the pin's table is the process's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_unready_environment_s_release_resets_the_claimed_function_ahead_of_its_finish() {
    use ReleaseStage::{ArenaRelease, EnvironmentFinish, PortStop};
    run_in_scratch(UNREADY_CLAIMED, Duration::from_secs(120), || {
        let refused = PinError {
            step: PinStep::Page,
            code: libc::ENOMEM,
        };
        for resets in [true, false] {
            let mut process = Process::new();
            process.script.physical.set(true);
            let mut made = Made::new();
            made.refuse = Some((2, libc::ENOMEM));
            *process.script.made.borrow_mut() = Some(made);
            process.script.card.resets.set(resets);
            Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
                .expect("the scripted function is claimed");
            let (ended, log) = process.start::<()>(None, None, &admitting(), |_, _| {
                panic!("the start reached its body")
            });
            let unready = StartError::Environment(EnvError::Pin(refused));
            assert_eq!(ended.body, Err(unready), "resets {resets}");
            let card = &process.script.card;
            assert_eq!(card.given(), [], "resets {resets}: given back");
            let quiet = process.stages.pci.command() & BUS_MASTER == 0;
            assert!(quiet, "resets {resets}: the claim's clear reads back");
            if resets {
                let down = [PortStop, EnvironmentFinish, ArenaRelease];
                assert_eq!(released(ended.release), down);
                assert_eq!(downs(&log), down[1..], "the ask is no release step");
                let acts = [
                    Act::Control(DEV_RESET),
                    Act::Control(0),
                    Act::Release(EnvironmentFinish),
                    Act::Release(ArenaRelease),
                ];
                assert_eq!(card.acts(), acts, "the reset stands ahead of the finish");
                assert!(!card.writes(), "the function still writes");
                assert_eq!(process.unmaps(), 1, "the arena unmaps once");
            } else {
                let held = ended.release.expect_err("the release is held");
                let at = (held.stage, held.cause, held.ran);
                assert_eq!(at, (PortStop, Cause::Unproven, vec![]));
                assert_eq!(downs(&log), [], "nothing behind the ask is called");
                assert_eq!(card.acts(), [Act::Control(DEV_RESET)]);
                assert_eq!(process.unmaps(), 0, "no unmap call");
                assert_eq!(process.mapped(), 1, "the arena stays mapped");
                assert_eq!(process.stages.armed, 0, "no teardown watchdog");
            }
            assert_eq!(process.supervisor.requests(), 0, "resets {resets}");
        }
    });
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_kept_start_on_a_host_whose_iommu_contains_the_function_asks_for_its_end_and_no_reboot() {
    for stage in [Some(Stage::PortAttach), Some(Stage::Map), None] {
        let mut process = Process::new();
        process.script.card.resets.set(false);
        let kept = Kept::default();
        let lines = Handoff::over(kept.clone(), "contained", 16, 4096).unwrap();
        let (ended, _) =
            process.start_writing(stage, None, &config(), Some(&lines), |dataplane, _| {
                (Returned::Transport(dataplane.transport), ())
            });
        ended.release.expect_err("the release is held");
        assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0), "{stage:?}");
        let line = kept.text();
        let act = "the host's IOMMU contains the function, so end the process\n";
        assert!(line.ends_with(act), "{stage:?}: {line}");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_not_shown_under_a_supervisor_that_ends_its_process_names_the_files_and_the_mark() {
    for stage in [Some(Stage::PortAttach), Some(Stage::Map), None] {
        let mut process = Process::new();
        process.script.physical.set(true);
        process.script.card.resets.set(false);
        process.supervisor = Arc::new(Recorder::leaving());
        let kept = Kept::default();
        let lines = Handoff::over(kept.clone(), "leaving", 16, 4096).unwrap();
        let (ended, _) =
            process.start_writing(stage, None, &admitting(), Some(&lines), |dataplane, _| {
                (Returned::Transport(dataplane.transport), ())
            });
        ended.release.expect_err("the release is held");
        assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0), "{stage:?}");
        let line = kept.text();
        let act = "; this process ends and removes nothing more: this owner's next start proves the devices quiet or asks for a reboot of the host where it finds the mark of this boot, and goes on where it finds none\n";
        assert!(line.ends_with(act), "{stage:?}: {line}");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_reset_stands_behind_the_driver_s_stop_and_ahead_of_every_return() {
    use ReleaseStage::*;
    let mut process = Process::new();
    let ended = started(&mut process, None, None);
    ended.release.expect("the release ran to its end");
    let acts = [
        Act::Release(PortBack),
        Act::Release(CallerStop),
        Act::Release(PortStop),
        Act::DriverStop,
        Act::Control(1),
        Act::Control(0),
        Act::Release(ReceivePool),
        Act::Release(HeaderPool),
        Act::Release(PayloadPool),
        Act::Release(Undo),
        Act::Release(PortClose),
        Act::Release(CallerDetach),
        Act::Release(EnvironmentFinish),
        Act::Release(ViewDrop),
        Act::Release(ArenaRelease),
    ];
    assert_eq!(process.script.card.acts(), acts);

    let mut process = Process::new();
    let ended = started(&mut process, Some(Stage::PortAttach), None);
    ended.release.expect("the release ran to its end");
    let acts = [
        Act::Release(CallerStop),
        Act::Release(PortStop),
        Act::Control(1),
        Act::Control(0),
        Act::Release(Undo),
        Act::Release(CallerDetach),
        Act::Release(EnvironmentFinish),
        Act::Release(ArenaRelease),
    ];
    assert_eq!(process.script.card.acts(), acts);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_restart_that_refuses_leaves_no_receive_queue_behind() {
    let mut process = Process::new();
    process.script.card.deletes.set(false);
    process.script.physical.set(true);
    let card = Rc::clone(&process.script.card);
    let (ended, _) = process.start(None, None, &admitting(), |dataplane, _| {
        let mut transport = dataplane.transport;
        transport.port().request_reset();
        transport.reclaim();
        let left = (transport.link(), card.writes());
        (Returned::Transport(transport), left)
    });
    ended.release.expect("the release ran to its end");
    assert_eq!(ended.body, Ok((Link::Down, false)));
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_function_that_ignores_its_own_reset_stops_behind_the_kernel_s() {
    for (kernel, resets) in [(true, true), (false, false)] {
        for stage in [Some(Stage::Map), Some(Stage::Burst), None] {
            let mut process = Process::new();
            let dir = process.function_dir();
            function_files(&dir, PROBED, Some(true));
            let card = Rc::clone(&process.script.card);
            card.resets.set(false);
            card.deletes.set(false);
            *card.kernel.borrow_mut() = kernel.then(|| dir.join("reset"));
            let ended = started(&mut process, stage, None);
            assert_eq!(ended.release.is_ok(), resets, "{stage:?}");
            assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
            assert_eq!(card.writes(), !resets, "{stage:?}");
        }
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_probe_left_no_port_names_it_and_a_kept_lease_does_not() {
    let rows = [
        (
            Stage::Registration,
            None,
            Cause::Unported,
            "this process ends",
        ),
        (
            Stage::PortAttach,
            None,
            Cause::Unported,
            "this process ends",
        ),
        (
            Stage::CallerAttach,
            Some(Plant::KeptAttach),
            Cause::Unproven,
            "send it no signal",
        ),
    ];
    for (stage, plant, cause, act) in rows {
        let mut process = Process::new();
        process.script.physical.set(true);
        process.script.unported.set(true);
        let kept = Kept::default();
        let lines = Handoff::over(kept.clone(), "unported", 16, 4096).unwrap();
        let (ended, _) = process.start_writing(
            Some(stage),
            plant,
            &admitting(),
            Some(&lines),
            |dataplane, _| (Returned::Transport(dataplane.transport), ()),
        );
        let held = ended.release.expect_err("the release is held");
        let at = (held.stage, held.cause);
        assert_eq!(at, (ReleaseStage::PortStop, cause), "{stage:?}");
        assert_eq!(process.mapped(), 1, "{stage:?}: the arena stays mapped");
        assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0), "{stage:?}");
        assert!(kept.text().contains(act), "{stage:?}: {}", kept.text());
    }
}
