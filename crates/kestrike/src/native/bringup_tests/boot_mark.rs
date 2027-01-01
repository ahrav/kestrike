//! These tests check bring-up's on-disk boot mark against scripted acquisition and release counts.

use super::super::dataplane_tests::{BOOT, OTHER_BOOT};
use super::*;
use crate::bind::fixture::Live;
use crate::bind::record_step::{RecordStep, SCRIPT, Script as Record, Scripted as Outcome};

const MARK: &str = "cell-unstopped";
const REBOOT: &str = "reboot the host before the next start";

pub(super) struct State(pub(super) PathBuf);

impl State {
    pub(super) fn new() -> Self {
        let base = crate::bind::fixture::disk_temp_base();
        Self(crate::scratch::own_dir(&base, "bringup-mark", 0o700))
    }

    pub(super) fn process(&self) -> Process {
        let mut process = Process::new();
        let lock = OwnerLock::acquire(&self.0);
        process.lock = Some(lock.expect("the case's own directory locks"));
        process
    }

    fn marked(&self, held: &str) {
        std::fs::write(self.0.join(MARK), held).expect("the case's own directory");
    }

    pub(super) fn mark(&self) -> Option<Vec<u8>> {
        match std::fs::read(self.0.join(MARK)) {
            Ok(held) => Some(held),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("the mark of {:?}: {error}", self.0),
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn laid() -> Option<Vec<u8>> {
    Some(BOOT.as_bytes().to_vec())
}

fn claim(process: &mut Process) {
    let claimed = Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory);
    claimed.expect("the scripted function is claimed");
}

pub(super) type Taken = Rc<RefCell<Vec<(RecordStep, (usize, usize))>>>;

pub(super) fn watched(process: &Process, outcomes: Vec<(RecordStep, Outcome)>) -> Taken {
    let taken = Taken::default();
    let (noted, counted) = (Rc::clone(&taken), Arc::clone(&process.script.counted));
    SCRIPT.set(Some(Record {
        outcomes,
        reached: Vec::new(),
        observe: Box::new(move |step| noted.borrow_mut().push((step, counted.read()))),
    }));
    taken
}

pub(super) fn at(taken: &Taken, step: RecordStep) -> Vec<(usize, usize)> {
    let taken = taken.borrow();
    let took = taken.iter().filter(|(taken, _)| *taken == step);
    took.map(|(_, stages)| *stages).collect()
}

fn refusal<R: std::fmt::Debug>(
    process: &Process,
    ended: Ended<R, Refused>,
    log: &[Step],
) -> String {
    assert_eq!(log, [], "no stage is called");
    assert_eq!(ended.release, Ok(ReleaseReport::default()), "no release");
    let memory = process.memory.as_ref().expect("a start ran");
    assert!(memory.all().is_empty(), "the start called the platform");
    assert!(!process.latched(), "the reservation goes back");
    match ended.body {
        Err(StartError::BootMark(line)) => line,
        other => panic!("the mark refuses the start: {other:?}"),
    }
}

/// The start links its mark before the first stage and removes it after all release stages, including `ReleaseStage::PortStop`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_lays_its_mark_ahead_of_its_arena_and_lifts_it_behind_its_port_s_proven_stop() {
    let _live = Live::enter();
    let state = State::new();
    let mut process = state.process();
    let taken = watched(&process, Vec::new());
    assert_eq!(state.mark(), None, "the premise: no mark stands");
    let (ended, _) = process.start(None, None, &config(), |dataplane, _| {
        (Returned::Transport(dataplane.transport), state.mark())
    });
    SCRIPT.set(None);
    let serving = ended.body.expect("an unmarked directory admits the start");
    assert_eq!(serving, laid(), "the mark while the body runs");
    let report = ended.release.expect("the release ran to its end");
    let stopped = report.stages.contains(&ReleaseStage::PortStop);
    assert!(stopped, "the premise: {:?}", report.stages);
    assert_eq!(state.mark(), None, "a proven stop lifts the mark");
    let (none, whole) = ((0, 0), process.script.counted.read());
    assert_eq!(
        whole,
        (UP.len(), DOWN.len()),
        "the premise: every stage ran"
    );
    assert_eq!(at(&taken, RecordStep::Link), [none], "the mark's link");
    assert_eq!(
        at(&taken, RecordStep::Rename),
        [whole],
        "the mark's removal"
    );
    let synced = at(&taken, RecordStep::DirectorySync);
    assert_eq!(synced, [none, whole], "the directory's two syncs");
}

/// A mark with the current boot ID or no boot ID blocks startup and remains in place. The refusal line identifies which case applies and names the reboot. The start replaces another boot's mark with its own.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_on_a_marked_boot_is_refused_by_name_ahead_of_every_stage() {
    let _live = Live::enter();
    let rows = [
        (BOOT, "holds this boot's id"),
        ("no id", "holds no boot's id"),
    ];
    for (held, named) in rows {
        let state = State::new();
        state.marked(held);
        let mut process = state.process();
        let (ended, log) = process.served(None, None);
        let line = refusal(&process, ended, &log);
        assert!(line.contains(named) && line.contains(REBOOT), "{line}");
        let stands = state.mark();
        assert_eq!(stands.as_deref(), Some(held.as_bytes()), "{named}");
    }
    let state = State::new();
    state.marked(OTHER_BOOT);
    let mut process = state.process();
    let (ended, _) = process.start(None, None, &config(), |dataplane, _| {
        (Returned::Transport(dataplane.transport), state.mark())
    });
    let serving = ended.body.expect("another boot's mark admits the start");
    assert_eq!(
        serving,
        laid(),
        "the start's own mark replaces the stale one"
    );
    ended.release.expect("the release ran to its end");
    assert_eq!(state.mark(), None, "a proven stop lifts the mark");
}

