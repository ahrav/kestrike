use kestrike_tools::fis_controller::{Episode, Failure, seconds};
use kestrike_tools::hardware_host::Clocks;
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

type Refusals = Vec<(&'static str, Result<(), Failure>, bool)>;

fn refusals(
    episode: &mut Episode<'_, Case>,
    stage: &mut Stage<'_>,
    record: &mut Record<'_>,
) -> Refusals {
    let mut found = Vec::new();
    for phase in PHASES {
        let before = Scene::standing(stage, episode);
        let refused = call(phase, episode, stage, record);
        let kept = Scene::standing(stage, episode) == before;
        found.push((phase, refused, kept));
    }
    found
}

fn each_refused() -> Refusals {
    PHASES
        .iter()
        .map(|phase| (*phase, Err(cleaned_up()), true))
        .collect()
}

#[test]
fn each_phase_function_behind_a_cleanup_that_failed_at_its_first_reading_is_refused() {
    let mut scene = Scene::new("behind-failed-cleanup", LATENCY);
    let mut found = Vec::new();
    let mut deadline = None;
    let cleaned = scene.cleaned_around(
        unwatched(),
        |_, _| {},
        |episode, stage, _| {
            deadline = episode.deadlines().run();
            stage.plane.clock.fail_once();
        },
        |episode, stage, record| {
            let working = stage.plane.clock.monotonic_ns();
            assert!(working.is_ok(), "the clock failed one reading alone");
            found = refusals(episode, stage, record);
        },
    );
    assert!(
        deadline.is_some(),
        "cleanup's first reading is the deadline's"
    );
    let Err(Failure::System(error)) = &cleaned.cleaned else {
        panic!(
            "cleanup returns its first reading's error: {:?}",
            cleaned.cleaned
        );
    };
    assert_eq!(error.errno(), Some(libc::EIO));
    assert!(cleaned.during().is_empty(), "{:?}", cleaned.during());
    assert!(cleaned.get("case_exit").is_none(), "{:?}", cleaned.section);
    assert!(!cleaned.terminal, "the experiment's end is unobserved");
    assert_eq!(found, each_refused());
}

#[test]
fn each_phase_function_behind_cleanup_is_refused_with_no_call_and_no_change() {
    let mut scene = Scene::new("behind-cleanup", LATENCY);
    let mut found = Vec::new();
    let cleaned = scene.cleaned_around(
        unwatched(),
        |_, _| {},
        |_, _, _| {},
        |episode, stage, record| found = refusals(episode, stage, record),
    );
    assert_eq!(cleaned.cleaned, Ok(()), "{:?}", cleaned.section);
    assert_eq!(cleaned.stopped, ["EXP1"], "cleanup's own stop is sent");
    assert_eq!(cleaned.deleted, ["EXT1"], "cleanup's own deletion is sent");
    assert!(cleaned.terminal, "cleanup's own wait observes the end");
    assert_eq!(cleaned.restoration, Some(true), "cleanup's own poll runs");
    assert_eq!(found, each_refused());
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
        let handle = scene.case();
        let mut found = None;
        let cleaned = scene.cleaned_around(
            unwatched(),
            |_, _| {},
            |episode, stage, record| {
                if ended {
                    handle.end(0);
                    let finished = episode.finish(stage, &Disk, record, false);
                    assert_eq!(finished, Ok(()));
                }
                let deadline = episode
                    .deadlines()
                    .run()
                    .expect("the run's deadline stands");
                let now = seconds(stage.plane.clock.now());
                assert!(
                    now < deadline,
                    "the watch is called {now} s into a run of {deadline} s"
                );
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
            let calls = cleaned.behind_run();
            let read = calls.iter().any(|call| call == "fis get-experiment");
            assert!(read, "the watch reads the experiment: {calls:?}");
        }
    }
}
