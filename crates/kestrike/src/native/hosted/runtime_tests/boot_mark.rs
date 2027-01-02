//! The mark of the boot on the public start's own path, over the scripted stages: where the polling thread reads it, lays it and lifts it, and which starts it refuses.
//!
//! The cases read the mark as a file of the mappings' directory, by the name and the bytes written out here, and the stages a start called from the script's own count of them.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::super::super::bringup::{self, ReleaseStage};
use super::super::super::bringup_tests::{
    self, hosted_public_start, process_latch, run_in_scratch,
};
use super::super::super::dataplane_tests::{BOOT, OTHER_BOOT, mappings};
use super::super::super::hosted_tests::write_signals_masked;
use super::super::config::{Config, ConfigError};
use super::super::runtime::{Failure, PLANT, Plant, Runtime, Stage, StartError};
use super::contained::{ended, on_the_notice};
use super::{
    Bound, EnvError, HELD_IN_REACH, PROMPT, QUIET, Scripted, park_told, refused_as_mappings,
    resumed, unwinding,
};
use crate::bind::fixture::Live;
use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted as Outcome};

/// The mark's name in the mappings' directory.
const MARK: &str = "cell-unstopped";

/// What a refusal by a mark of the running boot, or by one that holds no boot's ID, names.
const REBOOT: &str = "reboot the host before the next start";

/// The bytes of the mark in `bound`'s directory, and `None` where no entry stands at its name.
pub(super) fn mark(bound: &Bound) -> Option<Vec<u8>> {
    match std::fs::read(bound.root.join(MARK)) {
        Ok(held) => Some(held),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("the mark of {:?}: {error}", bound.root),
    }
}

/// The mark as a start that runs in the fixtures' boot lays it.
pub(super) fn laid() -> Option<Vec<u8>> {
    Some(BOOT.as_bytes().to_vec())
}

/// Each record step a start's polling thread took, with the acquisition and release steps its scripted stages had recorded by then.
type Taken = Arc<Mutex<Vec<(RecordStep, (usize, usize))>>>;

/// A start from `config` on the public start's own path over `scene`'s stages, whose polling thread takes `outcomes` at its record steps and notes each step it reaches in `taken`.
fn watched(
    scene: &Scripted,
    config: Config,
    outcomes: Vec<(RecordStep, Outcome)>,
    taken: &Taken,
) -> Result<Runtime, StartError> {
    let gate = Arc::clone(&scene.gate);
    let recorded = Arc::clone(&scene.recorded);
    let taken = Arc::clone(taken);
    // The maker runs on the polling thread, behind the rig's read of the inventory and ahead of the function's claim, so the script stands for every record step the thread takes from there on.
    let on_polling_thread = move || -> Box<dyn FnMut(u64)> {
        let observe = move |step| {
            let recorded = recorded.lock().unwrap_or_else(PoisonError::into_inner);
            let stages = recorded.as_ref().expect("the start reached its script");
            taken.lock().unwrap().push((step, stages.read()));
        };
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(observe),
        }));
        Box::new(move |_| gate.pass())
    };
    scene.public_with(config, on_polling_thread).0
}

/// The stage counts at which the polling thread took `step`.
fn at(taken: &Taken, step: RecordStep) -> Vec<(usize, usize)> {
    let taken = taken.lock().unwrap();
    let took = taken.iter().filter(|(taken, _)| *taken == step);
    took.map(|(_, stages)| *stages).collect()
}

