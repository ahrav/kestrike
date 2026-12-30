//! Release retains memory until the scripted function resets, because the function keeps writing while its bus-master enable reads clear.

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
