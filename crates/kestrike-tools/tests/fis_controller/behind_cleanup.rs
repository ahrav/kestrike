use kestrike_tools::fis_controller::{Episode, Failure, seconds};
use kestrike_tools::host_stop::{Disk, Record};
use kestrike_tools::json::Text;

use crate::fis_support::case::Case;
use crate::fis_support::episode::Scene;
use crate::fis_support::fis::Stage;
use crate::fis_support::service::{Phase, Run};

const LATENCY: &str = "fis-read-latency";

const PHASES: [&str; 9] = [
    "stop",
    "await_end",
    "restored",
    "delete_template",
    "template_experiments",
    "late_start",
    "watch",
    "complete",
    "finish",
];

fn cleaned_up() -> Failure {
    Failure::Refused(Text::from("the episode has been cleaned up"))
}

fn call(
    phase: &str,
    episode: &mut Episode<'_, Case>,
    stage: &mut Stage<'_>,
    record: &mut Record<'_>,
) -> Result<(), Failure> {
    match phase {
        "stop" => episode.stop(stage, record).map(drop),
        "await_end" => episode.await_end(stage, record).map(drop),
        "restored" => episode.restored(stage, record).map(drop),
        "delete_template" => episode.delete_template(stage, record),
        "template_experiments" => {
            let deadline = seconds(stage.plane.clock.now()) + 1.0;
            episode
                .template_experiments(stage, record, &Text::from("EXT1"), deadline)
                .map(drop)
        }
        "late_start" => episode.late_start(stage, record, &[]).map(drop),
        "watch" => episode.watch(stage, &Disk, record),
        "complete" => episode.complete(stage, &Disk, record),
        "finish" => episode.finish(stage, &Disk, record, false),
        other => panic!("{other} names no phase function"),
    }
}

fn unwatched() -> Run {
    Run {
        phase: Phase::Neither,
        ..Run::default()
    }
}

#[test]
fn each_phase_function_behind_cleanup_is_refused_with_no_call_and_no_change() {
    let mut scene = Scene::new("behind-cleanup", LATENCY);
    let mut found = Vec::new();
    let cleaned = scene.cleaned_around(
        unwatched(),
        |_, _| {},
        |_, _, _| {},
        |episode, stage, record| {
            for phase in PHASES {
                let before = Scene::standing(stage, episode);
                let refused = call(phase, episode, stage, record);
                let kept = Scene::standing(stage, episode) == before;
                found.push((phase, refused, kept));
            }
        },
    );
    assert_eq!(cleaned.cleaned, Ok(()), "{:?}", cleaned.section);
    assert_eq!(cleaned.stopped, ["EXP1"], "cleanup's own stop is sent");
    assert_eq!(cleaned.deleted, ["EXT1"], "cleanup's own deletion is sent");
    assert!(cleaned.terminal, "cleanup's own wait observes the end");
    assert_eq!(cleaned.restoration, Some(true), "cleanup's own poll runs");
    let expected: Vec<_> = PHASES
        .iter()
        .map(|phase| (*phase, Err(cleaned_up()), true))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn each_phase_function_ahead_of_cleanup_meets_no_refusal_for_a_cleaned_episode() {
    for phase in PHASES {
        let mut scene = Scene::new("ahead-of-cleanup", LATENCY);
        let mut found = None;
        let cleaned = scene.cleaned_around(
            unwatched(),
            |_, _| {},
            |episode, stage, record| {
                let before = Scene::standing(stage, episode);
                let result = call(phase, episode, stage, record);
                found = Some((result, Scene::standing(stage, episode) == before));
            },
            |_, _, _| {},
        );
        let (result, kept) = found.expect("the phase function is called");
        assert_ne!(result, Err(cleaned_up()), "{phase}");
        let reads_or_calls = !matches!(phase, "restored" | "late_start");
        assert_eq!(kept, !reads_or_calls, "{phase}: {result:?}");
        assert!(cleaned.ran.is_none(), "{phase}: {:?}", cleaned.ran);
    }
}

#[test]
fn a_watch_behind_the_case_s_end_is_refused_with_no_call_and_no_change() {
    for ended in [true, false] {
        let mut scene = Scene::new("watch-behind-finish", LATENCY);
        let mut found = None;
        let cleaned = scene.cleaned_around(
            unwatched(),
            |_, _| {},
            |episode, stage, record| {
                if ended {
                    let finished = episode.finish(stage, &Disk, record, false);
                    assert_eq!(finished, Ok(()));
                }
                let before = Scene::standing(stage, episode);
                let watched = episode.watch(stage, &Disk, record);
                found = Some((watched, Scene::standing(stage, episode) == before));
            },
            |_, _, _| {},
        );
        assert!(cleaned.ran.is_none(), "{ended}: {:?}", cleaned.ran);
        let (watched, kept) = found.expect("the watch is called");
        if ended {
            let refusal = "the episode's case has already been ended";
            assert_eq!(watched, Err(Failure::Refused(Text::from(refusal))));
            assert!(kept, "the refused watch reads no clock and makes no call");
        } else {
            assert_eq!(watched, Ok(()), "{:?}", cleaned.section);
            assert!(
                !kept,
                "the watch ahead of the case's end reads the experiment"
            );
        }
    }
}