/// A start on the public start's own path lays the mark of the boot ahead of its first stage and lifts it behind a release that ran to its end. The mark holds the boot's ID while the runtime serves. Its link and that link's directory sync stand where the scripted stages have recorded no step, and the rename that takes the mark's name, its unlink and that unlink's directory sync where they have recorded every step of the start and of its release.
///
/// The case rejects a start that lays no mark, one that lays it behind its arena's stage, one that lifts it ahead of its release's last stage, and one that leaves it behind a whole release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_public_start_marks_the_boot_ahead_of_its_first_stage_and_lifts_the_mark_behind_its_release()
{
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("mark-laid");
    let (scene, taken) = (Scripted::new(), Taken::default());
    assert_eq!(mark(&bound), None, "the premise: no mark stands");
    let runtime = watched(&scene, bound.config(), Vec::new(), &taken);
    let runtime = runtime.expect("a start in an unmarked directory comes up");
    assert_eq!(mark(&bound), laid(), "the running start's mark");
    let release = runtime.stop().release;
    let release = release.expect("the stop joined its polling thread");
    release.expect("the release ran to its end");
    assert_eq!(mark(&bound), None, "a whole release lifts the mark");
    assert!(!bound.held(), "and gives the lock back");
    let whole = scene.steps().read();
    assert!(whole.0 > 0 && whole.1 > 0, "the start ran its stages");
    let none = (0, 0);
    assert_eq!(at(&taken, RecordStep::Link), [none], "the mark's link");
    // The rename is the step that takes the entry from the mark's name, which a later start reads.
    let aside = at(&taken, RecordStep::Rename);
    assert_eq!(aside, [whole], "the rename from the mark's name");
    assert_eq!(at(&taken, RecordStep::Unlink), [whole], "its unlink");
    let synced = at(&taken, RecordStep::DirectorySync);
    assert_eq!(synced, [none, whole], "the directory's two syncs");
}

/// A start from `bound`'s configuration on the public start's own path, whose mappings' directory holds a mark of `held`, with `plant` as the defect planted on its polling thread: asserts that the start is refused as the mappings' own with a line that names the reboot, with no stage called, the mark as it stood, the lock given back and the process's reservation unspent.
fn refused_by(held: &str, what: &str, plant: Option<Plant>) {
    let bound = Bound::new("mark-refused");
    std::fs::write(bound.root.join(MARK), held).expect("the case's own directory");
    let scene = Scripted::new();
    let gate = Arc::clone(&scene.gate);
    // The maker runs on the polling thread, ahead of the function's claim.
    let planting = move || -> Box<dyn FnMut(u64)> {
        PLANT.set(plant);
        Box::new(move |_| gate.pass())
    };
    let refused = scene.public_with(bound.config(), planting).0.err();
    let Some(StartError::Config(ConfigError::Mappings(said))) = refused else {
        panic!("a mark that holds {what}: refused as the mappings': {refused:?}");
    };
    assert!(said.contains(REBOOT), "{what}: {said}");
    assert_eq!(scene.steps().read(), (0, 0), "{what}: no stage called");
    let stood = Some(held.as_bytes().to_vec());
    assert_eq!(mark(&bound), stood, "{what}: the mark stands");
    assert!(!bound.held(), "{what}: the lock is given back");
    let spent = scene.latch.load(Ordering::Acquire);
    assert!(!spent, "{what}: the reservation is given back");
}

/// The control of `hosted-start-is-refused-in-a-boot-its-mappings-directory-is-marked-for`: a start that reads no mark of the boot and lays none comes up in a boot its mappings' directory is marked for.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "refused as the mappings': None")]
fn negative_control_a_start_that_reads_no_mark_comes_up_in_a_boot_its_directory_is_marked_for() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    refused_by(BOOT, "the running boot's ID", Some(Plant::Unmarked));
}

/// A start on the public start's own path reads the mark of its mappings' directory ahead of every stage. A mark that holds the running boot's ID refuses it, and so does a mark that holds no boot's ID: each refusal is the mappings' own and names the reboot, the scripted stages have recorded no step, the mark stands with the bytes it held and the lock is given back. A mark that holds the well-formed ID of another boot is stale: the start removes it, comes up, and its own mark stands in that one's place until its release.
///
/// The case rejects a linked start that reads no mark, one that takes a mark it cannot tell stale for a stale one, one that removes a mark it refuses over, and one that keeps another boot's mark as a refusal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_public_start_is_refused_by_a_mark_of_its_boot_and_removes_another_boot_s() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    refused_by(BOOT, "the running boot's ID", None);
    refused_by("no boot's id", "no boot's ID", None);
    let bound = Bound::new("mark-stale");
    std::fs::write(bound.root.join(MARK), OTHER_BOOT).expect("the case's own directory");
    let scene = Scripted::new();
    let runtime = scene.public(bound.config()).0;
    let runtime = runtime.expect("another boot's mark is stale, and the start comes up");
    assert_eq!(mark(&bound), laid(), "the start's own mark");
    let release = runtime.stop().release;
    let release = release.expect("the stop joined its polling thread");
    release.expect("the release ran to its end");
    assert_eq!(mark(&bound), None, "a whole release lifts the mark");
}

