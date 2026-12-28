//! A start with no IOMMU on a host whose kernel may move a huge page is refused ahead of its arena and of its
//! boot's mark, and at its registration where the host changes behind that first read.

use super::super::frame_held_tests::{BOTH, close, open};
use super::boot_mark::State;
use super::*;
use crate::bind::fixture::Live;

fn words<R: std::fmt::Debug>(ended: &Ended<R, Refused>) -> String {
    format!(
        "{:?}",
        ended
            .body
            .as_ref()
            .expect_err("the kernel may move a huge page")
    )
}

fn served(process: &mut Process, config: &DataplaneConfig<'_>) -> (Ended<(), Refused>, Vec<Step>) {
    process.start(None, None, config, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    })
}

/// The refusal reaches no stage, so no environment probes a device, and leaves the boot free: once both roads read
/// closed, the next start of the process and of the directory comes up.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_with_no_iommu_on_a_host_that_moves_its_pages_reaches_no_stage_and_lays_no_mark() {
    let _live = Live::enter();
    let state = State::new();
    let mut process = state.process();
    process.script.physical.set(true);
    process.script.movable.set(true);
    let (ended, log) = served(&mut process, &admitting());
    let refused = words(&ended);
    let line = format!(
        "Dma(DmaObserved {{ guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: Some({BOTH}) }})"
    );
    assert_eq!(refused, line);
    assert_eq!(ended.body.unwrap_err().stage(), None);
    assert_eq!(ended.release, Ok(ReleaseReport::default()));
    assert_eq!(log, [], "no stage ran");
    let memory = process.memory.as_ref().expect("the start ran");
    assert!(memory.all().is_empty(), "nothing was mapped");
    assert_eq!(state.mark(), None, "the refused start laid no mark");
    assert!(
        !process.latched(),
        "the process's one environment is unspent"
    );
    process.script.movable.set(false);
    close(&process.stages.host.0);
    let (next, _) = served(&mut process, &admitting());
    next.body.expect("both roads closed admit the next start");
    next.release.expect("the release ran to its end");
}

/// A host with no IOMMU that the start's policy does not list is refused for its posture, and the refusal names no
/// setting: a reader who made both and booted the host would meet the same refusal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_host_whose_posture_the_policy_forbids_is_told_of_no_setting() {
    let mut process = Process::new();
    process.script.physical.set(true);
    process.script.movable.set(true);
    let (ended, log) = served(&mut process, &config());
    let line =
        "Dma(DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: None })";
    assert_eq!(words(&ended), line);
    assert_eq!(log, [], "no stage ran");
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn with_an_iommu_a_start_goes_on_with_both_roads_open_and_reads_neither() {
    let mut process = Process::new();
    process.script.movable.set(true);
    let (ended, _) = process.served(None, None);
    ended.body.expect("an IOMMU's mapping pins each page");
    assert_eq!(
        process.stages.fake.asked(),
        0,
        "a road was read under an IOMMU"
    );
}

/// The start's first read passes and a road opens inside the arena's stage. The registration reads the roads itself.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_road_that_opens_behind_the_start_s_first_read_is_refused_at_the_registration() {
    let mut process = Process::new();
    process.script.physical.set(true);
    let host = process.stages.host.0.clone();
    close(&host);
    process.stages.fake.over(&host);
    process.stages.inside_arena = Some(Box::new(move || open(&host)));
    let (ended, log) = served(&mut process, &admitting());
    let line = format!(
        "Registration(RegistrationError {{ step: Frames({BOTH}), code: None, page: None, retained: false }})"
    );
    assert_eq!(words(&ended), line);
    let reached = [Stage::Arena, Stage::Environment, Stage::Registration];
    assert_eq!(ups(&log), reached);
    let stages = released(ended.release);
    assert_eq!(stages.last(), Some(&ReleaseStage::ArenaRelease));
    assert_eq!(process.stages.fake.asked(), 4);
}
