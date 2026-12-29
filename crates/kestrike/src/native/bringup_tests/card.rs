//! Release retains memory until the scripted function resets, because the function keeps writing while its bus-master enable reads clear.

use super::super::ena_reset::tests::Act;
use super::*;

const PAGE: usize = STARTED[0];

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
            "reset in progress stayed clear through 10 reads of DEV_STS",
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

fn unpinned_at(resets: bool) -> Vec<(Act, bool)> {
    let made = Made::new();
    let mut process = Process::new();
    process.script.card.resets.set(resets);
    *process.script.made.borrow_mut() = Some(made.clone());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let acts = Rc::clone(&seen);
    let observer = move |act: Act| {
        if act == Act::DriverStop {
            made.library.free(PAGE, LIBRARY_PAGE);
        }
        let events = made.journal.events();
        let unpinned = events.contains(&Event::Unpin(PAGE, LIBRARY_PAGE));
        acts.borrow_mut()
            .push((act, unpinned || events.contains(&Event::End)));
    };
    *process.script.card.observer.borrow_mut() = Some(Box::new(observer));
    let ended = started(&mut process, None, None);
    assert_eq!(ended.release.is_ok(), resets);
    seen.take()
}

const KEPT_PIN: &str = concat!(
    "native::bringup_tests::card::",
    "a_page_unmapped_inside_the_driver_s_stop_keeps_its_pin_until_the_reset_is_shown",
);

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_page_unmapped_inside_the_driver_s_stop_keeps_its_pin_until_the_reset_is_shown() {
    run_in_scratch(KEPT_PIN, Duration::from_secs(120), || {
        let seen = unpinned_at(false);
        assert_eq!(seen.last(), Some(&(Act::Control(1), false)), "{seen:?}");
        assert!(seen.iter().all(|(_, unpinned)| !unpinned), "{seen:?}");
    });
}

const LAPSED_PIN: &str = concat!(
    "native::bringup_tests::card::",
    "a_page_unmapped_inside_the_driver_s_stop_loses_its_pin_behind_the_reset",
);

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_page_unmapped_inside_the_driver_s_stop_loses_its_pin_behind_the_reset() {
    run_in_scratch(LAPSED_PIN, Duration::from_secs(120), || {
        let seen = unpinned_at(true);
        let reset = seen.iter().position(|(act, _)| *act == Act::Control(0));
        let (ahead, behind) = seen.split_at(reset.expect("the reset ended") + 1);
        assert!(ahead.iter().all(|(_, unpinned)| !unpinned), "{seen:?}");
        assert!(behind.iter().all(|(_, unpinned)| *unpinned), "{seen:?}");
    });
}