/// A start that keeps memory a device may reach keeps its mark. A runtime whose port's stop refuses is contained: its stop returns on the containment's notice with no release, and the mark and the lock stand behind the polling thread's end, where its stages drop. The mark stands as well for a runtime whose release holds at the arena's release, behind the port's proven stop, and for one whose polling thread unwound between two turns: none ran a release to its end.
///
/// The case rejects a start that lifts its mark wherever the bring-up's call returns, one that lifts it where the port's stop is proven and the release holds behind it, and one that lifts it as its polling thread's frames go.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_release_holds_or_whose_polling_thread_unwinds_keeps_its_mark() {
    const ID: &str = "native::hosted::runtime_tests::boot_mark::a_start_whose_release_holds_or_whose_polling_thread_unwinds_keeps_its_mark";
    run_in_scratch(ID, Duration::from_secs(120), || {
        let bound = Bound::new("mark-held");
        let stop = bringup_tests::Plant::Refuse(ReleaseStage::PortStop);
        let scene = Scripted {
            staged: Some(stop),
            ..Scripted::new()
        };
        let runtime = scene.public(bound.config()).0;
        let runtime = runtime.expect("the start comes up: the fault stands in its release");
        let contained = on_the_notice();
        assert_eq!(runtime.stop(), contained, "the port's stop refuses");
        ended(&scene);
        assert_eq!(mark(&bound), laid(), "a held release keeps the mark");
        assert!(bound.held(), "and the lock");

        let bound = Bound::new("mark-unmapped");
        let scene = Scripted {
            staged: Some(bringup_tests::Plant::Unmappable),
            ..Scripted::new()
        };
        let runtime = scene.public(bound.config()).0;
        let runtime = runtime.expect("the start comes up: the fault stands in its release");
        let held = runtime.stop().release;
        let held = held.expect("the stop joined its polling thread");
        let held = held.expect_err("the arena's unmap refuses");
        assert_eq!(held.stage, ReleaseStage::ArenaRelease);
        assert_eq!(mark(&bound), laid(), "a kept arena keeps the mark");
        assert!(bound.held(), "and the lock");

        let bound = Bound::new("mark-unwound");
        resumed(unwinding(&Scripted::new(), &bound));
        assert_eq!(mark(&bound), laid(), "an unwound thread keeps the mark");
    });
}

/// A start that cannot lay its mark does not proceed. With no mark standing, a host whose boot ID does not read refuses the start where it claims its function, and a lay whose file does not sync, or whose directory does not sync behind its link, refuses it as the mappings' own: the scripted stages have recorded no step, no mark stands, and the lock is given back.
///
/// The case rejects a start that goes on to its arena with no mark laid, and one that leaves a mark it could not sync.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_cannot_lay_its_mark_is_refused_ahead_of_every_stage() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let unread = Bound::new("mark-unread");
    let counted = Arc::new(Mutex::new(None));
    let noted = Arc::clone(&counted);
    let unbooted = hosted_public_start(unread.config(), process_latch(), move |script, _| {
        *noted.lock().unwrap() = Some(Arc::clone(&script.counted));
        script.unbooted.set(true);
        Box::new(|_| {})
    });
    refused_as_mappings(unbooted, "a host whose boot ID does not read");
    let counted = counted.lock().unwrap().take();
    let counted = counted.expect("the start reached its script");
    assert_eq!(counted.read(), (0, 0), "an unread boot ID: no stage called");
    assert_eq!(mark(&unread), None, "an unread boot ID: no mark");
    assert!(!unread.held(), "an unread boot ID: the lock is given back");

    for step in [RecordStep::FileSync, RecordStep::DirectorySync] {
        let bound = Bound::new("mark-unlaid");
        let (scene, taken) = (Scripted::new(), Taken::default());
        let failing = vec![(step, Outcome::Errno(libc::EIO))];
        let refused = watched(&scene, bound.config(), failing, &taken);
        refused_as_mappings(refused, "a lay that does not sync");
        assert_eq!(scene.steps().read(), (0, 0), "{step:?}: no stage called");
        assert_eq!(mark(&bound), None, "{step:?}: no mark stands");
        assert!(!bound.held(), "{step:?}: the lock is given back");
        let spent = scene.latch.load(Ordering::Acquire);
        assert!(!spent, "{step:?}: the reservation is given back");
    }
}