/// A mark-link failure blocks startup before the first stage and leaves the directory unmarked, so the next start succeeds.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_cannot_lay_its_mark_is_refused_ahead_of_every_stage() {
    let _live = Live::enter();
    let state = State::new();
    let mut process = state.process();
    let failed = vec![(RecordStep::Link, Outcome::Errno(libc::EIO))];
    let taken = watched(&process, failed);
    let (ended, log) = process.served(None, None);
    SCRIPT.set(None);
    let line = refusal(&process, ended, &log);
    assert!(line.contains("link"), "{line}");
    assert_eq!(at(&taken, RecordStep::Link), [(0, 0)], "the premise");
    assert_eq!(state.mark(), None, "a failed lay leaves no mark");
    let (ended, _) = process.served(None, None);
    ended.body.expect("the next start comes up");
    ended.release.expect("the release ran to its end");
    assert_eq!(state.mark(), None, "a proven stop lifts the mark");
}

/// A start that ends before the arena's stage takes no record step, and a stale inventory leaves the current boot's mark in place.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_ends_ahead_of_its_arena_reads_and_lays_no_mark() {
    let _live = Live::enter();
    let state = State::new();
    let mut process = state.process();
    let taken = watched(&process, Vec::new());
    let mut invalid = config();
    invalid.arena.pools = &[];
    let (ended, log) = process.start(None, None, &invalid, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    assert!(matches!(ended.body, Err(StartError::Config(_))), "{log:?}");
    assert_eq!(state.mark(), None, "an invalid configuration");
    state.marked(BOOT);
    process.inventory.boot = OTHER_BOOT.into();
    let (ended, log) = process.served(None, None);
    SCRIPT.set(None);
    let stale = StartError::Inventory(DataplaneError::Inventory("boot"));
    assert_eq!((ended.body, log), (Err(stale), Vec::new()));
    assert_eq!(state.mark(), laid(), "a stale inventory judges no mark");
    assert_eq!(*taken.borrow(), [], "no record step");
}