/// A start that ends ahead of its arena's stage leaves no mark, and a corrected start then comes up. Three starts end ahead of the lay: over an inventory of another boot, refused where the start claims its function; over a configuration with no valid arena, refused by the configuration's checks; and beside a running runtime of the same process, which reads `Started`. Two end behind the lay: a start whose thread's core does not read, and one whose payload descriptor count is zero, are each refused inside the bring-up with nothing mapped, so the release ran to its end, and each lifts the mark it laid where no stage was called.
///
/// The case rejects a start that lays its mark ahead of its function's claim, one that leaves the mark of a start that mapped nothing, and one that reads its own earlier mark as a refusal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_ends_ahead_of_its_arena_leaves_no_mark_and_a_corrected_start_comes_up() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("mark-early");
    let entry = bound.root.join("mappings");
    let mut earlier = mappings(false);
    earlier.boot = OTHER_BOOT.into();
    earlier.write(&entry).expect("the case's own inventory");
    let scene = Scripted::new();
    let stale = scene.public(bound.config()).0;
    refused_as_mappings(stale, "an inventory of another boot");
    assert_eq!(mark(&bound), None, "a stale inventory: no mark");
    let current = mappings(false).write(&entry);
    current.expect("the case's own inventory");

    let mut unbacked = bound.config();
    unbacked.dataplane.pools.clear();
    let refused = scene.public(unbacked).0.err();
    let arena = matches!(refused, Some(StartError::Config(ConfigError::Arena(_))));
    assert!(arena, "a configuration with no pool: {refused:?}");
    assert_eq!(mark(&bound), None, "an invalid arena: no mark");

    // The start with no core runs in the scene's own process, so the corrected start below takes the reservation this one gave back.
    let coreless = Scripted {
        staged: Some(bringup_tests::Plant::Coreless),
        latch: scene.latch,
        ..Scripted::new()
    };
    let taken = Taken::default();
    let refused = watched(&coreless, bound.config(), Vec::new(), &taken).err();
    let Some(StartError::Stage(refusal)) = refused else {
        panic!("a thread whose core does not read: {refused:?}");
    };
    let core = Failure::Dataplane(bringup::StartError::Core);
    assert_eq!((&refusal.stage, &refusal.cause), (&Stage::Thread, &core));
    assert_eq!(coreless.steps().read(), (0, 0), "no core: no stage called");
    assert_eq!(mark(&bound), None, "no core: the mark is lifted");
    let none = [(0, 0)];
    assert_eq!(at(&taken, RecordStep::Link), none, "no core: the lay");
    assert_eq!(at(&taken, RecordStep::Unlink), none, "no core: the lift");

    let mut unvalued = bound.config();
    unvalued.dataplane.descriptors = 0;
    let taken = Taken::default();
    let refused = watched(&scene, unvalued, Vec::new(), &taken).err();
    let Some(StartError::Stage(refusal)) = refused else {
        panic!("a start with no payload descriptor: {refused:?}");
    };
    let value = bringup::StartError::Value(bringup::ValueError::Descriptors);
    let value = Failure::Dataplane(value);
    assert_eq!((&refusal.stage, &refusal.cause), (&Stage::Thread, &value));
    assert_eq!(scene.steps().read(), (0, 0), "unvalued: no stage called");
    assert_eq!(mark(&bound), None, "unvalued: the mark is lifted");
    assert!(!bound.held(), "unvalued: the lock is given back");
    assert_eq!(at(&taken, RecordStep::Link), none, "unvalued: the lay");
    assert_eq!(at(&taken, RecordStep::Unlink), none, "unvalued: the lift");

    let runtime = scene.public(bound.config()).0;
    let runtime = runtime.expect("the corrected start comes up in the same process");
    assert_eq!(mark(&bound), laid(), "the corrected start's mark");
    let beside = Bound::new("mark-second");
    let second = scene.public(beside.config()).0.err();
    assert_eq!(second, Some(StartError::Started), "beside a runtime");
    assert_eq!(mark(&beside), None, "a second start: no mark");
    let release = runtime.stop().release;
    let release = release.expect("the stop joined its polling thread");
    release.expect("the release ran to its end");
    assert_eq!(mark(&bound), None, "a whole release lifts the mark");
}

/// The libtest ID of the case of the file size limit, under which a child process runs its body: the body sets its process's file size limit to zero and its action for SIGXFSZ to the default.
const LIMITED: &str = "native::hosted::runtime_tests::boot_mark::a_start_whose_lay_meets_the_file_size_limit_is_refused_and_its_process_lives";

/// A start whose lay meets its process's file size limit is refused as the mappings' own, and its process lives to read the refusal. The case's thread, whose mask the polling thread is started with, holds SIGXFSZ open, so what stands between the lay's write and the signal is the block of the write signals that is the first act of the polling thread's body. The polling thread sets the signal's default action ahead of its function's claim, and the limit falls to zero bytes, below the mark's 36, where the lay creates its file. The kernel refuses the lay's write and raises the signal for the polling thread: the start returns the refusal, which names the lay's write, the scripted stages have recorded no step, no mark stands and the lock is given back.
///
/// The case rejects a polling thread that reaches its lay with SIGXFSZ open, as one whose body does not block its write signals first: the signal's default action then ends the process where the start promises a refusal, and the case's child ends by the signal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_lay_meets_the_file_size_limit_is_refused_and_its_process_lives() {
    crate::exact_child::run(LIMITED, Duration::from_secs(120), || {
        let bound = Bound::new("mark-limited");
        let scene = Scripted::new();
        let gate = Arc::clone(&scene.gate);
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is a valid place for the limit the call reads.
        let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
        assert_eq!(read, 0, "the premise: the inherited limit reads");
        let inherited = limit.rlim_cur;
        // The polling thread is started with this thread's mask, so the signal is open on it but for its own block.
        let [masked, ..] = write_signals_masked();
        assert!(!masked, "the premise: SIGXFSZ is open on the starter");
        // The maker runs on the polling thread, ahead of the function's claim. The scripted claim writes files of its own, so the limit falls behind it, at the lay's first record step, and the mark is the first file the process writes under the limit.
        let limiting = move || -> Box<dyn FnMut(u64)> {
            // SAFETY: `SIG_DFL` selects the default action, and the call changes the disposition of SIGXFSZ alone.
            let set = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
            assert_ne!(set, libc::SIG_ERR, "the premise: the signal's action");
            let lower = move |step: RecordStep| {
                if step == RecordStep::Create {
                    limit.rlim_cur = 0;
                    // SAFETY: `limit` is an initialized limit, and the call lowers this process's soft limit.
                    let lowered = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
                    assert_eq!(lowered, 0, "the premise: the limit falls");
                }
            };
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(lower),
            }));
            Box::new(move |_| gate.pass())
        };
        let refused = scene.public_with(bound.config(), limiting).0.err();
        limit.rlim_cur = inherited;
        // SAFETY: `limit` is an initialized limit, and the call raises this process's soft limit to the one it inherited.
        let restored = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
        assert_eq!(restored, 0, "the inherited limit stands again");
        let Some(StartError::Config(ConfigError::Mappings(said))) = refused else {
            panic!("a lay at the limit: refused as the mappings': {refused:?}");
        };
        assert!(said.contains("cell-unstopped: write:"), "{said}");
        assert_eq!(scene.steps().read(), (0, 0), "no stage called");
        assert_eq!(mark(&bound), None, "no mark stands");
        assert!(!bound.held(), "the lock is given back");
    });
}