/// The mark stays after a held release, an unwound body, or a complete release without `ReleaseStage::PortStop` after the probe, and blocks the directory's next start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_ends_with_no_stop_proven_keeps_its_mark() {
    let _live = Live::enter();
    let later = |state: &State, mut process: Process, what: &str| {
        assert_eq!(state.mark(), laid(), "{what}: the mark stays");
        let mut next = Process::new();
        next.lock = process.lock.take();
        let (ended, log) = next.served(None, None);
        let line = refusal(&next, ended, &log);
        assert!(line.contains(REBOOT), "{what}: {line}");
        assert_eq!(state.mark(), laid(), "{what}: the refused start");
    };

    let state = State::new();
    let mut process = state.process();
    let unproven = Plant::Refuse(ReleaseStage::PortStop);
    let (ended, _) = process.served(None, Some(unproven));
    let held = ended.release.expect_err("the port's stop gives no proof");
    assert_eq!(held.stage, ReleaseStage::PortStop);
    later(&state, process, "a release held at the port's stop");

    let state = State::new();
    let mut process = state.process();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        process.start(None, None, &config(), |dataplane, _| {
            assert!(dataplane.pools.is_empty(), "the body unwinds");
            (Returned::Transport(dataplane.transport), ())
        })
    }));
    assert!(unwound.is_err(), "the body's panic leaves the call");
    later(&state, process, "a body that unwinds");

    // A timers' failure and another core stand behind a native step that returned 0, so they count as probed as a failed step does, and each keeps the mark.
    let other = EnvError::Core {
        expected: CORE,
        found: CORE + 1,
    };
    let refusals = [
        (
            None,
            EnvError::Init(-libc::ENOMEM),
            "an initialization that failed",
        ),
        (
            Some(Plant::TimersFailed),
            EnvError::Timers(-libc::ENOMEM),
            "timers that failed behind the probe",
        ),
        (
            Some(Plant::OtherCore),
            other,
            "another core behind the probe",
        ),
    ];
    for (plant, refused, what) in refusals {
        let state = State::new();
        let mut process = state.process();
        let (ended, _) = process.served(Some(Stage::Environment), plant);
        let probed = StartError::Environment(refused);
        assert_eq!(ended.body, Err(probed), "{what}");
        let stages = released(ended.release);
        assert_eq!(stages, [ReleaseStage::ArenaRelease], "{what}");
        later(&state, process, what);
    }

    let state = State::new();
    let mut process = state.process();
    process.script.unheld.set(true);
    claim(&mut process);
    let (ended, _) = process.served(Some(Stage::Registration), None);
    let held = ended.release.expect_err("the claim's stop gives no proof");
    assert_eq!(held.stage, ReleaseStage::PortStop);
    let given = process.script.card.given();
    assert_eq!(
        given,
        [],
        "a release held at the claim's stop gives nothing back"
    );
    later(
        &state,
        process,
        "a claimed function whose stop is not shown",
    );

    for refused in [Stage::Registration, Stage::CallerAttach] {
        let state = State::new();
        let mut process = state.process();
        claim(&mut process);
        process.script.volume.set(true);
        process.inventory = mappings(true);
        let (ended, _) = process.served(Some(refused), None);
        assert_eq!(ended.body, Err(planted(refused)));
        let stages = released(ended.release);
        let stopped = stages.contains(&ReleaseStage::PortStop);
        assert!(stopped, "the premise, {refused:?}: {stages:?}");
        let given = process.script.card.given();
        assert_eq!(given, [], "{refused:?}: given back under a live queue");
        later(&state, process, "a claimed function beside a controller");
    }
}

const UNREADY: &str = concat!(
    "native::bringup_tests::boot_mark::",
    "an_unready_environment_s_stop_lifts_the_mark_and_a_claim_beside_a_controller_keeps_it",
);