/// The libtest ID of the case of the boot's next start, under which a child process runs the first starts: the last of them leaves its polling thread parked with the lock of its mappings' directory, which the kernel frees at that process's end.
const NEXT: &str = "native::hosted::runtime_tests::boot_mark::a_start_contained_behind_its_failed_initialization_keeps_its_mark_and_the_mark_refuses_the_boot_s_next_start";

/// The variable by which the case of the boot's next start names its child the mappings' directory of the contained start.
const NEXT_DIRECTORY: &str = "KESTRIKE_TEST_NEXT_START_DIRECTORY";

/// The first starts of the case of the boot's next start, in its child. Two controls lift their mark and give their lock back, as they did: a start whose environment's stage refuses ahead of its native initialization's call, and a start refused at its port's attach whose release stopped its function and read its reset back through the port of its environment. Then the start over `root`: its environment's stage refuses as a failed initialization that may have probed, over a function whose register reads bus mastering off with no request pending and that no port of the start holds, so no reset is read back. Its release is the arena's alone and ran to its end. It returns `Contained`, and its polling thread parks with the lock of `root` and the mark of the boot.
fn contained_over(root: PathBuf) {
    let ahead = Bound::new("next-unentered");
    let scene = Scripted {
        refuses: Some(bringup::Stage::Environment),
        refusal: Some(EnvError::PreInit(-libc::ENOMEM)),
        function: Some(QUIET),
        ..Scripted::new()
    };
    let refused = scene.public(ahead.config()).0.err();
    let Some(StartError::Stage(refusal)) = refused else {
        panic!("control: a refusal ahead of the initialization returns: {refused:?}");
    };
    let injected = bringup::StartError::Environment(EnvError::PreInit(-libc::ENOMEM));
    assert_eq!(
        (refusal.stage, &refusal.cause),
        (
            Stage::Dataplane(bringup::Stage::Environment),
            &Failure::Dataplane(injected)
        ),
        "control: the refusal is the environment's stage's, with the error the stage was given"
    );
    let left = (scene.steps().clears(), ahead.held(), mark(&ahead));
    assert_eq!(
        left,
        (0, false, None),
        "control: it asks nothing, gives its lock back and lifts its mark"
    );

    let reset = Bound::new("next-reset");
    let scene = Scripted {
        refuses: Some(bringup::Stage::PortAttach),
        ..Scripted::new()
    };
    let refused = scene.public(reset.config()).0.err();
    let Some(StartError::Stage(refusal)) = refused else {
        panic!("control: a stop with its reset read back returns: {refused:?}");
    };
    assert_eq!(
        refusal.stage,
        Stage::Dataplane(bringup::Stage::PortAttach),
        "control: the refusal is the port's attach's"
    );
    let steps = scene.steps();
    assert_eq!(
        steps.reset(),
        Some((true, false)),
        "control: the function's reset was read back, and the card writes no more behind it"
    );
    let left = (steps.clears(), steps.function(), reset.held(), mark(&reset));
    assert_eq!(
        left,
        (1, Some(QUIET), false, None),
        "control: its clear read back, and it gives its lock back and lifts its mark"
    );

    // The case's own process removes the directory, behind its next start.
    let bound = std::mem::ManuallyDrop::new(Bound { root });
    let scene = Scripted {
        refuses: Some(bringup::Stage::Environment),
        refusal: Some(EnvError::Init(-libc::ENOMEM)),
        function: Some(QUIET),
        unwritable: true,
        ..Scripted::new()
    };
    let (on_polling_thread, parked) = park_told();
    let started = scene.public_with(bound.config(), on_polling_thread).0;
    let steps = scene.steps();
    assert_eq!(
        steps.read(),
        (2, 1),
        "premise: the release is the arena's alone, and ran"
    );
    let memory = steps.memory();
    assert_eq!(
        (
            memory.calls(crate::storage::test_platform::Op::Unmap).len(),
            memory.live(),
            steps.reset()
        ),
        (1, 0, None),
        "premise: the arena was unmapped, no mapping stands, and no reset was made"
    );
    assert_eq!(
        (steps.clears(), steps.answered(), steps.behind_asking()),
        (1, Some((true, true)), Some(QUIET)),
        "premise: both bits read clear, and no reset was made: the card still writes"
    );
    let held = bringup_tests::UP[..1].to_vec();
    let left = (started.err(), bound.held(), mark(&bound));
    assert_eq!(
        left,
        (Some(StartError::Contained { held }), true, laid()),
        "the start is contained, with its lock and its mark"
    );
    let notice = parked.recv_timeout(PROMPT);
    assert_eq!(
        notice,
        Ok(HELD_IN_REACH.to_owned()),
        "the polling thread parks"
    );
}