/// A page hold refused inside an initialization that returned 0 leaves the
/// environment live, and the release stops what the environment was allowed
/// ahead of its finish. For a start that claimed nothing, that stop covers
/// every allowed function, and the mark is lifted behind it. For a start
/// that claimed its network function alone beside a recorded controller,
/// the stop speaks of that function alone and the probe was given the
/// controller too: the mark stays.
///
/// The case rejects a lift that takes the port's stop stage as the proof of
/// every function behind a refusal of the environment's stage.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_unready_environment_s_stop_lifts_the_mark_and_a_claim_beside_a_controller_keeps_it() {
    run_in_scratch(UNREADY, Duration::from_secs(120), || {
        let _live = Live::enter();
        let refused = PinError {
            step: PinStep::Page,
            code: libc::ENOMEM,
        };
        for (claims, left) in [(false, None), (true, laid())] {
            let state = State::new();
            let mut process = state.process();
            process.script.physical.set(true);
            let mut made = Made::new();
            made.refuse = Some((2, libc::ENOMEM));
            *process.script.made.borrow_mut() = Some(made);
            if claims {
                claim(&mut process);
                process.script.volume.set(true);
                process.inventory = mappings(true);
            }
            let (ended, _) = process.start::<()>(None, None, &admitting(), |_, _| {
                panic!("the start reached its body")
            });
            let unready = StartError::Environment(EnvError::Pin(refused));
            assert_eq!(ended.body, Err(unready), "claims {claims}");
            let stages = released(ended.release);
            let stopped = stages.contains(&ReleaseStage::PortStop);
            assert!(stopped, "the premise, claims {claims}: {stages:?}");
            let given = process.script.card.given();
            assert_eq!(given, [], "claims {claims}: given back under a live queue");
            assert_eq!(state.mark(), left, "claims {claims}");
        }
    });
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_with_no_function_left_running_lifts_its_mark() {
    let _live = Live::enter();
    let rows = [
        (Stage::Arena, None, false, false),
        (Stage::Environment, Some(Plant::Unconfigured), false, false),
        (Stage::Registration, None, false, true),
        (Stage::Registration, None, true, true),
    ];
    for (fail, plant, claims, stops) in rows {
        let state = State::new();
        let mut process = state.process();
        if claims {
            claim(&mut process);
        }
        let taken = watched(&process, Vec::new());
        let (ended, _) = process.served(Some(fail), plant);
        SCRIPT.set(None);
        assert!(ended.body.is_err(), "{fail:?}");
        let stages = released(ended.release);
        let stopped = stages.contains(&ReleaseStage::PortStop);
        assert_eq!(stopped, stops, "{fail:?}: {stages:?}");
        // A release that stopped its function gave nothing back ahead of the function's reset; one that made no stop ran behind no probe.
        if stops {
            let given = process.script.card.given();
            assert_eq!(given, [], "{fail:?}: given back under a live queue");
        }
        assert_eq!(at(&taken, RecordStep::Link).len(), 1, "{fail:?}: the lay");
        assert_eq!(state.mark(), None, "{fail:?}: the mark is lifted");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_lift_fails_ends_as_released_and_its_mark_refuses_the_next_start() {
    let _live = Live::enter();
    let state = State::new();
    let mut process = state.process();
    let failed = vec![(RecordStep::Rename, Outcome::Errno(libc::EIO))];
    let taken = watched(&process, failed);
    let (ended, _) = process.served(None, None);
    SCRIPT.set(None);
    ended.body.expect("the start comes up");
    let report = ended.release.expect("the release ran to its end");
    let stopped = report.stages.contains(&ReleaseStage::PortStop);
    assert!(stopped, "the premise: {:?}", report.stages);
    let whole = process.script.counted.read();
    assert_eq!(at(&taken, RecordStep::Rename), [whole], "the lift's rename");
    assert_eq!(state.mark(), laid(), "a failed lift leaves the mark");
    let mut next = Process::new();
    next.lock = process.lock.take();
    let (ended, log) = next.served(None, None);
    let line = refusal(&next, ended, &log);
    assert!(line.contains(REBOOT), "{line}");
    assert_eq!(state.mark(), laid(), "the refused start");
}

/// A start that keeps the boot's mark itself and that its DMA policy refuses on the host's posture lays no mark: it takes no record step, and its directory holds no mark behind it. With the port back in the IOMMU posture, the directory's next start in the same boot is admitted, and lifts its own mark behind its port's proven stop. On a marked boot the mark refuses such a start ahead of its read of the posture, as it refuses a hosted start.
///
/// The case rejects a start that lays its mark ahead of its read of the posture. No release lifts a mark behind that refusal, so the directory then holds this boot's mark and the next start is refused for it. It rejects a start that reads the posture ahead of the mark: on a marked boot that start is refused for its posture.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_the_posture_refuses_lays_no_mark_and_the_boot_s_next_start_is_admitted() {
    let _live = Live::enter();
    let state = State::new();
    let mut process = state.process();
    let taken = watched(&process, Vec::new());
    // The no-IOMMU posture on the scripted DMA port, under the bring-up cases' policy, which admits no such host.
    process.stages.fake.physical();
    let (ended, log) = process.served(None, None);
    SCRIPT.set(None);
    let refused = ended.body.expect_err("the policy admits no address mode");
    assert!(matches!(refused, StartError::Dma(_)), "{refused:?}");
    assert_eq!(log, [], "no stage is called");
    assert_eq!(*taken.borrow(), [], "no record step");
    assert_eq!(state.mark(), None, "the refused start laid no mark");
    // The port back in the IOMMU posture: VA, a guest IOMMU, VFIO out of no-IOMMU mode.
    process
        .stages
        .fake
        .observe(IovaMode::Va, Some(true), Some(false));
    let (ended, _) = process.served(None, None);
    ended.body.expect("no mark refuses the boot's next start");
    ended.release.expect("the release ran to its end");
    assert_eq!(state.mark(), None, "a proven stop lifts the mark");
    // A mark of the running boot on the forbidden posture: the mark's refusal stands ahead of the posture's.
    let state = State::new();
    state.marked(BOOT);
    let mut process = state.process();
    process.stages.fake.physical();
    let (ended, log) = process.served(None, None);
    let line = refusal(&process, ended, &log);
    assert!(line.contains(REBOOT), "{line}");
    assert_eq!(process.stages.observations, 0, "no read of the posture");
}