/// THE BOOT IS MARKED AHEAD OF THE ARENA, for a start that ends contained behind its failed native initialization: the mark it keeps refuses the boot's next start over its mappings' directory. The first starts run in a child process, over a directory this process made: two controls, which lift their mark, and then the start whose environment's stage failed behind an initialization that may have probed, over a function that reads bus mastering off with no request pending and shows no reset, behind a release of the arena alone. That start is contained, and its polling thread keeps the directory's lock to the end of the child's process. Behind that end the lock is free and the mark stands with the boot's ID. The next start over that directory, in this process, is refused as the mappings' own with a line that names the reboot: no stage is called, the mark stands and the lock is given back.
///
/// The case rejects a start that lifts its mark on a command register that reads quiet, with no reset shown, so that the boot's next start goes on over memory a card may still write; and one that keeps the mark of a start that returned ahead of its initialization or behind a reset read back.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_contained_behind_its_failed_initialization_keeps_its_mark_and_the_mark_refuses_the_boot_s_next_start()
 {
    use crate::exact_child::{ExactChild, credited, entered, is_child, report};
    let caller = std::thread::current();
    let declared = "the test on this thread declares another ID";
    assert_eq!(caller.name(), Some(NEXT), "{declared}");
    if is_child(NEXT) {
        report(&entered(NEXT));
        let named = std::env::var_os(NEXT_DIRECTORY);
        return contained_over(PathBuf::from(named.expect("the case names the directory")));
    }
    let bound = Bound::new("next-contained");
    let base = crate::bind::fixture::temp_base();
    let scratch = crate::scratch::own_dir(&base, "child-scratch", 0o700);
    let env = [
        ("TMPDIR", scratch.as_os_str()),
        (NEXT_DIRECTORY, bound.root.as_os_str()),
    ];
    let child = ExactChild::spawn(NEXT, &env).expect("the child of the first starts");
    let outcome = child.finish(std::time::Instant::now() + Duration::from_secs(120));
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        credited(NEXT, &outcome),
        "{NEXT} in a fresh child: {outcome:?}"
    );
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    assert!(!bound.held(), "the process's end frees the lock");
    assert_eq!(mark(&bound), laid(), "the mark outlives its process");
    let scene = Scripted::new();
    let refused = scene.public(bound.config()).0.err();
    let Some(StartError::Config(ConfigError::Mappings(said))) = refused else {
        panic!("the next start is refused as the mappings': {refused:?}");
    };
    assert!(said.contains(REBOOT), "{said}");
    assert_eq!(scene.steps().read(), (0, 0), "no stage called");
    assert_eq!(mark(&bound), laid(), "the mark stands");
    assert!(!bound.held(), "the lock is given back");
}
